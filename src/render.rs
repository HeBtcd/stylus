use crate::model::{CursorSpec, PointerKind, PosF64, StylusError, ValidDims, Viewport};
use crate::pointer::PointerFrame;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use tiny_skia::{Color, Pixmap};

const GRID_STEP_PX: usize = 64;
const CANVAS_BG_RGBA: [u8; 4] = [20, 24, 33, 255];
const CANVAS_GRID_RGBA: [u8; 4] = [34, 41, 54, 255];
const PARALLEL_PIXEL_THRESHOLD: usize = 65_536;
const BILINEAR_SCALE: f64 = 256.0;
const BILINEAR_SHIFT: u32 = 16;
const BILINEAR_ROUND_RB: u64 = 0x0000_8000_0000_8000;
const BILINEAR_ROUND_G: u32 = 32_768;

const SPRITE_W: usize = 26;
const SPRITE_H: usize = 40;
const SPRITE_TIP: f32 = 3.0;
const SPRITE_POLY: [(f32, f32); 7] = [
    (0.0, 0.0), (0.0, 30.0), (7.0, 23.0), (12.2, 34.5), (16.6, 32.5), (11.4, 21.0), (21.5, 21.0),
];
const SPRITE_FILL_RGB: [f32; 3] = [18.0, 20.0, 26.0];
const SPRITE_OUTLINE_PX: f32 = 2.1;

const REF_DIM_PX: f64 = 1080.0;
const MIN_BASE_SCALE: f64 = 0.5;
const MIN_CURSOR_SCALE: f32 = 0.1;
const MIN_COV: f32 = 0.005;

const DRAG_TETHER_RGB: [u8; 3] = [72, 184, 255];
const DRAG_HALO_RGB: [u8; 3] = [64, 166, 255];
const DRAG_MIN_LEN_PX: f32 = 4.0;
const DRAG_TETHER_W: f32 = 2.2;
const DRAG_TETHER_MIN_W: f32 = 1.2;
const DRAG_TETHER_ALPHA: f32 = 0.70;
const DRAG_ORIGIN_R: f32 = 4.5;
const DRAG_ORIGIN_MIN_R: f32 = 2.5;
const DRAG_ORIGIN_ALPHA: f32 = 0.90;
const DRAG_HALO_R: f32 = 12.0;
const DRAG_HALO_MIN_R: f32 = 6.0;
const DRAG_HALO_FILL_ALPHA: f32 = 0.22;
const DRAG_HALO_RING_ALPHA: f32 = 0.85;

const REFUSED_RGB: [u8; 3] = [240, 69, 69];
const REFUSED_W: f32 = 2.8;
const REFUSED_MIN_W: f32 = 1.4;
const REFUSED_ALPHA: f32 = 0.90;
const REFUSED_R0: f32 = 9.0;
const REFUSED_R_DELTA: f32 = 18.0;
const REFUSED_CROSS_HALF: f32 = 7.0;

const RIPPLE_RGB: [u8; 3] = [64, 166, 255];
const RIPPLE_W: f32 = 2.8;
const RIPPLE_MIN_W: f32 = 1.2;
const RIPPLE_ALPHA: f32 = 0.80;
const RIPPLE_R0: f32 = 8.0;
const RIPPLE_R_DELTA: f32 = 34.0;
const RIPPLE_FADE_EXP: f64 = 1.3;
const DOUBLE_CLICK_DELAY: f64 = 0.18;
const DASH_PERIOD_MULT: f32 = 5.0;
const DASH_MIN_PERIOD: f32 = 8.0;
const DASH_DUTY: f32 = 0.55;

const GRID_PAD_PX: u32 = 4;
const GRID_BG_RGBA: (u8, u8, u8, u8) = (15, 19, 26, 255);
const GRID_BORDER_RGBA: [u8; 4] = [70, 82, 104, 255];

