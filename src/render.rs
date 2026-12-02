use crate::camera::CameraFrame;
use crate::model::{CursorShape, MotionConfig};
use crate::track::PointerFrame;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, StrokeDash,
    Transform,
};

pub fn blank_canvas(width: u32, height: u32) -> Vec<u8> {
    let mut buf = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let on_grid = (x % 64 == 0) || (y % 64 == 0);
            let (r, g, b) = if on_grid {
                (34u8, 41u8, 54u8)
            } else {
                (20u8, 24u8, 33u8)
            };
            buf[idx] = r;
            buf[idx + 1] = g;
            buf[idx + 2] = b;
            buf[idx + 3] = 255;
        }
    }
    buf
}

#[allow(clippy::too_many_arguments)]
pub fn crop_and_scale_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    crop_x: f64,
    crop_y: f64,
    crop_w: f64,
    crop_h: f64,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let expected = src_w as usize * src_h as usize * 4;
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || src.len() < expected {
        return vec![0u8; dst_w as usize * dst_h as usize * 4];
    }

    if src_w == dst_w
        && src_h == dst_h
        && crop_x.abs() < 1e-9
        && crop_y.abs() < 1e-9
        && (crop_w - 1.0).abs() < 1e-9
        && (crop_h - 1.0).abs() < 1e-9
    {
        let mut out = src[..expected].to_vec();
        for px in out.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        return out;
    }

    let mut out = vec![0u8; dst_w as usize * dst_h as usize * 4];
    let sw_max = (src_w - 1) as f64;
    let sh_max = (src_h - 1) as f64;
    let sw_f = src_w as f64;
    let sh_f = src_h as f64;
    let dw_f = dst_w as f64;
    let dh_f = dst_h as f64;

    for dy in 0..dst_h {
        let ny = crop_y + ((dy as f64 + 0.5) / dh_f) * crop_h;
        let sy = (ny * sh_f - 0.5).clamp(0.0, sh_max);
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(src_h - 1);
        let fy = sy - y0 as f64;
        let wy0 = 1.0 - fy;

        for dx in 0..dst_w {
            let nx = crop_x + ((dx as f64 + 0.5) / dw_f) * crop_w;
            let sx = (nx * sw_f - 0.5).clamp(0.0, sw_max);
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(src_w - 1);
            let fx = sx - x0 as f64;
            let wx0 = 1.0 - fx;

            let i00 = ((y0 * src_w + x0) * 4) as usize;
            let i10 = ((y0 * src_w + x1) * 4) as usize;
            let i01 = ((y1 * src_w + x0) * 4) as usize;
            let i11 = ((y1 * src_w + x1) * 4) as usize;
            let out_i = ((dy * dst_w + dx) * 4) as usize;

            for c in 0..3 {
                let top = src[i00 + c] as f64 * wx0 + src[i10 + c] as f64 * fx;
                let bot = src[i01 + c] as f64 * wx0 + src[i11 + c] as f64 * fx;
                let v = (top * wy0 + bot * fy).round().clamp(0.0, 255.0) as u8;
                out[out_i + c] = v;
            }
            out[out_i + 3] = 255;
        }
    }

    out
}

fn build_arrow_path() -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 0.0);
    pb.line_to(0.0, 30.0);
    pb.line_to(7.0, 23.0);
    pb.line_to(12.2, 34.5);
    pb.line_to(16.6, 32.5);
    pb.line_to(11.4, 21.0);
    pb.line_to(21.5, 21.0);
    pb.close();
    pb.finish().unwrap()
}

fn build_hand_path() -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(0.0, 0.0);
    pb.line_to(-3.5, 4.0);
    pb.line_to(-3.5, 17.0);
    pb.line_to(-8.5, 13.5);
    pb.line_to(-11.5, 17.5);
    pb.line_to(-3.0, 28.0);
    pb.line_to(12.0, 28.0);
    pb.line_to(14.5, 16.0);
    pb.line_to(11.5, 12.0);
    pb.line_to(3.5, 12.0);
    pb.line_to(3.5, 4.0);
    pb.close();
    pb.finish().unwrap()
}

