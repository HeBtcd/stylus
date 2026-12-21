use clap::ValueEnum;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

pub const MAX_DIM: u32 = 8192;
pub const MAX_FRAMES: usize = 36_000;
pub const MAX_FPS: f64 = 240.0;
pub const DEFAULT_ZOOM_SCALE: f64 = 1.85;
pub const DEFAULT_CURSOR_SCALE: f64 = 1.0;
pub const DEFAULT_STEP_DURATION_SEC: f64 = 0.5;
pub const DEFAULT_FPS: f64 = 60.0;
pub const DEFAULT_COLS: u32 = 4;
pub const DEFAULT_TILE_WIDTH: u32 = 480;
pub const MIN_TILE_WIDTH: u32 = 16;
pub(crate) const EPS: f64 = 1e-9;

#[derive(Debug)]
pub enum StylusError {
    Io(std::io::Error),
    Parse(String),
    Validation(Vec<String>),
    Quota(String),
    Png(String),
    Ffmpeg(String),
    Cli(String),
}

impl fmt::Display for StylusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Parse(s) => write!(f, "parse: {s}"),
            Self::Validation(errs) => write!(f, "validation: {}", errs.join("; ")),
            Self::Quota(s) => write!(f, "quota: {s}"),
            Self::Png(s) => write!(f, "png: {s}"),
            Self::Ffmpeg(s) => write!(f, "ffmpeg: {s}"),
            Self::Cli(s) => write!(f, "cli: {s}"),
        }
    }
}

impl std::error::Error for StylusError {}

impl From<std::io::Error> for StylusError {
    fn from(e: std::io::Error) -> Self { Self::Io(e) }
}

fn canon_zero(v: f64) -> f64 { if v == 0.0 { 0.0 } else { v } }

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Unit(f64);

impl Unit {
    pub const ZERO: Self = Self(0.0);
    pub const ONE: Self = Self(1.0);
    pub const HALF: Self = Self(0.5);

    pub fn try_new(v: f64) -> Option<Self> {
        (v.is_finite() && (0.0..=1.0).contains(&v)).then(|| Self(canon_zero(v)))
    }

    pub fn from_ratio(num: f64, den: f64) -> Option<Self> {
        if !num.is_finite() || !den.is_finite() || den <= 0.0 { return None; }
        let r = num / den;
        (r.is_finite()).then(|| Self(canon_zero(r.clamp(0.0, 1.0))))
    }

    pub(crate) fn clamp_unit(v: f64) -> Self {
        Self(canon_zero(v.clamp(0.0, 1.0)))
    }

    pub fn get(self) -> f64 { self.0 }
    pub fn bits(self) -> u64 { self.0.to_bits() }