pub fn blank_canvas(dims: ValidDims) -> Vec<u8> {
    let (w, h, stride) = (dims.w as usize, dims.h as usize, dims.w as usize * 4);
    let mut buf = vec![0u8; stride * h];
    let (mut norm, mut grid) = (vec![0u8; stride], vec![0u8; stride]);
    for x in 0..w {
        norm[x * 4..x * 4 + 4].copy_from_slice(if x % GRID_STEP_PX == 0 { &CANVAS_GRID_RGBA } else { &CANVAS_BG_RGBA });
        grid[x * 4..x * 4 + 4].copy_from_slice(&CANVAS_GRID_RGBA);
    }
    for y in 0..h {
        buf[y * stride..(y + 1) * stride].copy_from_slice(if y % GRID_STEP_PX == 0 { &grid } else { &norm });
    }
    buf
}

#[derive(Clone, Copy)]
struct XTap { x0_byte: usize, x1_byte: usize, wx: u64, wx0: u64 }

pub fn crop_and_scale_into(src: &[u8], src_dims: ValidDims, viewport: Viewport, dst_dims: ValidDims, out: &mut Vec<u8>) {
    let (expected, dst_len) = (src_dims.rgba_bytes(), dst_dims.rgba_bytes());
    out.resize(dst_len, 0);
    if src.len() < expected {
        out.fill(0);
        return;
    }
    if src_dims == dst_dims && viewport.is_identity() {
        out.copy_from_slice(&src[..expected]);
        for px in out.as_chunks_mut::<4>().0 { px[3] = 255; }
        return;
    }
    let (sw, sh, dw, dh) = (src_dims.w as usize, src_dims.h as usize, dst_dims.w as usize, dst_dims.h as usize);
    let (sw_max, sh_max) = ((sw - 1) as f64, (sh - 1) as f64);
    let (sw_f, sh_f, dw_f, dh_f) = (sw as f64, sh as f64, dw as f64, dh as f64);
    let (src_stride, dst_stride) = (sw * 4, dw * 4);
    let (cx, cy, cw, ch) = (viewport.x.get(), viewport.y.get(), viewport.w.get(), viewport.h.get());

    let x_taps: Vec<XTap> = (0..dw).map(|dx| {
        let sx = ((cx + ((dx as f64 + 0.5) / dw_f) * cw) * sw_f - 0.5).clamp(0.0, sw_max);
        let x0 = sx.floor() as usize;
        let wx = ((sx - x0 as f64) * BILINEAR_SCALE).round() as u64;
        XTap { x0_byte: x0 * 4, x1_byte: (x0 + 1).min(sw - 1) * 4, wx, wx0: BILINEAR_SCALE as u64 - wx }
    }).collect();

    let render_rows = |y_start: usize, dst_slice: &mut [u8]| {
        for (ry, dst_row) in dst_slice.chunks_exact_mut(dst_stride).enumerate() {
            let sy = ((cy + (((y_start + ry) as f64 + 0.5) / dh_f) * ch) * sh_f - 0.5).clamp(0.0, sh_max);
            let y0 = sy.floor() as usize;
            let wy = ((sy - y0 as f64) * BILINEAR_SCALE).round() as u64;
            let wy0 = BILINEAR_SCALE as u64 - wy;
            let row0 = &src[y0 * src_stride..(y0 + 1) * src_stride];
            let y1 = (y0 + 1).min(sh - 1);
            let row1 = &src[y1 * src_stride..(y1 + 1) * src_stride];
            for (dx, tap) in x_taps.iter().enumerate() {
                let (i0, i1, wx, wx0) = (tap.x0_byte, tap.x1_byte, tap.wx, tap.wx0);
                let rb00 = (row0[i0] as u64) | ((row0[i0 + 2] as u64) << 32);
                let rb10 = (row0[i1] as u64) | ((row0[i1 + 2] as u64) << 32);
                let rb01 = (row1[i0] as u64) | ((row1[i0 + 2] as u64) << 32);
                let rb11 = (row1[i1] as u64) | ((row1[i1 + 2] as u64) << 32);
                let val_rb = (rb00 * wx0 + rb10 * wx) * wy0 + (rb01 * wx0 + rb11 * wx) * wy + BILINEAR_ROUND_RB;
                let g_top = row0[i0 + 1] as u32 * wx0 as u32 + row0[i1 + 1] as u32 * wx as u32;
                let g_bot = row1[i0 + 1] as u32 * wx0 as u32 + row1[i1 + 1] as u32 * wx as u32;
                let val_g = g_top * wy0 as u32 + g_bot * wy as u32 + BILINEAR_ROUND_G;
                let o = dx * 4;
                dst_row[o..o + 4].copy_from_slice(&[(val_rb >> BILINEAR_SHIFT) as u8, (val_g >> BILINEAR_SHIFT) as u8, (val_rb >> (BILINEAR_SHIFT + 32)) as u8, 255]);
            }
        }
    };
    let threads = if dw * dh >= PARALLEL_PIXEL_THRESHOLD { std::thread::available_parallelism().map_or(1, usize::from).min(dh).max(1) } else { 1 };
    if threads <= 1 {
        render_rows(0, out);
    } else {
        let rows_per = dh.div_ceil(threads);
        std::thread::scope(|s| {
            for (ci, chunk) in out.chunks_mut(rows_per * dst_stride).enumerate() { s.spawn(move || render_rows(ci * rows_per, chunk)); }
        });
    }
}

