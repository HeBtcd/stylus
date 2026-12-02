use crate::model::{CameraConfig, PointerEvent};
use dynamics::{DynamicsPrecision, DynamicsState, kick, step, try_stop};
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

#[derive(Debug, Clone, Copy)]
struct CameraSample {
    t: f64,
    zoom: f64,
    focus_x: f64,
    focus_y: f64,
}

#[derive(Debug, Clone)]
pub struct CameraTrack {
    samples: Vec<CameraSample>,
    duration: f64,
    snap_edges: f64,
}

struct SpatialCluster {
    first_t: f64,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

impl SpatialCluster {
    fn new(ev: &PointerEvent) -> Self {
        Self {
            first_t: ev.t,
            min_x: ev.x,
            max_x: ev.x,
            min_y: ev.y,
            max_y: ev.y,
        }
    }

    fn can_include(&self, ev: &PointerEvent, max_span_x: f64, max_span_y: f64) -> bool {
        let nx_min = self.min_x.min(ev.x);
        let nx_max = self.max_x.max(ev.x);
        let ny_min = self.min_y.min(ev.y);
        let ny_max = self.max_y.max(ev.y);
        (nx_max - nx_min) <= max_span_x && (ny_max - ny_min) <= max_span_y
    }

    fn push(&mut self, ev: &PointerEvent) {
        self.min_x = self.min_x.min(ev.x);
        self.max_x = self.max_x.max(ev.x);
        self.min_y = self.min_y.min(ev.y);
        self.max_y = self.max_y.max(ev.y);
    }