fn build_text_path() -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(-6.0, -14.0);
    pb.line_to(6.0, -14.0);
    pb.move_to(0.0, -14.0);
    pb.line_to(0.0, 14.0);
    pb.move_to(-6.0, 14.0);
    pb.line_to(6.0, 14.0);
    pb.finish().unwrap()
}

fn build_crosshair_path() -> Path {
    let mut pb = PathBuilder::new();
    pb.move_to(-14.0, 0.0);
    pb.line_to(14.0, 0.0);
    pb.move_to(0.0, -14.0);
    pb.line_to(0.0, 14.0);
    pb.finish().unwrap()
}

fn draw_ripple(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    progress: f64,
    base_scale: f32,
    alpha: f64,
    double_click: bool,
) {
    let draw_ring = |pm: &mut Pixmap, p: f64| {
        let eased = 1.0 - (1.0 - p).powi(3);
        let radius = ((8.0 + 34.0 * eased) as f32) * base_scale;
        let ring_alpha = ((1.0 - p.powf(1.3)) * 0.80 * alpha).clamp(0.0, 1.0);
        if ring_alpha <= 0.01 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.push_circle(x, y, radius);
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba(0.25, 0.65, 1.0, ring_alpha as f32).unwrap());
            paint.anti_alias = true;
            let stroke = Stroke {
                width: (2.8 * base_scale).max(1.2),
                ..Stroke::default()
            };
            pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    };

    draw_ring(pixmap, progress);
    if double_click && progress > 0.18 {
        let p2 = ((progress - 0.18) / 0.82).clamp(0.0, 1.0);
        draw_ring(pixmap, p2);
    }
}

fn draw_drag_feedback(
    pixmap: &mut Pixmap,
    vx_px: f32,
    vy_px: f32,
    origin_px: Option<(f32, f32)>,
    base_scale: f32,
    alpha: f64,
) {
    let a = alpha.clamp(0.0, 1.0) as f32;
    if a <= 0.005 {
        return;
    }

    if let Some((ox, oy)) = origin_px {
        let dist = (vx_px - ox).hypot(vy_px - oy);
        if dist > 4.0 {
            let mut pb = PathBuilder::new();
            pb.move_to(ox, oy);
            pb.line_to(vx_px, vy_px);
            if let Some(path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba(0.28, 0.72, 1.0, 0.70 * a).unwrap());
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: (2.2 * base_scale).max(1.2),
                    line_cap: LineCap::Round,
                    dash: StrokeDash::new(vec![6.0 * base_scale, 5.0 * base_scale], 0.0),
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }

        let mut dot_pb = PathBuilder::new();
        dot_pb.push_circle(ox, oy, (4.5 * base_scale).max(2.5));
        if let Some(dot) = dot_pb.finish() {
            let mut fill_paint = Paint::default();
            fill_paint.set_color(Color::from_rgba(0.28, 0.72, 1.0, 0.90 * a).unwrap());
            fill_paint.anti_alias = true;
            pixmap.fill_path(
                &dot,
                &fill_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );

            let mut border_paint = Paint::default();
            border_paint.set_color(Color::from_rgba(1.0, 1.0, 1.0, 0.92 * a).unwrap());
            border_paint.anti_alias = true;
            let border = Stroke {
                width: (1.6 * base_scale).max(1.0),
                ..Stroke::default()
            };
            pixmap.stroke_path(&dot, &border_paint, &border, Transform::identity(), None);
        }
    }

    let mut halo_pb = PathBuilder::new();
    halo_pb.push_circle(vx_px, vy_px, (12.0 * base_scale).max(6.0));
    if let Some(halo) = halo_pb.finish() {
        let mut halo_fill = Paint::default();
        halo_fill.set_color(Color::from_rgba(0.25, 0.65, 1.0, 0.20 * a).unwrap());
        halo_fill.anti_alias = true;
        pixmap.fill_path(
            &halo,
            &halo_fill,
            FillRule::Winding,
            Transform::identity(),
            None,
        );

        let mut halo_ring = Paint::default();
        halo_ring.set_color(Color::from_rgba(0.25, 0.65, 1.0, 0.85 * a).unwrap());
        halo_ring.anti_alias = true;
        let stroke = Stroke {
            width: (2.2 * base_scale).max(1.2),
            ..Stroke::default()
        };
        pixmap.stroke_path(&halo, &halo_ring, &stroke, Transform::identity(), None);
    }
}