pub fn crop_and_scale_rgba(src: &[u8], src_dims: ValidDims, viewport: Viewport, dst_dims: ValidDims) -> Vec<u8> {
    let mut out = Vec::new();
    crop_and_scale_into(src, src_dims, viewport, dst_dims, &mut out);
    out
}

enum DrawOp {
    Ring { cx: f32, cy: f32, r: f32, w: f32, rgb: [u8; 3], alpha: f32 },
    Disc { cx: f32, cy: f32, r: f32, rgb: [u8; 3], alpha: f32 },
    Segment { x0: f32, y0: f32, x1: f32, y1: f32, w: f32, dashed: bool, rgb: [u8; 3], alpha: f32 },
}

#[derive(Debug, Clone)]
pub struct CursorSprite {
    pub w: usize,
    pub h: usize,
    pub hotspot_x: f32,
    pub hotspot_y: f32,
    data: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct CursorSprites(HashMap<String, CursorSprite>);

impl CursorSprites {
    pub fn load(registry: &BTreeMap<String, CursorSpec>) -> Result<Self, StylusError> {
        let mut map = HashMap::with_capacity(registry.len());
        for (id, spec) in registry {
            let pm = Pixmap::load_png(&spec.path).map_err(|e| StylusError::Png(format!("cursor `{id}` {}: {e}", spec.path.display())))?;
            let dims = ValidDims::try_new(pm.width(), pm.height())?;
            let (w, h) = (dims.w as usize, dims.h as usize);
            let hotspot_x = (spec.hotspot.x.get() * w as f64) as f32;
            let hotspot_y = (spec.hotspot.y.get() * h as f64) as f32;
            map.insert(id.clone(), CursorSprite { w, h, hotspot_x, hotspot_y, data: pm.take() });
        }
        Ok(Self(map))
    }

