use clap::ValueEnum;
use dynamics::DynamicsDef;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum CoordSpace {
    #[default]
    Normalized,
    Pixels,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerKind {
    Move,
    Down,
    Up,
    Click,
    RightClick,
    DoubleClick,
    DragStart,
    DragMove,
    DragEnd,
    Scroll,
}

impl PointerKind {
    pub fn is_click(&self) -> bool {
        matches!(
            self,
            PointerKind::Click
                | PointerKind::RightClick
                | PointerKind::DoubleClick
                | PointerKind::Down
        )
    }

    pub fn is_press_event(&self) -> bool {
        matches!(
            self,
            PointerKind::Click
                | PointerKind::RightClick
                | PointerKind::DoubleClick
                | PointerKind::Down
                | PointerKind::DragStart
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorShape {
    #[default]
    Arrow,
    Hand,
    Text,
    Crosshair,
    Hidden,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TargetBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PointerEvent {
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub kind: PointerKind,
    #[serde(default)]
    pub cursor: Option<CursorShape>,
    #[serde(default)]
    pub target_box: Option<TargetBox>,
    #[serde(default)]
    pub dx: Option<f64>,
    #[serde(default)]
    pub dy: Option<f64>,
}

fn d_true() -> bool {
    true
}
fn d_fitts_a() -> f64 {
    0.14
}
fn d_fitts_b() -> f64 {
    0.11
}
fn d_min_move_dur() -> f64 {
    0.16
}
fn d_max_move_dur() -> f64 {
    0.72
}
fn d_arc_ratio() -> f64 {
    0.08
}
fn d_move_dynamics() -> DynamicsDef {
    DynamicsDef {
        frequency: 4.5,
        damping: 0.92,
        response: 1.15,
    }
}
fn d_near_click_dynamics() -> DynamicsDef {
    DynamicsDef {
        frequency: 7.5,
        damping: 1.0,
        response: 1.0,
    }
}
fn d_drag_dynamics() -> DynamicsDef {
    DynamicsDef {
        frequency: 8.5,
        damping: 1.0,
        response: 1.0,
    }
}
fn d_click_anchor_window() -> f64 {
    0.18
}
fn d_press_lead() -> f64 {
    0.06
}
fn d_press_scale() -> f64 {
    0.82
}
fn d_press_dynamics() -> DynamicsDef {
    DynamicsDef {
        frequency: 6.0,
        damping: 0.65,
        response: -0.25,
    }
}
fn d_tilt_max_deg() -> f64 {
    12.0
}
fn d_tilt_dynamics() -> DynamicsDef {
    DynamicsDef {
        frequency: 5.0,
        damping: 0.85,
        response: 0.5,
    }
}
fn d_motion_blur_samples() -> usize {
    5
}
fn d_motion_blur_shutter() -> f64 {
    0.45
}
fn d_idle_reveal_lead() -> f64 {
    0.25
}
fn d_cursor_scale() -> f64 {
    1.0
}
fn d_ripple_duration() -> f64 {
    0.42
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MotionConfig {
    #[serde(default = "d_true")]
    pub synthesize_discrete: bool,
    #[serde(default = "d_fitts_a")]
    pub fitts_a: f64,
    #[serde(default = "d_fitts_b")]
    pub fitts_b: f64,
    #[serde(default = "d_min_move_dur")]
    pub min_move_dur: f64,
    #[serde(default = "d_max_move_dur")]
    pub max_move_dur: f64,
    #[serde(default = "d_arc_ratio")]
    pub arc_ratio: f64,
    #[serde(default = "d_move_dynamics")]
    pub move_dynamics: DynamicsDef,
    #[serde(default = "d_near_click_dynamics")]
    pub near_click_dynamics: DynamicsDef,
    #[serde(default = "d_drag_dynamics")]
    pub drag_dynamics: DynamicsDef,
    #[serde(default = "d_true")]
    pub zero_phase: bool,
    #[serde(default = "d_click_anchor_window")]
    pub click_anchor_window: f64,
    #[serde(default = "d_press_lead")]
    pub press_lead: f64,
    #[serde(default = "d_press_scale")]
    pub press_scale: f64,
    #[serde(default = "d_press_dynamics")]
    pub press_dynamics: DynamicsDef,
    #[serde(default = "d_tilt_max_deg")]
    pub tilt_max_deg: f64,
    #[serde(default = "d_tilt_dynamics")]
    pub tilt_dynamics: DynamicsDef,
    #[serde(default = "d_motion_blur_samples")]
    pub motion_blur_samples: usize,
    #[serde(default = "d_motion_blur_shutter")]
    pub motion_blur_shutter: f64,
    #[serde(default)]
    pub idle_hide_after: Option<f64>,
    #[serde(default = "d_idle_reveal_lead")]
    pub idle_reveal_lead: f64,
    #[serde(default)]
    pub loop_return: Option<f64>,
    #[serde(default = "d_cursor_scale")]
    pub cursor_scale: f64,
    #[serde(default = "d_ripple_duration")]
    pub ripple_duration: f64,
    #[serde(default = "d_true")]
    pub ripple_enabled: bool,
}

impl Default for MotionConfig {
    fn default() -> Self {
        Self {
            synthesize_discrete: d_true(),
            fitts_a: d_fitts_a(),
            fitts_b: d_fitts_b(),
            min_move_dur: d_min_move_dur(),
            max_move_dur: d_max_move_dur(),
            arc_ratio: d_arc_ratio(),
            move_dynamics: d_move_dynamics(),
            near_click_dynamics: d_near_click_dynamics(),
            drag_dynamics: d_drag_dynamics(),
            zero_phase: d_true(),
            click_anchor_window: d_click_anchor_window(),
            press_lead: d_press_lead(),
            press_scale: d_press_scale(),
            press_dynamics: d_press_dynamics(),
            tilt_max_deg: d_tilt_max_deg(),
            tilt_dynamics: d_tilt_dynamics(),
            motion_blur_samples: d_motion_blur_samples(),
            motion_blur_shutter: d_motion_blur_shutter(),
            idle_hide_after: None,
            idle_reveal_lead: d_idle_reveal_lead(),
            loop_return: None,
            cursor_scale: d_cursor_scale(),
            ripple_duration: d_ripple_duration(),
            ripple_enabled: d_true(),
        }
    }
}

fn d_zoom_scale() -> f64 {
    1.85
}
fn d_zoom_hold() -> f64 {
    1.2
}
fn d_cluster_gap() -> f64 {
    2.6
}
fn d_camera_dynamics() -> DynamicsDef {
    DynamicsDef {
        frequency: 1.6,
        damping: 0.96,
        response: 0.15,
    }
}
fn d_snap_edges() -> f64 {
    0.25
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CameraConfig {
    #[serde(default = "d_true")]
    pub auto_zoom: bool,
    #[serde(default = "d_zoom_scale")]
    pub zoom_scale: f64,
    #[serde(default = "d_zoom_hold")]
    pub zoom_hold: f64,
    #[serde(default = "d_cluster_gap")]
    pub cluster_gap: f64,
    #[serde(default = "d_camera_dynamics")]
    pub camera_dynamics: DynamicsDef,
    #[serde(default = "d_snap_edges")]
    pub snap_edges: f64,
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self {
            auto_zoom: d_true(),
            zoom_scale: d_zoom_scale(),
            zoom_hold: d_zoom_hold(),
            cluster_gap: d_cluster_gap(),
            camera_dynamics: d_camera_dynamics(),
            snap_edges: d_snap_edges(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct StylusConfig {
    #[serde(default)]
    pub motion: MotionConfig,
    #[serde(default)]
    pub camera: CameraConfig,
}

pub fn parse_events(text: &str) -> Result<Vec<PointerEvent>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        return serde_json::from_str::<Vec<PointerEvent>>(trimmed)
            .map_err(|e| format!("parse JSON array: {e}"));
    }
    let mut events = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let l = line.trim();
        if l.is_empty() {
            continue;
        }
        let ev = serde_json::from_str::<PointerEvent>(l)
            .map_err(|e| format!("line {}: {e}", idx + 1))?;
        events.push(ev);
    }
    Ok(events)
}

pub fn normalize_and_validate_events(
    events: &[PointerEvent],
    coords: CoordSpace,
    dims: Option<(u32, u32)>,
) -> Result<Vec<PointerEvent>, Vec<String>> {
    let mut errors = Vec::new();
    let scale = match coords {
        CoordSpace::Normalized => None,
        CoordSpace::Pixels => match dims {
            Some((w, h)) if w > 0 && h > 0 => Some((w as f64, h as f64)),
            _ => {
                errors
                    .push("pixels coordinate space requires positive --width and --height".into());
                return Err(errors);
            }
        },
    };

    let mut out = Vec::with_capacity(events.len());
    for (idx, ev) in events.iter().enumerate() {
        if !ev.t.is_finite() || ev.t < 0.0 {
            errors.push(format!("event[{idx}]: `t` must be finite and >= 0"));
        }
        if !ev.x.is_finite() || !ev.y.is_finite() {
            errors.push(format!("event[{idx}]: `x` and `y` must be finite"));
        }
        if ev.dx.is_some_and(|v| !v.is_finite()) || ev.dy.is_some_and(|v| !v.is_finite()) {
            errors.push(format!("event[{idx}]: `dx` and `dy` must be finite"));
        }
        if let Some(tb) = ev.target_box
            && (!tb.x.is_finite()
                || !tb.y.is_finite()
                || !tb.w.is_finite()
                || !tb.h.is_finite()
                || tb.w <= 0.0
                || tb.h <= 0.0)
        {
            errors.push(format!(
                "event[{idx}]: `target_box` must have finite coordinates and positive `w`, `h`"
            ));
        }

        let mut norm = ev.clone();
        if let Some((w, h)) = scale {
            norm.x /= w;
            norm.y /= h;
            if let Some(tb) = &mut norm.target_box {
                tb.x /= w;
                tb.y /= h;
                tb.w /= w;
                tb.h /= h;
            }
        }

        if norm.x.is_finite()
            && norm.y.is_finite()
            && (!(0.0..=1.0).contains(&norm.x) || !(0.0..=1.0).contains(&norm.y))
        {
            errors.push(format!(
                "event[{idx}]: normalized coordinates ({}, {}) must lie within [0.0, 1.0]",
                norm.x, norm.y
            ));
        }

        out.push(norm);
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok(out)
}

fn check_non_neg(v: f64, name: &str, errors: &mut Vec<String>) {
    if !v.is_finite() || v < 0.0 {
        errors.push(format!("{name} must be finite and >= 0"));
    }
}

pub fn validate_config(cfg: &StylusConfig) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    let m = &cfg.motion;
    let c = &cfg.camera;

    for (name, def) in [
        ("motion.move_dynamics", m.move_dynamics),
        ("motion.near_click_dynamics", m.near_click_dynamics),
        ("motion.drag_dynamics", m.drag_dynamics),
        ("motion.press_dynamics", m.press_dynamics),
        ("motion.tilt_dynamics", m.tilt_dynamics),
        ("camera.camera_dynamics", c.camera_dynamics),
    ] {
        if !def.is_valid() {
            errors.push(format!(
                "{name} must have finite response and finite non-negative frequency and damping"
            ));
        }
    }

    check_non_neg(m.fitts_a, "motion.fitts_a", &mut errors);
    check_non_neg(m.fitts_b, "motion.fitts_b", &mut errors);
    check_non_neg(m.min_move_dur, "motion.min_move_dur", &mut errors);
    check_non_neg(m.max_move_dur, "motion.max_move_dur", &mut errors);
    if m.min_move_dur.is_finite() && m.max_move_dur.is_finite() && m.max_move_dur < m.min_move_dur {
        errors.push("motion.max_move_dur must be >= motion.min_move_dur".into());
    }
    check_non_neg(m.arc_ratio, "motion.arc_ratio", &mut errors);
    check_non_neg(
        m.click_anchor_window,
        "motion.click_anchor_window",
        &mut errors,
    );
    check_non_neg(m.press_lead, "motion.press_lead", &mut errors);
    if !m.press_scale.is_finite() || m.press_scale <= 0.1 || m.press_scale > 2.0 {
        errors.push("motion.press_scale must lie in (0.1, 2.0]".into());
    }
    check_non_neg(m.tilt_max_deg, "motion.tilt_max_deg", &mut errors);
    if m.motion_blur_samples < 1 {
        errors.push("motion.motion_blur_samples must be >= 1".into());
    }
    check_non_neg(
        m.motion_blur_shutter,
        "motion.motion_blur_shutter",
        &mut errors,
    );
    if let Some(v) = m.idle_hide_after {
        check_non_neg(v, "motion.idle_hide_after", &mut errors);
    }
    check_non_neg(m.idle_reveal_lead, "motion.idle_reveal_lead", &mut errors);
    if let Some(v) = m.loop_return {
        check_non_neg(v, "motion.loop_return", &mut errors);
    }
    if !m.cursor_scale.is_finite() || m.cursor_scale <= 0.0 {
        errors.push("motion.cursor_scale must be finite and > 0".into());
    }
    check_non_neg(m.ripple_duration, "motion.ripple_duration", &mut errors);

    if !c.zoom_scale.is_finite() || c.zoom_scale < 1.0 {
        errors.push("camera.zoom_scale must be finite and >= 1.0".into());
    }
    check_non_neg(c.zoom_hold, "camera.zoom_hold", &mut errors);
    check_non_neg(c.cluster_gap, "camera.cluster_gap", &mut errors);
    check_non_neg(c.snap_edges, "camera.snap_edges", &mut errors);

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
