use clap::ValueEnum;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

pub const MAX_DIM: u32 = 8192;
const MAX_DURATION_SEC_AT_60FPS: usize = 600;
const BASE_QUOTA_FPS: usize = 60;
pub const MAX_FRAMES: usize = MAX_DURATION_SEC_AT_60FPS * BASE_QUOTA_FPS;
pub const MAX_FPS: f64 = 240.0;
pub const DEFAULT_ZOOM_SCALE: f64 = 1.85;
pub const DEFAULT_CURSOR_SCALE: f64 = 1.0;
pub const DEFAULT_STEP_DURATION_SEC: f64 = 0.5;
pub const DEFAULT_FPS: f64 = 60.0;
pub const DEFAULT_FPS_STR: &str = "60";
pub const DEFAULT_COLS: u32 = 4;
pub const DEFAULT_TILE_WIDTH: u32 = 480;
pub const MIN_TILE_WIDTH: u32 = 16;
const MAX_DECIMAL_PLACES: u32 = 6;
const FPS_RATIONAL_DEN_LIMIT: u32 = 100_000;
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

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
}

impl FrameRate {
    pub const DEFAULT: Self = Self { num: 60, den: 1 };

    pub fn try_new(num: u32, den: u32) -> Result<Self, StylusError> {
        if num == 0 || den == 0 {
            return Err(StylusError::Cli("frame rate numerator and denominator must be > 0".into()));
        }
        let g = gcd_u128(num as u128, den as u128);
        let rn = (num as u128 / g) as u32;
        let rd = (den as u128 / g) as u32;
        let rate = Self { num: rn, den: rd };
        if rate.as_f64() > MAX_FPS + EPS {
            return Err(StylusError::Quota(format!("fps {} > {MAX_FPS}", rate.as_f64())));
        }
        Ok(rate)
    }

    pub fn parse(raw: &str) -> Result<Self, StylusError> {
        let s = raw.trim();
        if s.is_empty() {
            return Err(StylusError::Cli("empty frame rate".into()));
        }
        if let Some((ns, ds)) = s.split_once('/') {
            let n = ns.trim().parse::<u32>().map_err(|_| StylusError::Cli(format!("invalid fps numerator `{ns}`")))?;
            let d = ds.trim().parse::<u32>().map_err(|_| StylusError::Cli(format!("invalid fps denominator `{ds}`")))?;
            return Self::try_new(n, d);
        }
        if let Some((int_s, frac_s)) = s.split_once('.') {
            if int_s.is_empty() || frac_s.is_empty() || !int_s.chars().all(|c| c.is_ascii_digit()) || !frac_s.chars().all(|c| c.is_ascii_digit()) {
                return Err(StylusError::Cli(format!("invalid frame rate `{raw}`")));
            }
            let trim_frac = frac_s.trim_end_matches('0');
            if trim_frac.is_empty() {
                let n = int_s.parse::<u32>().map_err(|_| StylusError::Cli(format!("invalid frame rate `{raw}`")))?;
                return Self::try_new(n, 1);
            }
            if trim_frac.len() as u32 <= MAX_DECIMAL_PLACES {
                let scale = 10u128.pow(trim_frac.len() as u32);
                let int_v = int_s.parse::<u128>().map_err(|_| StylusError::Cli(format!("invalid frame rate `{raw}`")))?;
                let frac_v = trim_frac.parse::<u128>().map_err(|_| StylusError::Cli(format!("invalid frame rate `{raw}`")))?;
                let raw_n = int_v.checked_mul(scale).and_then(|v| v.checked_add(frac_v))
                    .ok_or_else(|| StylusError::Cli(format!("frame rate overflow `{raw}`")))?;
                let g = gcd_u128(raw_n, scale);
                let (rn, rd) = (raw_n / g, scale / g);
                if rn <= u32::MAX as u128 && rd <= u32::MAX as u128 {
                    return Self::try_new(rn as u32, rd as u32);
                }
            }
            let v = s.parse::<f64>().map_err(|_| StylusError::Cli(format!("invalid frame rate `{raw}`")))?;
            return Self::from_f64(v);
        }
        let n = s.parse::<u32>().map_err(|_| StylusError::Cli(format!("invalid frame rate `{raw}`")))?;
        Self::try_new(n, 1)
    }

    pub fn from_f64(v: f64) -> Result<Self, StylusError> {
        if !v.is_finite() || v <= 0.0 {
            return Err(StylusError::Cli("--fps must be finite and > 0".into()));
        }
        if v > MAX_FPS + EPS {
            return Err(StylusError::Quota(format!("fps {v} > {MAX_FPS}")));
        }
        let rounded = v.round();
        if (v - rounded).abs() < 1e-6 && rounded >= 1.0 && rounded <= u32::MAX as f64 {
            return Self::try_new(rounded as u32, 1);
        }
        let den = FPS_RATIONAL_DEN_LIMIT as u128;
        let num = (v * den as f64).round() as u128;
        let g = gcd_u128(num, den);
        Self::try_new((num / g) as u32, (den / g) as u32)
    }

