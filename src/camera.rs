use crate::model::{CameraKeyframe, CameraParams, NonNeg, Unit, UnitPoint, Viewport, Zoom, smoother_step};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CameraFrame {
    pub t: f64,
    pub zoom: f64,
    pub focus_x: f64,
    pub focus_y: f64,
    pub crop_x: f64,
    pub crop_y: f64,
    pub crop_w: f64,
    pub crop_h: f64,
}

impl CameraFrame {
    pub fn viewport(&self) -> Viewport {
        Viewport {
            x: Unit::clamp_unit(self.crop_x),
            y: Unit::clamp_unit(self.crop_y),
            w: Unit::clamp_unit(self.crop_w),
            h: Unit::clamp_unit(self.crop_h),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct FocusWindow {
    start: f64,
    end: f64,
    focus: UnitPoint,
    zoom: Zoom,
}

#[derive(Debug, Clone)]
pub struct CameraTrack {
    windows: Vec<FocusWindow>,
    duration: NonNeg,
    params: CameraParams,
}

pub fn place_viewport(zoom: Zoom, focus: UnitPoint, snap_edges: f64) -> Viewport {
    let params = CameraParams::default();
    let z = zoom.get();
    if z <= 1.0 + params.zoom_identity_eps { return Viewport::FULL; }
    let crop = 1.0 / z;
    let r = snap_edges.clamp(0.0, params.snap_edges_cap_frac).min(crop * params.snap_edges_cap_frac);
    let snap = |f: Unit| -> Unit {
        let s = if 1.0 - 2.0 * r > 1e-9 { ((f.get() - r) / (1.0 - 2.0 * r)).clamp(0.0, 1.0) } else { f.get() };
        Unit::clamp_unit((1.0 - crop) * s)
    };
    let crop_u = Unit::clamp_unit(crop);
    Viewport { x: snap(focus.x), y: snap(focus.y), w: crop_u, h: crop_u }
}

impl CameraTrack {
    pub fn build(keyframes: &[CameraKeyframe], duration: NonNeg, params: CameraParams) -> Self {
        let dur = duration.get();
        if dur == 0.0 || keyframes.is_empty() {
            return Self { windows: Vec::new(), duration, params };
        }
        let mut sorted: Vec<CameraKeyframe> = keyframes.iter().filter(|k| k.t.get() <= dur).cloned().collect();
        sorted.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()));

        let mut collapsed: Vec<CameraKeyframe> = Vec::with_capacity(sorted.len());
        for kf in sorted {
            if let Some(last) = collapsed.last_mut() && (kf.t.get() - last.t.get()).abs() <= params.dedup_eps_sec {
                *last = kf;
            } else {
                collapsed.push(kf);
            }
        }

        let windows = collapsed.iter().enumerate().map(|(i, kf)| {
            let start = kf.t.get();
            let raw_end = start + kf.hold.get();
            let end = match collapsed.get(i + 1) {
                Some(next) => raw_end.min((next.t.get() - params.ramp_sec).max(start)),
                None => raw_end,
            };
            FocusWindow { start, end, focus: kf.focus, zoom: kf.zoom }
        }).collect();

        Self { windows, duration, params }
    }

    pub fn evaluate(&self, t: NonNeg) -> CameraFrame {
        let tc = t.get().min(self.duration.get());
        let ramp = self.params.ramp_sec;
        let (mut sum_w, mut sum_fx, mut sum_fy, mut sum_z) = (0.0, 0.0, 0.0, 0.0);

        for w in &self.windows {
            let dist = if tc < w.start { w.start - tc } else if tc > w.end { tc - w.end } else { 0.0 };
            if dist < ramp {
                let u = Unit::from_ratio(ramp - dist, ramp).unwrap_or(Unit::ZERO);
                let wt = smoother_step(u).get();
                sum_w += wt;
                sum_fx += wt * w.focus.x.get();
                sum_fy += wt * w.focus.y.get();
                sum_z += wt * w.zoom.get();
            }
        }

        let (zoom, focus) = if sum_w <= 1e-12 {
            (Zoom::ONE, UnitPoint::CENTER)
        } else {
            let z_avg = sum_z / sum_w;
            let z_raw = 1.0 + sum_w.min(1.0) * (z_avg - 1.0);
            let z = if z_raw <= 1.0 + self.params.zoom_identity_eps { Zoom::ONE } else { Zoom::try_new(z_raw).unwrap_or(Zoom::ONE) };
            (z, UnitPoint { x: Unit::clamp_unit(sum_fx / sum_w), y: Unit::clamp_unit(sum_fy / sum_w) })
        };

        let vp = place_viewport(zoom, focus, self.params.snap_edges_frac);
        CameraFrame {
            t: tc,
            zoom: zoom.get(),
            focus_x: focus.x.get(),
            focus_y: focus.y.get(),
            crop_x: vp.x.get(),
            crop_y: vp.y.get(),
            crop_w: vp.w.get(),
            crop_h: vp.h.get(),
        }
    }
}