    pub fn lerp(self, other: Self, t: Self) -> Self {
        let u = t.0;
        Self(canon_zero((self.0 * (1.0 - u) + other.0 * u).clamp(0.0, 1.0)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitPoint {
    pub x: Unit,
    pub y: Unit,
}

impl UnitPoint {
    pub const CENTER: Self = Self { x: Unit::HALF, y: Unit::HALF };

    pub fn try_new(x: f64, y: f64) -> Option<Self> {
        Some(Self { x: Unit::try_new(x)?, y: Unit::try_new(y)? })
    }

    pub fn lerp(self, other: Self, t: Unit) -> Self {
        Self { x: self.x.lerp(other.x, t), y: self.y.lerp(other.y, t) }
    }

    pub fn dist(self, other: Self) -> f64 {
        (other.x.get() - self.x.get()).hypot(other.y.get() - self.y.get())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct NonNeg(f64);

impl NonNeg {
    pub const ZERO: Self = Self(0.0);

    pub fn try_new(v: f64) -> Option<Self> {
        (v.is_finite() && v >= 0.0).then(|| Self(canon_zero(v)))
    }

    pub fn get(self) -> f64 { self.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct PosF64(f64);

impl PosF64 {
    pub const ONE: Self = Self(1.0);

    pub fn try_new(v: f64) -> Option<Self> {
        (v.is_finite() && v > 0.0).then_some(Self(v))
    }

    pub fn get(self) -> f64 { self.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Zoom(f64);

impl Zoom {
    pub const ONE: Self = Self(1.0);

    pub fn try_new(v: f64) -> Option<Self> {
        (v.is_finite() && v >= 1.0).then_some(Self(v))
    }

    pub fn get(self) -> f64 { self.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidDims {
    pub w: u32,
    pub h: u32,
}

impl ValidDims {
    pub fn try_new(w: u32, h: u32) -> Result<Self, StylusError> {
        if !(2..=MAX_DIM).contains(&w) || !(2..=MAX_DIM).contains(&h) {
            return Err(StylusError::Quota(format!("dimensions {w}x{h} outside [2, {MAX_DIM}]")));
        }
        Ok(Self { w, h })
    }

    pub fn even_for_video(self) -> Self {
        Self { w: (self.w + (self.w & 1)).min(MAX_DIM), h: (self.h + (self.h & 1)).min(MAX_DIM) }
    }

    pub fn rgba_bytes(self) -> usize { self.w as usize * self.h as usize * 4 }
    pub fn yuv420p_bytes(self) -> usize { (self.w as usize * self.h as usize * 3) / 2 }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub x: Unit,
    pub y: Unit,
    pub w: Unit,
    pub h: Unit,
}

impl Viewport {
    pub const FULL: Self = Self { x: Unit::ZERO, y: Unit::ZERO, w: Unit::ONE, h: Unit::ONE };

    pub fn is_identity(self) -> bool {
        self.x.get().abs() < EPS
            && self.y.get().abs() < EPS
            && (self.w.get() - 1.0).abs() < EPS
            && (self.h.get() - 1.0).abs() < EPS
    }

    pub fn bits(self) -> [u64; 4] {
        [self.x.bits(), self.y.bits(), self.w.bits(), self.h.bits()]
    }
}

pub(crate) fn smoother_step(u: Unit) -> Unit {
    let c = u.get();
    Unit::clamp_unit(c * c * c * (10.0 + c * (-15.0 + 6.0 * c)))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerParams {
    pub fitts_a_sec: f64,
    pub fitts_b_sec: f64,
    pub min_move_sec: f64,
    pub max_move_sec: f64,
    pub default_target_frac: f64,
    pub min_target_frac: f64,
    pub impact_dwell_max_sec: f64,
    pub impact_dwell_gap_frac: f64,
    pub ripple_sec: f64,
    pub dedup_eps_sec: f64,
}

impl Default for PointerParams {
    fn default() -> Self {
        Self {
            fitts_a_sec: 0.14,
            fitts_b_sec: 0.11,
            min_move_sec: 0.16,
            max_move_sec: 0.72,
            default_target_frac: 1.0 / 20.0,
            min_target_frac: 1e-4,
            impact_dwell_max_sec: 0.08,
            impact_dwell_gap_frac: 0.15,
            ripple_sec: 0.42,
            dedup_eps_sec: 1e-7,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraParams {
    pub default_hold_sec: f64,
    pub ramp_sec: f64,
    pub snap_edges_frac: f64,
    pub snap_edges_cap_frac: f64,
    pub zoom_identity_eps: f64,
    pub dedup_eps_sec: f64,
}

impl Default for CameraParams {
    fn default() -> Self {
        Self {
            default_hold_sec: 1.2,
            ramp_sec: 0.35,
            snap_edges_frac: 0.25,
            snap_edges_cap_frac: 0.45,
            zoom_identity_eps: 1e-4,
            dedup_eps_sec: 1e-7,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum CoordSpace { #[default] Normalized, Pixels }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerKind { Move, Click, DoubleClick, Refused }

impl PointerKind {
    pub fn is_impact(self) -> bool { !matches!(self, Self::Move) }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetBox { pub x: f64, pub y: f64, pub w: PosF64, pub h: PosF64 }

#[derive(Debug, Clone, PartialEq)]
pub struct PointerEvent {
    pub t: NonNeg,
    pub pos: UnitPoint,
    pub kind: PointerKind,
    pub target_box: Option<TargetBox>,
    pub drag_origin: Option<UnitPoint>,
}

impl PointerEvent {
    pub fn is_focus_event(&self) -> bool {
        self.kind.is_impact() || self.drag_origin.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraKeyframe {
    pub t: NonNeg,
    pub focus: UnitPoint,
    pub zoom: Zoom,
    pub hold: NonNeg,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimedFrame {
    pub t: NonNeg,
    pub path: PathBuf,
}

pub fn derive_camera_keyframes(events: &[PointerEvent], zoom: Zoom, hold: NonNeg) -> Vec<CameraKeyframe> {
    events.iter()
        .filter(|e| e.is_focus_event())
        .map(|e| CameraKeyframe { t: e.t, focus: e.pos, zoom, hold })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTargetBox { x: f64, y: f64, w: f64, h: f64 }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPointerEvent {
    t: f64,
    x: f64,
    y: f64,
    kind: PointerKind,
    #[serde(default)] target_box: Option<RawTargetBox>,
    #[serde(default)] drag_origin: Option<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCameraKeyframe {
    t: f64,
    x: f64,
    y: f64,
    zoom: f64,
    #[serde(default)] hold: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTimedFrame {
    t: f64,
    path: PathBuf,
}

fn parse_json_or_jsonl<T: DeserializeOwned>(text: &str, label: &str) -> Result<Vec<T>, StylusError> {
    let trimmed = text.trim();
    if trimmed.is_empty() { return Ok(Vec::new()); }
    if trimmed.starts_with('[') {
        return serde_json::from_str::<Vec<T>>(trimmed).map_err(|e| StylusError::Parse(format!("{label}{e}")));
    }
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| serde_json::from_str::<T>(l.trim()).map_err(|e| StylusError::Parse(format!("{label}line {}: {e}", i + 1))))
        .collect()
}

fn resolve_scale(coords: CoordSpace, dims: Option<ValidDims>) -> Result<Option<(f64, f64)>, StylusError> {
    match coords {
        CoordSpace::Normalized => Ok(None),
        CoordSpace::Pixels => match dims {
            Some(d) => Ok(Some((d.w as f64, d.h as f64))),
            None => Err(StylusError::Validation(vec!["pixels coordinate space requires --width and --height".into()])),
        },
    }
}

fn parse_point(x: f64, y: f64, scale: Option<(f64, f64)>, ctx: &str, errors: &mut Vec<String>) -> Option<UnitPoint> {
    let (nx, ny) = match scale { Some((w, h)) => (x / w, y / h), None => (x, y) };
    match UnitPoint::try_new(nx, ny) {
        Some(p) => Some(p),
        None => { errors.push(format!("{ctx}: ({nx}, {ny}) outside [0, 1]")); None }
    }
}

pub fn parse_pointer_events(text: &str, coords: CoordSpace, dims: Option<ValidDims>) -> Result<Vec<PointerEvent>, StylusError> {
    let raw: Vec<RawPointerEvent> = parse_json_or_jsonl(text, "")?;
    let scale = resolve_scale(coords, dims)?;
    let (mut errors, mut out) = (Vec::new(), Vec::with_capacity(raw.len()));
    for (i, r) in raw.into_iter().enumerate() {
        let t = NonNeg::try_new(r.t).or_else(|| { errors.push(format!("event[{i}].t")); None });
        let pos = parse_point(r.x, r.y, scale, &format!("event[{i}]"), &mut errors);
        let drag_origin = match r.drag_origin {
            Some([ox, oy]) => parse_point(ox, oy, scale, &format!("event[{i}].drag_origin"), &mut errors),
            None => None,
        };
        let target_box = match r.target_box {
            Some(tb) => {
                let (bx, by, bw, bh) = match scale {
                    Some((w, h)) => (tb.x / w, tb.y / h, tb.w / w, tb.h / h),
                    None => (tb.x, tb.y, tb.w, tb.h),
                };
                match (bx.is_finite(), by.is_finite(), PosF64::try_new(bw), PosF64::try_new(bh)) {
                    (true, true, Some(w), Some(h)) => Some(TargetBox { x: bx, y: by, w, h }),
                    _ => { errors.push(format!("event[{i}].target_box")); None }
                }
            }
            None => None,
        };
        if let (Some(t), Some(pos)) = (t, pos) {
            out.push(PointerEvent { t, pos, kind: r.kind, target_box, drag_origin });
        }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    out.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()));
    Ok(out)
}

pub fn parse_camera_keyframes(text: &str, coords: CoordSpace, dims: Option<ValidDims>, default_hold: NonNeg) -> Result<Vec<CameraKeyframe>, StylusError> {
    let raw: Vec<RawCameraKeyframe> = parse_json_or_jsonl(text, "camera ")?;
    let scale = resolve_scale(coords, dims)?;
    let (mut errors, mut out) = (Vec::new(), Vec::with_capacity(raw.len()));
    for (i, r) in raw.into_iter().enumerate() {
        let t = NonNeg::try_new(r.t).or_else(|| { errors.push(format!("camera[{i}].t")); None });
        let focus = parse_point(r.x, r.y, scale, &format!("camera[{i}]"), &mut errors);
        let zoom = Zoom::try_new(r.zoom).or_else(|| { errors.push(format!("camera[{i}].zoom")); None });
        let hold = match r.hold {
            Some(h) => NonNeg::try_new(h).or_else(|| { errors.push(format!("camera[{i}].hold")); None }),
            None => Some(default_hold),
        };
        if let (Some(t), Some(focus), Some(zoom), Some(hold)) = (t, focus, zoom, hold) {
            out.push(CameraKeyframe { t, focus, zoom, hold });
        }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    out.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()));
    Ok(out)
}

pub fn parse_frame_manifest(text: &str, base_dir: Option<&Path>) -> Result<Vec<TimedFrame>, StylusError> {
    let raw: Vec<RawTimedFrame> = parse_json_or_jsonl(text, "manifest ")?;
    if raw.is_empty() { return Err(StylusError::Validation(vec!["manifest empty".into()])); }
    let (mut errors, mut out) = (Vec::new(), Vec::with_capacity(raw.len()));
    for (i, r) in raw.into_iter().enumerate() {
        let t = NonNeg::try_new(r.t).or_else(|| { errors.push(format!("frame[{i}].t")); None });
        if r.path.as_os_str().is_empty() { errors.push(format!("frame[{i}].path")); continue; }
        let path = if r.path.is_relative() {
            match base_dir { Some(dir) => dir.join(r.path), None => r.path }
        } else { r.path };
        if let Some(t) = t { out.push(TimedFrame { t, path }); }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    out.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()));
    Ok(out)
}