    pub fn as_f64(self) -> f64 { self.num as f64 / self.den as f64 }

    pub fn ffmpeg_arg(self) -> String {
        if self.den == 1 { format!("{}", self.num) } else { format!("{}/{}", self.num, self.den) }
    }

    pub fn frame_time(self, idx: usize) -> NonNeg {
        NonNeg::try_new((idx as f64 * self.den as f64) / self.num as f64).unwrap_or(NonNeg::ZERO)
    }
}

impl fmt::Display for FrameRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.ffmpeg_arg())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OutputSchedule {
    pub requested_duration: NonNeg,
    pub fps: FrameRate,
    pub frame_count: usize,
    pub last_sample_time: NonNeg,
    pub encoded_duration: NonNeg,
    pub src_dims: ValidDims,
    pub dst_dims: ValidDims,
}

impl OutputSchedule {
    pub fn build(requested_duration: NonNeg, fps: FrameRate, src_dims: ValidDims) -> Result<Self, StylusError> {
        if fps.as_f64() > MAX_FPS + EPS {
            return Err(StylusError::Quota(format!("fps {} > {MAX_FPS}", fps.as_f64())));
        }
        let raw_n = (requested_duration.get() * fps.num as f64 / fps.den as f64).round();
        if !raw_n.is_finite() || raw_n > MAX_FRAMES as f64 {
            return Err(StylusError::Quota(format!("frames {raw_n} > {MAX_FRAMES}")));
        }
        let frame_count = raw_n.max(1.0) as usize;
        let last_sample_time = fps.frame_time(frame_count - 1);
        let encoded_duration = fps.frame_time(frame_count);
        let dst_dims = src_dims.even_for_video();
        Ok(Self { requested_duration, fps, frame_count, last_sample_time, encoded_duration, src_dims, dst_dims })
    }

    pub fn sample_time(&self, frame_idx: usize) -> Result<NonNeg, StylusError> {
        if frame_idx >= self.frame_count {
            return Err(StylusError::Validation(vec![format!("frame index {frame_idx} out of range [0, {})", self.frame_count)]));
        }
        Ok(self.fps.frame_time(frame_idx))
    }

    pub fn first_sample_at_or_after(&self, t: f64) -> Option<usize> {
        if !t.is_finite() || t < -EPS { return None; }
        let target = t.max(0.0);
        let est = ((target * self.fps.num as f64 / self.fps.den as f64) - EPS).ceil().max(0.0);
        let mut idx = (est as usize).min(self.frame_count);
        while idx > 0 && self.fps.frame_time(idx - 1).get() + EPS >= target {
            idx -= 1;
        }
        while idx < self.frame_count && self.fps.frame_time(idx).get() + EPS < target {
            idx += 1;
        }
        (idx < self.frame_count).then_some(idx)
    }