    fn center(&self) -> (f64, f64) {
        (
            (self.min_x + self.max_x) * 0.5,
            (self.min_y + self.max_y) * 0.5,
        )
    }
}

struct FocusSpan {
    start: f64,
    end: f64,
    focus_x: f64,
    focus_y: f64,
}

struct ZoomClip {
    start: f64,
    end: f64,
    scale: f64,
    focus_spans: Vec<FocusSpan>,
}

pub fn place_viewport(
    zoom: f64,
    focus_x: f64,
    focus_y: f64,
    snap_edges: f64,
) -> (f64, f64, f64, f64) {
    let z = zoom.max(1.0);
    if z <= 1.000_001 {
        return (0.0, 0.0, 1.0, 1.0);
    }
    let crop_w = 1.0 / z;
    let crop_h = 1.0 / z;

    let rx = snap_edges.clamp(0.0, 0.45).min(crop_w * 0.45);
    let ry = snap_edges.clamp(0.0, 0.45).min(crop_h * 0.45);

    let sx = if 1.0 - 2.0 * rx > 1e-9 {
        ((focus_x - rx) / (1.0 - 2.0 * rx)).clamp(0.0, 1.0)
    } else {
        focus_x.clamp(0.0, 1.0)
    };
    let sy = if 1.0 - 2.0 * ry > 1e-9 {
        ((focus_y - ry) / (1.0 - 2.0 * ry)).clamp(0.0, 1.0)
    } else {
        focus_y.clamp(0.0, 1.0)
    };

    let crop_x = ((1.0 - crop_w) * sx).clamp(0.0, 1.0 - crop_w);
    let crop_y = ((1.0 - crop_h) * sy).clamp(0.0, 1.0 - crop_h);
    (crop_x, crop_y, crop_w, crop_h)
}

fn build_zoom_clips(clicks: &[&PointerEvent], duration: f64, cfg: &CameraConfig) -> Vec<ZoomClip> {
    if clicks.is_empty() {
        return Vec::new();
    }

    let mut temporal_groups: Vec<Vec<&PointerEvent>> = Vec::new();
    for &c in clicks {
        if let Some(last_group) = temporal_groups.last_mut()
            && c.t - last_group.last().unwrap().t <= cfg.cluster_gap
        {
            last_group.push(c);
        } else {
            temporal_groups.push(vec![c]);
        }
    }

    let max_span_x = 0.50 / cfg.zoom_scale;
    let max_span_y = 0.70 / cfg.zoom_scale;
    let enter_lead = 0.30;
    let switch_lead = 0.25;

    let mut clips: Vec<ZoomClip> = Vec::new();
    for group in temporal_groups {
        let first_t = group[0].t;
        let last_t = group.last().unwrap().t;
        let mut start = (first_t - enter_lead).max(0.0);
        let end = (last_t + cfg.zoom_hold).min(duration);
        if end <= start + 0.01 {
            continue;
        }
        if let Some(prev) = clips.last()
            && start < prev.end
        {
            start = prev.end;
        }
        if end <= start + 0.01 {
            continue;
        }

        let mut clusters: Vec<SpatialCluster> = Vec::new();
        for ev in group {
            if let Some(last_c) = clusters.last_mut()
                && last_c.can_include(ev, max_span_x, max_span_y)
            {
                last_c.push(ev);
            } else {
                clusters.push(SpatialCluster::new(ev));
            }
        }

        let mut focus_spans = Vec::with_capacity(clusters.len());
        let mut prev_start = start;
        for (idx, cluster) in clusters.iter().enumerate() {
            let (fx, fy) = cluster.center();
            let span_end = if idx + 1 < clusters.len() {
                (clusters[idx + 1].first_t - switch_lead).clamp(prev_start, end)
            } else {
                end
            };
            focus_spans.push(FocusSpan {
                start: prev_start,
                end: span_end,
                focus_x: fx,
                focus_y: fy,
            });
            prev_start = span_end;
        }

        clips.push(ZoomClip {
            start,
            end,
            scale: cfg.zoom_scale,
            focus_spans,
        });
    }

    clips
}

fn target_at(clips: &[ZoomClip], t: f64) -> (f64, f64, f64) {
    for clip in clips {
        if t >= clip.start && t <= clip.end {
            for span in &clip.focus_spans {
                if t >= span.start && t <= span.end {
                    return (clip.scale, span.focus_x, span.focus_y);
                }
            }
            if let Some(last) = clip.focus_spans.last() {
                return (clip.scale, last.focus_x, last.focus_y);
            }
        }
    }

    for clip in clips {
        if t < clip.start
            && clip.start - t <= 0.35
            && let Some(first) = clip.focus_spans.first()
        {
            return (1.0, first.focus_x, first.focus_y);
        }
    }

    for clip in clips.iter().rev() {
        if t > clip.end
            && let Some(last) = clip.focus_spans.last()
        {
            return (1.0, last.focus_x, last.focus_y);
        }
    }

    if let Some(first_clip) = clips.first()
        && let Some(first_span) = first_clip.focus_spans.first()
    {
        return (1.0, first_span.focus_x, first_span.focus_y);
    }

    (1.0, 0.5, 0.5)
}

impl CameraTrack {
    pub fn build(events: &[PointerEvent], duration: f64, cfg: &CameraConfig) -> Self {
        let dur = duration.max(0.0);
        let clicks: Vec<&PointerEvent> = events
            .iter()
            .filter(|e| e.kind.is_click() && e.t <= dur)
            .collect();

        if !cfg.auto_zoom || cfg.zoom_scale <= 1.0001 || clicks.is_empty() || dur == 0.0 {
            return Self {
                samples: vec![
                    CameraSample {
                        t: 0.0,
                        zoom: 1.0,
                        focus_x: 0.5,
                        focus_y: 0.5,
                    },
                    CameraSample {
                        t: dur,
                        zoom: 1.0,
                        focus_x: 0.5,
                        focus_y: 0.5,
                    },
                ],
                duration: dur,
                snap_edges: cfg.snap_edges,
            };
        }

        let clips = build_zoom_clips(&clicks, dur, cfg);
        let dt = 1.0 / 240.0;
        let steps = (dur / dt).ceil() as usize;
        let mut grid_t: Vec<f64> = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = (i as f64 * dt).min(dur);
            if grid_t.last().is_none_or(|&prev| (t - prev).abs() > 1e-9) {
                grid_t.push(t);
            }
        }

        let precision = DynamicsPrecision {
            maximum_error: 1e-5,
        };
        let (z0, x0, y0) = target_at(&clips, grid_t[0]);
        let mut sz = DynamicsState {
            value: z0,
            velocity: 0.0,
        };
        let mut sx = DynamicsState {
            value: x0,
            velocity: 0.0,
        };
        let mut sy = DynamicsState {
            value: y0,
            velocity: 0.0,
        };
        let mut prev_t = (z0, x0, y0);