fn draw_cursor_instance(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    scale: f32,
    rotation_deg: f32,
    alpha: f32,
    shape: CursorShape,
) {
    if alpha <= 0.005 || shape == CursorShape::Hidden {
        return;
    }

    let transform = Transform::from_scale(scale, scale)
        .post_rotate(rotation_deg)
        .post_translate(x, y);

    match shape {
        CursorShape::Arrow | CursorShape::Hand => {
            let path = if shape == CursorShape::Arrow {
                build_arrow_path()
            } else {
                build_hand_path()
            };

            let shadow_tf = Transform::from_scale(scale, scale)
                .post_rotate(rotation_deg)
                .post_translate(x + 1.5 * scale, y + 2.2 * scale);
            let mut shadow_paint = Paint::default();
            shadow_paint.set_color(Color::from_rgba(0.0, 0.0, 0.0, 0.35 * alpha).unwrap());
            shadow_paint.anti_alias = true;
            pixmap.fill_path(&path, &shadow_paint, FillRule::Winding, shadow_tf, None);

            let mut fill_paint = Paint::default();
            fill_paint.set_color(Color::from_rgba(0.07, 0.08, 0.10, alpha).unwrap());
            fill_paint.anti_alias = true;
            pixmap.fill_path(&path, &fill_paint, FillRule::Winding, transform, None);

            let mut stroke_paint = Paint::default();
            stroke_paint.set_color(Color::from_rgba(1.0, 1.0, 1.0, alpha).unwrap());
            stroke_paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.2,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &stroke_paint, &stroke, transform, None);
        }
        CursorShape::Text | CursorShape::Crosshair => {
            let path = if shape == CursorShape::Text {
                build_text_path()
            } else {
                build_crosshair_path()
            };

            let mut halo_paint = Paint::default();
            halo_paint.set_color(Color::from_rgba(1.0, 1.0, 1.0, 0.90 * alpha).unwrap());
            halo_paint.anti_alias = true;
            let halo_stroke = Stroke {
                width: 4.0,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &halo_paint, &halo_stroke, transform, None);

            let mut core_paint = Paint::default();
            core_paint.set_color(Color::from_rgba(0.07, 0.08, 0.10, alpha).unwrap());
            core_paint.anti_alias = true;
            let core_stroke = Stroke {
                width: 1.8,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &core_paint, &core_stroke, transform, None);
        }
        CursorShape::Hidden => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub fn composite_frame(
    frame_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    pointer: Option<&PointerFrame>,
    camera: &CameraFrame,
    motion: &MotionConfig,
    fps: f64,
) -> Pixmap {
    let cropped = crop_and_scale_rgba(
        frame_rgba,
        src_w,
        src_h,
        camera.crop_x,
        camera.crop_y,
        camera.crop_w,
        camera.crop_h,
        dst_w,
        dst_h,
    );
    let size = tiny_skia::IntSize::from_wh(dst_w.max(1), dst_h.max(1)).unwrap();
    let mut pixmap = Pixmap::from_vec(cropped, size).unwrap();

    let Some(pf) = pointer else {
        return pixmap;
    };
    if pf.alpha <= 0.005 {
        return pixmap;
    }

    let vx_px = ((pf.x - camera.crop_x) / camera.crop_w) * dst_w as f64;
    let vy_px = ((pf.y - camera.crop_y) / camera.crop_h) * dst_h as f64;
    let short_edge = (dst_w.min(dst_h) as f64).max(1.0);
    let base_scale = (short_edge / 1080.0).max(0.5) * motion.cursor_scale;

    if pf.dragging {
        let origin_px = pf.drag_origin.map(|(ox, oy)| {
            (
                (((ox - camera.crop_x) / camera.crop_w) * dst_w as f64) as f32,
                (((oy - camera.crop_y) / camera.crop_h) * dst_h as f64) as f32,
            )
        });
        draw_drag_feedback(
            &mut pixmap,
            vx_px as f32,
            vy_px as f32,
            origin_px,
            base_scale as f32,
            pf.alpha,
        );
    }

    if let Some(progress) = pf.click_progress {
        draw_ripple(
            &mut pixmap,
            vx_px as f32,
            vy_px as f32,
            progress,
            base_scale as f32,
            pf.alpha,
            pf.double_click,
        );
    }

    if pf.cursor != CursorShape::Hidden {
        let total_scale = (base_scale * pf.press_scale) as f32;
        let rot_deg = pf.rotation.to_degrees() as f32;

        let dvx_px = (pf.vx / camera.crop_w) * dst_w as f64 / fps.max(1.0);
        let dvy_px = (pf.vy / camera.crop_h) * dst_h as f64 / fps.max(1.0);
        let speed_px = dvx_px.hypot(dvy_px);

        if motion.motion_blur_samples > 1 && speed_px > 2.5 && motion.motion_blur_shutter > 0.0 {
            let n = motion.motion_blur_samples;
            for k in (1..n).rev() {
                let frac = (k as f64) / (n as f64);
                let ox = vx_px - dvx_px * motion.motion_blur_shutter * frac;
                let oy = vy_px - dvy_px * motion.motion_blur_shutter * frac;
                let ghost_alpha = (pf.alpha * (1.0 - frac) * 0.35) as f32;
                draw_cursor_instance(
                    &mut pixmap,
                    ox as f32,
                    oy as f32,
                    total_scale,
                    rot_deg,
                    ghost_alpha,
                    pf.cursor,
                );
            }
        }

        draw_cursor_instance(
            &mut pixmap,
            vx_px as f32,
            vy_px as f32,
            total_scale,
            rot_deg,
            pf.alpha as f32,
            pf.cursor,
        );
    }

    pixmap
}

pub fn compose_frame_grid(
    tiles: &[Pixmap],
    cols: u32,
    tile_w: u32,
    tile_h: u32,
) -> Option<(Pixmap, u32, u32)> {
    if tiles.is_empty() || cols == 0 || tile_w == 0 || tile_h == 0 {
        return None;
    }
    let pad = 4u32;
    let actual_cols = cols.min(tiles.len() as u32).max(1);
    let rows = (tiles.len() as u32).div_ceil(actual_cols);
    let grid_w = actual_cols * tile_w + (actual_cols + 1) * pad;
    let grid_h = rows * tile_h + (rows + 1) * pad;

    let mut grid = Pixmap::new(grid_w, grid_h)?;
    grid.fill(Color::from_rgba8(15, 19, 26, 255));
    let dst = grid.data_mut();

    for (idx, tile) in tiles.iter().enumerate() {
        let c = (idx as u32) % actual_cols;
        let r = (idx as u32) / actual_cols;
        let ox = pad + c * (tile_w + pad);
        let oy = pad + r * (tile_h + pad);

        let bx0 = ox.saturating_sub(1);
        let by0 = oy.saturating_sub(1);
        let bx1 = (ox + tile_w).min(grid_w - 1);
        let by1 = (oy + tile_h).min(grid_h - 1);

        for by in by0..=by1 {
            for bx in [bx0, bx1] {
                let p = ((by * grid_w + bx) * 4) as usize;
                dst[p..p + 4].copy_from_slice(&[70, 82, 104, 255]);
            }
        }
        for bx in bx0..=bx1 {
            for by in [by0, by1] {
                let p = ((by * grid_w + bx) * 4) as usize;
                dst[p..p + 4].copy_from_slice(&[70, 82, 104, 255]);
            }
        }

        let tw = tile.width().min(tile_w);
        let th = tile.height().min(tile_h);
        let src = tile.data();
        let src_stride = tile.width() as usize * 4;
        let row_bytes = tw as usize * 4;

        for ty in 0..th {
            let src_off = ty as usize * src_stride;
            let dst_off = (((oy + ty) * grid_w + ox) * 4) as usize;
            dst[dst_off..dst_off + row_bytes].copy_from_slice(&src[src_off..src_off + row_bytes]);
        }
    }

    Some((grid, actual_cols, rows))
}