    pub fn active_frame_range(&self, start_t: f64, end_t_excl: f64) -> Option<(usize, usize)> {
        if !start_t.is_finite() || !end_t_excl.is_finite() || end_t_excl <= start_t + EPS {
            return None;
        }
        let first = self.first_sample_at_or_after(start_t)?;
        if self.fps.frame_time(first).get() >= end_t_excl - EPS {
            return None;
        }
        let est_end = ((end_t_excl * self.fps.num as f64 / self.fps.den as f64) + EPS).floor().max(first as f64);
        let mut last = (est_end as usize).min(self.frame_count - 1);
        while last > first && self.fps.frame_time(last).get() >= end_t_excl - EPS {
            last -= 1;
        }
        while last + 1 < self.frame_count && self.fps.frame_time(last + 1).get() < end_t_excl - EPS {
            last += 1;
        }
        Some((first, last))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraSource { Explicit, AutoDerived, None }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedPolicy {
    pub synthesize: bool,
    pub auto_zoom: bool,
    pub camera_source: CameraSource,
    pub fps: FrameRate,
    pub fps_source: String,
}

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

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

    pub fn contains_point(self, x: f64, y: f64) -> bool {
        let (x0, y0) = (self.x.get(), self.y.get());
        let (x1, y1) = (x0 + self.w.get(), y0 + self.h.get());
        x >= x0 - EPS && x <= x1 + EPS && y >= y0 - EPS && y <= y1 + EPS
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerKind { Move, Click, DoubleClick, Refused }

impl PointerKind {
    pub fn is_impact(self) -> bool { !matches!(self, Self::Move) }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetBox { pub x: f64, pub y: f64, pub w: PosF64, pub h: PosF64 }

#[derive(Debug, Clone, PartialEq)]
pub struct CursorSpec {
    pub path: PathBuf,
    pub hotspot: UnitPoint,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PointerEvent {
    pub source_index: usize,
    pub source_line: Option<usize>,
    pub t: NonNeg,
    pub pos: UnitPoint,
    pub kind: PointerKind,
    pub target_box: Option<TargetBox>,
    pub drag_origin: Option<UnitPoint>,
    pub cursor: Option<String>,
    pub visible: Option<bool>,
}

impl PointerEvent {
    pub fn is_focus_event(&self) -> bool {
        self.kind.is_impact() || self.drag_origin.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraKeyframe {
    pub source_index: usize,
    pub source_line: Option<usize>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestIssueKind { StartsAfterZero, DuplicateTimestamp, OutOfOrder }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestIssue {
    pub kind: ManifestIssueKind,
    pub frame_index: usize,
    pub source_line: Option<usize>,
    pub t: f64,
    pub message: String,
}

pub fn derive_camera_keyframes(events: &[PointerEvent], zoom: Zoom, hold: NonNeg) -> Vec<CameraKeyframe> {
    events.iter()
        .filter(|e| e.is_focus_event())
        .map(|e| CameraKeyframe {
            source_index: e.source_index,
            source_line: e.source_line,
            t: e.t,
            focus: e.pos,
            zoom,
            hold,
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTargetBox { x: f64, y: f64, w: f64, h: f64 }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCursorSpec {
    path: PathBuf,
    #[serde(default)]
    hotspot: Option<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPointerEvent {
    t: f64,
    x: f64,
    y: f64,
    kind: PointerKind,
    #[serde(default)] target_box: Option<RawTargetBox>,
    #[serde(default)] drag_origin: Option<[f64; 2]>,
    #[serde(default)] cursor: Option<String>,
    #[serde(default)] visible: Option<bool>,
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

fn parse_json_or_jsonl<T: DeserializeOwned>(text: &str, label: &str) -> Result<Vec<(Option<usize>, T)>, StylusError> {
    let trimmed = text.trim();
    if trimmed.is_empty() { return Ok(Vec::new()); }
    if trimmed.starts_with('[') {
        let items = serde_json::from_str::<Vec<T>>(trimmed).map_err(|e| StylusError::Parse(format!("{label}{e}")))?;
        return Ok(items.into_iter().map(|v| (None, v)).collect());
    }
    text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty())
        .map(|(i, l)| {
            let line_no = i + 1;
            serde_json::from_str::<T>(l.trim())
                .map(|v| (Some(line_no), v))
                .map_err(|e| StylusError::Parse(format!("{label}line {line_no}: {e}")))
        })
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
    let raw: Vec<(Option<usize>, RawPointerEvent)> = parse_json_or_jsonl(text, "")?;
    let scale = resolve_scale(coords, dims)?;
    let (mut errors, mut out) = (Vec::new(), Vec::with_capacity(raw.len()));
    for (i, (source_line, r)) in raw.into_iter().enumerate() {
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
        let cursor = match r.cursor {
            Some(c) if c.trim().is_empty() => { errors.push(format!("event[{i}].cursor")); None }
            other => other,
        };
        if let (Some(t), Some(pos)) = (t, pos) {
            out.push(PointerEvent { source_index: i, source_line, t, pos, kind: r.kind, target_box, drag_origin, cursor, visible: r.visible });
        }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    out.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()).then_with(|| a.source_index.cmp(&b.source_index)));
    Ok(out)
}

pub fn parse_cursor_registry(text: &str, base_dir: Option<&Path>) -> Result<BTreeMap<String, CursorSpec>, StylusError> {
    let raw: BTreeMap<String, RawCursorSpec> = serde_json::from_str(text)
        .map_err(|e| StylusError::Parse(format!("cursors {e}")))?;
    let mut errors = Vec::new();
    let mut out = BTreeMap::new();
    for (id, r) in raw {
        if id.trim().is_empty() {
            errors.push("cursors: empty cursor id".into());
            continue;
        }
        if r.path.as_os_str().is_empty() {
            errors.push(format!("cursors[{id}].path"));
            continue;
        }
        let hotspot = match r.hotspot {
            Some([hx, hy]) => match UnitPoint::try_new(hx, hy) {
                Some(p) => p,
                None => {
                    errors.push(format!("cursors[{id}].hotspot: ({hx}, {hy}) outside [0, 1]"));
                    continue;
                }
            },
            None => UnitPoint { x: Unit::ZERO, y: Unit::ZERO },
        };
        let path = if r.path.is_relative() {
            match base_dir { Some(dir) => dir.join(r.path), None => r.path }
        } else {
            r.path
        };
        out.insert(id, CursorSpec { path, hotspot });
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    Ok(out)
}

pub fn validate_event_cursors(events: &[PointerEvent], cursors: &BTreeMap<String, CursorSpec>) -> Result<(), StylusError> {
    let mut errors = Vec::new();
    for ev in events {
        if let Some(id) = &ev.cursor && !cursors.contains_key(id) {
            errors.push(format!("event[{}].cursor: unknown cursor `{id}`", ev.source_index));
        }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    Ok(())
}

pub fn parse_camera_keyframes(text: &str, coords: CoordSpace, dims: Option<ValidDims>, default_hold: NonNeg) -> Result<Vec<CameraKeyframe>, StylusError> {
    let raw: Vec<(Option<usize>, RawCameraKeyframe)> = parse_json_or_jsonl(text, "camera ")?;
    let scale = resolve_scale(coords, dims)?;
    let (mut errors, mut out) = (Vec::new(), Vec::with_capacity(raw.len()));
    for (i, (source_line, r)) in raw.into_iter().enumerate() {
        let t = NonNeg::try_new(r.t).or_else(|| { errors.push(format!("camera[{i}].t")); None });
        let focus = parse_point(r.x, r.y, scale, &format!("camera[{i}]"), &mut errors);
        let zoom = Zoom::try_new(r.zoom).or_else(|| { errors.push(format!("camera[{i}].zoom")); None });
        let hold = match r.hold {
            Some(h) => NonNeg::try_new(h).or_else(|| { errors.push(format!("camera[{i}].hold")); None }),
            None => Some(default_hold),
        };
        if let (Some(t), Some(focus), Some(zoom), Some(hold)) = (t, focus, zoom, hold) {
            out.push(CameraKeyframe { source_index: i, source_line, t, focus, zoom, hold });
        }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    out.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()).then_with(|| a.source_index.cmp(&b.source_index)));
    Ok(out)
}

pub fn parse_frame_manifest(text: &str, base_dir: Option<&Path>) -> Result<(Vec<TimedFrame>, Vec<ManifestIssue>), StylusError> {
    let raw: Vec<(Option<usize>, RawTimedFrame)> = parse_json_or_jsonl(text, "manifest ")?;
    if raw.is_empty() { return Err(StylusError::Validation(vec!["manifest empty".into()])); }
    let (mut errors, mut out, mut issues) = (Vec::new(), Vec::with_capacity(raw.len()), Vec::new());
    let mut prev_t: Option<f64> = None;
    for (i, (source_line, r)) in raw.into_iter().enumerate() {
        let t = NonNeg::try_new(r.t).or_else(|| { errors.push(format!("frame[{i}].t")); None });
        if r.path.as_os_str().is_empty() { errors.push(format!("frame[{i}].path")); continue; }
        let path = if r.path.is_relative() {
            match base_dir { Some(dir) => dir.join(r.path), None => r.path }
        } else { r.path };
        if let Some(t) = t {
            if let Some(pt) = prev_t && t.get() + EPS < pt {
                issues.push(ManifestIssue {
                    kind: ManifestIssueKind::OutOfOrder,
                    frame_index: i,
                    source_line,
                    t: t.get(),
                    message: format!("frame[{i}] t={} precedes previous t={pt}", t.get()),
                });
            }
            prev_t = Some(t.get());
            out.push((source_line, i, TimedFrame { t, path }));
        }
    }
    if !errors.is_empty() { return Err(StylusError::Validation(errors)); }
    out.sort_by(|a, b| a.2.t.get().total_cmp(&b.2.t.get()).then_with(|| a.1.cmp(&b.1)));
    if let Some((line, idx, first)) = out.first() && first.t.get() > EPS {
        issues.push(ManifestIssue {
            kind: ManifestIssueKind::StartsAfterZero,
            frame_index: *idx,
            source_line: *line,
            t: first.t.get(),
            message: format!("first manifest frame starts at t={} > 0", first.t.get()),
        });
    }
    for w in out.windows(2) {
        if (w[1].2.t.get() - w[0].2.t.get()).abs() <= EPS {
            issues.push(ManifestIssue {
                kind: ManifestIssueKind::DuplicateTimestamp,
                frame_index: w[1].1,
                source_line: w[1].0,
                t: w[1].2.t.get(),
                message: format!("duplicate manifest timestamp t={} (later entry wins)", w[1].2.t.get()),
            });
        }
    }
    let frames = out.into_iter().map(|(_, _, f)| f).collect();
    Ok((frames, issues))
}