        let mut samples = Vec::with_capacity(grid_t.len());
        samples.push(CameraSample {
            t: grid_t[0],
            zoom: sz.value.max(1.0),
            focus_x: sx.value.clamp(0.0, 1.0),
            focus_y: sy.value.clamp(0.0, 1.0),
        });

        for i in 1..grid_t.len() {
            let step_dt = (grid_t[i] - grid_t[i - 1]).max(1e-6);
            let tgt = target_at(&clips, grid_t[i]);
            let dz = tgt.0 - prev_t.0;
            let dx = tgt.1 - prev_t.1;
            let dy = tgt.2 - prev_t.2;
            if dz != 0.0 {
                sz = kick(sz, dz, cfg.camera_dynamics);
            }
            if dx != 0.0 {
                sx = kick(sx, dx, cfg.camera_dynamics);
            }
            if dy != 0.0 {
                sy = kick(sy, dy, cfg.camera_dynamics);
            }

            sz = step(
                DynamicsState {
                    value: tgt.0,
                    velocity: 0.0,
                },
                sz,
                cfg.camera_dynamics,
                step_dt,
            );
            sx = step(
                DynamicsState {
                    value: tgt.1,
                    velocity: 0.0,
                },
                sx,
                cfg.camera_dynamics,
                step_dt,
            );
            sy = step(
                DynamicsState {
                    value: tgt.2,
                    velocity: 0.0,
                },
                sy,
                cfg.camera_dynamics,
                step_dt,
            );

            let (_, sz_s) = try_stop(sz, tgt.0, cfg.camera_dynamics, precision);
            let (_, sx_s) = try_stop(sx, tgt.1, cfg.camera_dynamics, precision);
            let (_, sy_s) = try_stop(sy, tgt.2, cfg.camera_dynamics, precision);
            sz = sz_s;
            sx = sx_s;
            sy = sy_s;
            prev_t = tgt;

            samples.push(CameraSample {
                t: grid_t[i],
                zoom: sz.value.max(1.0),
                focus_x: sx.value.clamp(0.0, 1.0),
                focus_y: sy.value.clamp(0.0, 1.0),
            });
        }

        Self {
            samples,
            duration: dur,
            snap_edges: cfg.snap_edges,
        }
    }

    pub fn evaluate(&self, t: f64) -> CameraFrame {
        if self.samples.is_empty() {
            return CameraFrame {
                t: t.max(0.0),
                zoom: 1.0,
                focus_x: 0.5,
                focus_y: 0.5,
                crop_x: 0.0,
                crop_y: 0.0,
                crop_w: 1.0,
                crop_h: 1.0,
            };
        }

        let tc = t.clamp(0.0, self.duration);
        let n = self.samples.len();
        let upper = self.samples.partition_point(|s| s.t <= tc);
        let (zoom, focus_x, focus_y) = if upper == 0 {
            let s = self.samples[0];
            (s.zoom, s.focus_x, s.focus_y)
        } else if upper >= n {
            let s = self.samples[n - 1];
            (s.zoom, s.focus_x, s.focus_y)
        } else {
            let a = self.samples[upper - 1];
            let b = self.samples[upper];
            let dt = (b.t - a.t).max(1e-9);
            let u = ((tc - a.t) / dt).clamp(0.0, 1.0);
            (
                a.zoom + (b.zoom - a.zoom) * u,
                a.focus_x + (b.focus_x - a.focus_x) * u,
                a.focus_y + (b.focus_y - a.focus_y) * u,
            )
        };

        let zoom = if zoom <= 1.0001 { 1.0 } else { zoom };
        let (crop_x, crop_y, crop_w, crop_h) =
            place_viewport(zoom, focus_x, focus_y, self.snap_edges);

        CameraFrame {
            t: tc,
            zoom,
            focus_x,
            focus_y,
            crop_x,
            crop_y,
            crop_w,
            crop_h,
        }
    }
}