    pub fn get(&self, name: &str) -> Option<&CursorSprite> {
        self.0.get(name)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn arrow_sprite() -> &'static CursorSprite {
    static SPRITE: OnceLock<CursorSprite> = OnceLock::new();
    SPRITE.get_or_init(|| {
        let mut data = vec![0u8; SPRITE_W * SPRITE_H * 4];
        for py in 0..SPRITE_H {
            for px in 0..SPRITE_W {
                let (x, y) = (px as f32 + 0.5 - SPRITE_TIP, py as f32 + 0.5 - SPRITE_TIP);
                let mut inside = false;
                let mut min_d2 = f32::INFINITY;
                for i in 0..SPRITE_POLY.len() {
                    let ((ax, ay), (bx, by)) = (SPRITE_POLY[i], SPRITE_POLY[(i + 1) % SPRITE_POLY.len()]);
                    if (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay) { inside = !inside; }
                    let (dx, dy) = (bx - ax, by - ay);
                    let c = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    min_d2 = min_d2.min((x - (ax + dx * c)).powi(2) + (y - (ay + dy * c)).powi(2));
                }
                let sd = if inside { -min_d2.sqrt() } else { min_d2.sqrt() };
                let fill_cov = (0.5 - sd).clamp(0.0, 1.0);
                let out_cov = (SPRITE_OUTLINE_PX - sd).clamp(0.0, 1.0);
                if out_cov > MIN_COV {
                    let o = (py * SPRITE_W + px) * 4;
                    let rim = (out_cov - fill_cov).max(0.0);
                    data[o] = (255.0 * rim + SPRITE_FILL_RGB[0] * fill_cov).round() as u8;
                    data[o + 1] = (255.0 * rim + SPRITE_FILL_RGB[1] * fill_cov).round() as u8;
                    data[o + 2] = (255.0 * rim + SPRITE_FILL_RGB[2] * fill_cov).round() as u8;
                    data[o + 3] = (255.0 * out_cov).round() as u8;
                }
            }
        }
        CursorSprite { w: SPRITE_W, h: SPRITE_H, hotspot_x: SPRITE_TIP, hotspot_y: SPRITE_TIP, data }
    })
}

#[inline]
fn blend_over(dst: &mut [u8], rgb: [u8; 3], a: f32) {
    let inv = 1.0 - a;
    dst[0] = (dst[0] as f32 * inv + rgb[0] as f32 * a + 0.5).clamp(0.0, 255.0) as u8;
    dst[1] = (dst[1] as f32 * inv + rgb[1] as f32 * a + 0.5).clamp(0.0, 255.0) as u8;
    dst[2] = (dst[2] as f32 * inv + rgb[2] as f32 * a + 0.5).clamp(0.0, 255.0) as u8;
    dst[3] = 255;
}

fn bounds(min_x: f32, max_x: f32, min_y: f32, max_y: f32, w: usize, h: usize) -> (usize, usize, usize, usize) {
    (
        (min_x.floor() as isize).clamp(0, w as isize) as usize,
        (max_x.ceil() as isize).clamp(0, w as isize) as usize,
        (min_y.floor() as isize).clamp(0, h as isize) as usize,
        (max_y.ceil() as isize).clamp(0, h as isize) as usize,
    )
}

fn apply_op(op: &DrawOp, out: &mut [u8], dst_w: usize, dst_h: usize) {
    match *op {
        DrawOp::Ring { cx, cy, r, w, rgb, alpha } => {
            let pad = r + w * 0.5 + 1.0;
            let (x0, x1, y0, y1) = bounds(cx - pad, cx + pad, cy - pad, cy + pad, dst_w, dst_h);
            let hw = w * 0.5 + 0.5;
            for py in y0..y1 {
                for px in x0..x1 {
                    let cov = (hw - ((px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - r).abs()).clamp(0.0, 1.0);
                    if cov > MIN_COV { blend_over(&mut out[(py * dst_w + px) * 4..], rgb, alpha * cov); }
                }
            }
        }
        DrawOp::Disc { cx, cy, r, rgb, alpha } => {
            let pad = r + 1.0;
            let (x0, x1, y0, y1) = bounds(cx - pad, cx + pad, cy - pad, cy + pad, dst_w, dst_h);
            for py in y0..y1 {
                for px in x0..x1 {
                    let cov = (r + 0.5 - (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy)).clamp(0.0, 1.0);
                    if cov > MIN_COV { blend_over(&mut out[(py * dst_w + px) * 4..], rgb, alpha * cov); }
                }
            }
        }
        DrawOp::Segment { x0, y0, x1, y1, w, dashed, rgb, alpha } => {
            let len = (x1 - x0).hypot(y1 - y0);
            if len <= 1e-4 { return; }
            let pad = w * 0.5 + 1.0;
            let (bx0, bx1, by0, by1) = bounds(x0.min(x1) - pad, x0.max(x1) + pad, y0.min(y1) - pad, y0.max(y1) + pad, dst_w, dst_h);
            let (ux, uy, hw) = ((x1 - x0) / len, (y1 - y0) / len, w * 0.5 + 0.5);
            let period = (DASH_PERIOD_MULT * w).max(DASH_MIN_PERIOD);
            for py in by0..by1 {
                for px in bx0..bx1 {
                    let (dx, dy) = (px as f32 + 0.5 - x0, py as f32 + 0.5 - y0);
                    let proj = dx * ux + dy * uy;
                    if dashed && proj.rem_euclid(period) > period * DASH_DUTY { continue; }
                    let cp = proj.clamp(0.0, len);
                    let cov = (hw - (dx - ux * cp).hypot(dy - uy * cp)).clamp(0.0, 1.0);
                    if cov > MIN_COV { blend_over(&mut out[(py * dst_w + px) * 4..], rgb, alpha * cov); }
                }
            }
        }
    }
}

fn apply_cursor(sp: &CursorSprite, x: f32, y: f32, scale: f32, out: &mut [u8], dst_w: usize, dst_h: usize) {
    let inv_s = 1.0 / scale.max(MIN_CURSOR_SCALE);
    let (bx0, bx1, by0, by1) = bounds(
        x - sp.hotspot_x * scale - 1.0,
        x + (sp.w as f32 - sp.hotspot_x) * scale + 1.0,
        y - sp.hotspot_y * scale - 1.0,
        y + (sp.h as f32 - sp.hotspot_y) * scale + 1.0,
        dst_w,
        dst_h,
    );
    for py in by0..by1 {
        let sy = (py as f32 + 0.5 - y) * inv_s + sp.hotspot_y - 0.5;
        if sy < 0.0 || sy >= (sp.h - 1) as f32 { continue; }
        let (y0i, fy) = (sy.floor() as usize, sy - sy.floor());
        for px in bx0..bx1 {
            let sx = (px as f32 + 0.5 - x) * inv_s + sp.hotspot_x - 0.5;
            if sx < 0.0 || sx >= (sp.w - 1) as f32 { continue; }
            let (x0i, fx) = (sx.floor() as usize, sx - sx.floor());
            let bilerp = |c: usize| -> f32 {
                let i00 = (y0i * sp.w + x0i) * 4 + c;
                let i10 = i00 + 4;
                let i01 = i00 + sp.w * 4;
                let i11 = i01 + 4;
                (sp.data[i00] as f32 * (1.0 - fx) + sp.data[i10] as f32 * fx) * (1.0 - fy)
                    + (sp.data[i01] as f32 * (1.0 - fx) + sp.data[i11] as f32 * fx) * fy
            };
            let sa = bilerp(3) / 255.0;
            if sa > MIN_COV {
                let o = (py * dst_w + px) * 4;
                let inv_a = 1.0 - sa;
                out[o] = (out[o] as f32 * inv_a + bilerp(0) + 0.5).clamp(0.0, 255.0) as u8;
                out[o + 1] = (out[o + 1] as f32 * inv_a + bilerp(1) + 0.5).clamp(0.0, 255.0) as u8;
                out[o + 2] = (out[o + 2] as f32 * inv_a + bilerp(2) + 0.5).clamp(0.0, 255.0) as u8;
                out[o + 3] = 255;
            }
        }
    }
}

pub fn overlay_pointer_into(out: &mut [u8], dst_dims: ValidDims, viewport: Viewport, pf: &PointerFrame, cursor_scale: PosF64, cursors: &CursorSprites) {
    let (dw, dh) = (dst_dims.w as usize, dst_dims.h as usize);
    let to_px = |nx: f64, ny: f64| (
        ((nx - viewport.x.get()) / viewport.w.get()) * dst_dims.w as f64,
        ((ny - viewport.y.get()) / viewport.h.get()) * dst_dims.h as f64,
    );
    let (vx_f, vy_f) = to_px(pf.x, pf.y);
    let (vx, vy) = (vx_f as f32, vy_f as f32);
    let bs = ((dst_dims.w.min(dst_dims.h) as f64 / REF_DIM_PX).max(MIN_BASE_SCALE) * cursor_scale.get()) as f32;
    let mut emit = |op: DrawOp| apply_op(&op, out, dw, dh);

    if pf.dragging {
        if let Some((ox, oy)) = pf.drag_origin {
            let (ox, oy) = to_px(ox, oy);
            let (ox, oy) = (ox as f32, oy as f32);
            if (vx - ox).hypot(vy - oy) > DRAG_MIN_LEN_PX {
                emit(DrawOp::Segment { x0: ox, y0: oy, x1: vx, y1: vy, w: (DRAG_TETHER_W * bs).max(DRAG_TETHER_MIN_W), dashed: true, rgb: DRAG_TETHER_RGB, alpha: DRAG_TETHER_ALPHA });
            }
            emit(DrawOp::Disc { cx: ox, cy: oy, r: (DRAG_ORIGIN_R * bs).max(DRAG_ORIGIN_MIN_R), rgb: DRAG_TETHER_RGB, alpha: DRAG_ORIGIN_ALPHA });
        }
        let halo_r = (DRAG_HALO_R * bs).max(DRAG_HALO_MIN_R);
        emit(DrawOp::Disc { cx: vx, cy: vy, r: halo_r, rgb: DRAG_HALO_RGB, alpha: DRAG_HALO_FILL_ALPHA });
        emit(DrawOp::Ring { cx: vx, cy: vy, r: halo_r, w: (DRAG_TETHER_W * bs).max(DRAG_TETHER_MIN_W), rgb: DRAG_HALO_RGB, alpha: DRAG_HALO_RING_ALPHA });
    }
    for imp in &pf.active_impacts {
        let (ix_f, iy_f) = to_px(imp.x, imp.y);
        let (ix, iy) = (ix_f as f32, iy_f as f32);
        let p = imp.progress;
        let a = (1.0 - p.powf(RIPPLE_FADE_EXP)).clamp(0.0, 1.0) as f32;
        let eased = (1.0 - (1.0 - p).powi(3)) as f32;
        if imp.kind == PointerKind::Refused && a > MIN_COV {
            let (w, h) = ((REFUSED_W * bs).max(REFUSED_MIN_W), REFUSED_CROSS_HALF * bs);
            emit(DrawOp::Ring { cx: ix, cy: iy, r: (REFUSED_R0 + REFUSED_R_DELTA * eased) * bs, w, rgb: REFUSED_RGB, alpha: REFUSED_ALPHA * a });
            emit(DrawOp::Segment { x0: ix - h, y0: iy - h, x1: ix + h, y1: iy + h, w, dashed: false, rgb: REFUSED_RGB, alpha: REFUSED_ALPHA * a });
            emit(DrawOp::Segment { x0: ix + h, y0: iy - h, x1: ix - h, y1: iy + h, w, dashed: false, rgb: REFUSED_RGB, alpha: REFUSED_ALPHA * a });
        } else if a > MIN_COV {
            let w = (RIPPLE_W * bs).max(RIPPLE_MIN_W);
            emit(DrawOp::Ring { cx: ix, cy: iy, r: (RIPPLE_R0 + RIPPLE_R_DELTA * eased) * bs, w, rgb: RIPPLE_RGB, alpha: RIPPLE_ALPHA * a });
            if imp.kind == PointerKind::DoubleClick && p > DOUBLE_CLICK_DELAY {
                let p2 = ((p - DOUBLE_CLICK_DELAY) / (1.0 - DOUBLE_CLICK_DELAY)).clamp(0.0, 1.0);
                let a2 = ((1.0 - p2.powf(RIPPLE_FADE_EXP)) * RIPPLE_ALPHA as f64).clamp(0.0, 1.0) as f32;
                let e2 = (1.0 - (1.0 - p2).powi(3)) as f32;
                if a2 > MIN_COV { emit(DrawOp::Ring { cx: ix, cy: iy, r: (RIPPLE_R0 + RIPPLE_R_DELTA * e2) * bs, w, rgb: RIPPLE_RGB, alpha: a2 }); }
            }
        }
    }
    if pf.visible {
        let sp = pf.cursor.as_deref().and_then(|id| cursors.get(id)).unwrap_or_else(|| arrow_sprite());
        apply_cursor(sp, vx, vy, bs, out, dw, dh);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn composite_frame_into(
    frame_rgba: &[u8], src_dims: ValidDims, dst_dims: ValidDims,
    pointer: Option<&PointerFrame>, viewport: Viewport, cursor_scale: PosF64, cursors: &CursorSprites, out: &mut Vec<u8>,
) {
    crop_and_scale_into(frame_rgba, src_dims, viewport, dst_dims, out);
    if let Some(pf) = pointer {
        overlay_pointer_into(out, dst_dims, viewport, pf, cursor_scale, cursors);
    }
}

pub fn composite_frame(
    frame_rgba: &[u8], src_dims: ValidDims, dst_dims: ValidDims,
    pointer: Option<&PointerFrame>, viewport: Viewport, cursor_scale: PosF64, cursors: &CursorSprites,
) -> Pixmap {
    let mut out = Vec::new();
    composite_frame_into(frame_rgba, src_dims, dst_dims, pointer, viewport, cursor_scale, cursors, &mut out);
    Pixmap::from_vec(out, tiny_skia::IntSize::from_wh(dst_dims.w, dst_dims.h).unwrap()).unwrap()
}

pub fn rgba_to_yuv420p_into(rgba: &[u8], dims: ValidDims, yuv: &mut Vec<u8>) {
    let even = dims.even_for_video();
    let (w, h) = (even.w as usize, even.h as usize);
    let y_len = w * h;
    let uv_len = (w / 2) * (h / 2);
    yuv.resize(y_len + 2 * uv_len, 0);
    if rgba.len() < y_len * 4 { return; }

    let (y_plane, uv_planes) = yuv.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);
    let (rgba_stride, uv_stride) = (w * 4, w / 2);

    let convert_pairs = |y_chunk: &mut [u8], u_chunk: &mut [u8], v_chunk: &mut [u8], rgba_chunk: &[u8]| {
        for ((yr, ur), (vr, rr)) in y_chunk.chunks_exact_mut(w * 2).zip(u_chunk.chunks_exact_mut(uv_stride)).zip(v_chunk.chunks_exact_mut(uv_stride).zip(rgba_chunk.chunks_exact(rgba_stride * 2))) {
            let (src0, src1) = rr.split_at(rgba_stride);
            let (dst0, dst1) = yr.split_at_mut(w);
            for cx in 0..uv_stride {
                let (s0, s1, dx) = (&src0[cx * 8..cx * 8 + 8], &src1[cx * 8..cx * 8 + 8], cx * 2);
                let (r00, g00, b00) = (s0[0] as i32, s0[1] as i32, s0[2] as i32);
                let (r01, g01, b01) = (s0[4] as i32, s0[5] as i32, s0[6] as i32);
                let (r10, g10, b10) = (s1[0] as i32, s1[1] as i32, s1[2] as i32);
                let (r11, g11, b11) = (s1[4] as i32, s1[5] as i32, s1[6] as i32);
                dst0[dx] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16) as u8;
                dst0[dx + 1] = (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16) as u8;
                dst1[dx] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16) as u8;
                dst1[dx + 1] = (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16) as u8;
                let (r, g, b) = ((r00 + r01 + r10 + r11 + 2) >> 2, (g00 + g01 + g10 + g11 + 2) >> 2, (b00 + b01 + b10 + b11 + 2) >> 2);
                ur[cx] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                vr[cx] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
    };

    let pairs = h / 2;
    let threads = if y_len >= PARALLEL_PIXEL_THRESHOLD { std::thread::available_parallelism().map_or(1, usize::from).min(pairs).max(1) } else { 1 };
    if threads <= 1 {
        convert_pairs(y_plane, u_plane, v_plane, &rgba[..y_len * 4]);
    } else {
        let p_chunk = pairs.div_ceil(threads);
        std::thread::scope(|s| {
            for ((yc, uc), (vc, rc)) in y_plane.chunks_mut(p_chunk * w * 2).zip(u_plane.chunks_mut(p_chunk * uv_stride)).zip(v_plane.chunks_mut(p_chunk * uv_stride).zip(rgba[..y_len * 4].chunks(p_chunk * rgba_stride * 2))) {
                s.spawn(move || convert_pairs(yc, uc, vc, rc));
            }
        });
    }
}

pub fn compose_frame_grid(tiles: &[Pixmap], cols: u32, tile_dims: ValidDims) -> Option<(Pixmap, u32, u32)> {
    if tiles.is_empty() || cols == 0 { return None; }
    let (tile_w, tile_h) = (tile_dims.w, tile_dims.h);
    let actual_cols = cols.min(tiles.len() as u32).max(1);
    let rows = (tiles.len() as u32).div_ceil(actual_cols);
    let grid_w = actual_cols.checked_mul(tile_w)?.checked_add((actual_cols + 1) * GRID_PAD_PX)?;
    let grid_h = rows.checked_mul(tile_h)?.checked_add((rows + 1) * GRID_PAD_PX)?;
    let mut grid = Pixmap::new(grid_w, grid_h)?;
    grid.fill(Color::from_rgba8(GRID_BG_RGBA.0, GRID_BG_RGBA.1, GRID_BG_RGBA.2, GRID_BG_RGBA.3));
    let dst = grid.data_mut();
    for (idx, tile) in tiles.iter().enumerate() {
        let (c, r) = ((idx as u32) % actual_cols, (idx as u32) / actual_cols);
        let (ox, oy) = (GRID_PAD_PX + c * (tile_w + GRID_PAD_PX), GRID_PAD_PX + r * (tile_h + GRID_PAD_PX));
        let (bx0, by0, bx1, by1) = (ox - 1, oy - 1, (ox + tile_w).min(grid_w - 1), (oy + tile_h).min(grid_h - 1));
        for by in by0..=by1 { for bx in [bx0, bx1] { let p = ((by * grid_w + bx) * 4) as usize; dst[p..p + 4].copy_from_slice(&GRID_BORDER_RGBA); } }
        for bx in bx0..=bx1 { for by in [by0, by1] { let p = ((by * grid_w + bx) * 4) as usize; dst[p..p + 4].copy_from_slice(&GRID_BORDER_RGBA); } }
        let (tw, th) = (tile.width().min(tile_w), tile.height().min(tile_h));
        let (src, src_stride, row_bytes) = (tile.data(), tile.width() as usize * 4, tw as usize * 4);
        for ty in 0..th {
            let (s_off, d_off) = (ty as usize * src_stride, (((oy + ty) * grid_w + ox) * 4) as usize);
            dst[d_off..d_off + row_bytes].copy_from_slice(&src[s_off..s_off + row_bytes]);
        }
    }
    Some((grid, actual_cols, rows))
}
