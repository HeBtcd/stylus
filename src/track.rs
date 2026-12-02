use crate::model::{CursorShape, MotionConfig, PointerEvent, PointerKind};
use crate::synthesize::synthesize_discrete_moves;
use dynamics::{DynamicsDef, DynamicsPrecision, DynamicsState, kick, step, try_stop};
use serde::{Deserialize, Serialize};
use std::f64::consts::SQRT_2;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PointerFrame {
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub rotation: f64,
    pub press_scale: f64,
    pub alpha: f64,
    pub cursor: CursorShape,
    pub click_progress: Option<f64>,
    pub double_click: bool,
    #[serde(default)]
    pub dragging: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drag_origin: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy)]
struct DragSpan {
    start_t: f64,
    end_t: f64,
    origin_x: f64,
    origin_y: f64,
}

#[derive(Debug, Clone, Copy)]
struct TrackSample {
    t: f64,
    x: f64,
    y: f64,
    press_scale: f64,
    rotation: f64,
}

#[derive(Debug, Clone)]
pub struct PointerTrack {
    events: Vec<PointerEvent>,
    clicks: Vec<PointerEvent>,
    drag_spans: Vec<DragSpan>,
    samples: Vec<TrackSample>,
    duration: f64,
    cfg: MotionConfig,
}

fn is_continuous_move(lower: &PointerEvent, upper: &PointerEvent) -> bool {
    let gap = upper.t - lower.t;
    if gap <= 0.0 {
        return false;
    }
    if gap <= 0.12 {
        return true;
    }
    if gap > 0.50 {
        return false;
    }
    let dist = (upper.x - lower.x).hypot(upper.y - lower.y);
    dist <= 0.03
}

fn smoother_step(u: f64) -> f64 {
    let c = u.clamp(0.0, 1.0);
    c * c * c * (10.0 + c * (-15.0 + 6.0 * c))
}

fn sample_raw_target(
    dense: &[PointerEvent],
    t: f64,
    duration: f64,
    loop_return: Option<f64>,
) -> (f64, f64) {
    let first = &dense[0];
    let last = dense.last().unwrap();

    if let Some(loop_dur) = loop_return
        && loop_dur > 0.0
        && duration > loop_dur
    {
        let loop_start = duration - loop_dur;
        if t > loop_start {
            let u = ((t - loop_start) / loop_dur).clamp(0.0, 1.0);
            let s = smoother_step(u);
            let base = if last.t <= loop_start {
                (last.x, last.y)
            } else {
                sample_raw_target(dense, loop_start, duration, None)
            };
            return (
                base.0 + (first.x - base.0) * s,
                base.1 + (first.y - base.1) * s,
            );
        }
    }

    let upper_idx = dense.partition_point(|e| e.t <= t);
    if upper_idx == 0 {
        return (first.x, first.y);
    }
    if upper_idx >= dense.len() {
        return (last.x, last.y);
    }
    let lower = &dense[upper_idx - 1];
    let upper = &dense[upper_idx];
    if is_continuous_move(lower, upper) {
        let u = ((t - lower.t) / (upper.t - lower.t)).clamp(0.0, 1.0);
        (
            lower.x + (upper.x - lower.x) * u,
            lower.y + (upper.y - lower.y) * u,
        )
    } else {
        (lower.x, lower.y)
    }
}

fn dynamics_for_time(
    dense: &[PointerEvent],
    clicks: &[PointerEvent],
    t: f64,
    cfg: &MotionConfig,
) -> DynamicsDef {
    let next_click = clicks.partition_point(|c| c.t < t);
    if next_click < clicks.len() && clicks[next_click].t - t <= 0.14 {
        return cfg.near_click_dynamics;
    }
    let idx = dense.partition_point(|e| e.t <= t);
    if idx > 0
        && matches!(
            dense[idx - 1].kind,
            PointerKind::DragStart | PointerKind::DragMove
        )
    {
        return cfg.drag_dynamics;
    }
    cfg.move_dynamics
}

fn filter_xy(
    times: &[f64],
    raw: &[(f64, f64)],
    dense: &[PointerEvent],
    clicks: &[PointerEvent],
    cfg: &MotionConfig,
) -> Vec<(f64, f64)> {
    let n = times.len();
    if n == 0 {
        return Vec::new();
    }
    let precision = DynamicsPrecision {
        maximum_error: 1e-5,
    };

    let mut fwd = Vec::with_capacity(n);
    let mut sx = DynamicsState {
        value: raw[0].0,
        velocity: 0.0,
    };
    let mut sy = DynamicsState {
        value: raw[0].1,
        velocity: 0.0,
    };
    fwd.push((sx.value, sy.value));

    for i in 1..n {
        let dt = (times[i] - times[i - 1]).max(1e-6);
        let vx_in = (raw[i].0 - raw[i - 1].0) / dt;
        let vy_in = (raw[i].1 - raw[i - 1].1) / dt;
        let base_def = dynamics_for_time(dense, clicks, times[i], cfg);
        let def = if cfg.zero_phase {
            DynamicsDef {
                frequency: base_def.frequency * 2.0,
                damping: base_def.damping,
                response: base_def.response,
            }
        } else {
            base_def
        };

        sx = step(
            DynamicsState {
                value: raw[i - 1].0,
                velocity: vx_in,
            },
            sx,
            def,
            dt,
        );
        sy = step(
            DynamicsState {
                value: raw[i - 1].1,
                velocity: vy_in,
            },
            sy,
            def,
            dt,
        );

        let (_, sx_stopped) = try_stop(sx, raw[i].0, def, precision);
        let (_, sy_stopped) = try_stop(sy, raw[i].1, def, precision);
        sx = sx_stopped;
        sy = sy_stopped;
        fwd.push((sx.value.clamp(0.0, 1.0), sy.value.clamp(0.0, 1.0)));
    }

    if !cfg.zero_phase || n <= 2 {
        return fwd;
    }

    let mut out = fwd.clone();
    let mut bx = DynamicsState {
        value: fwd[n - 1].0,
        velocity: 0.0,
    };
    let mut by = DynamicsState {
        value: fwd[n - 1].1,
        velocity: 0.0,
    };

    for i in (0..n - 1).rev() {
        let dt = (times[i + 1] - times[i]).max(1e-6);
        let vx_in = (fwd[i].0 - fwd[i + 1].0) / dt;
        let vy_in = (fwd[i].1 - fwd[i + 1].1) / dt;
        let base_def = dynamics_for_time(dense, clicks, times[i], cfg);
        let def = DynamicsDef {
            frequency: base_def.frequency * 2.0,
            damping: base_def.damping,
            response: 0.0,
        };

        bx = step(
            DynamicsState {
                value: fwd[i + 1].0,
                velocity: vx_in,
            },
            bx,
            def,
            dt,
        );
        by = step(
            DynamicsState {
                value: fwd[i + 1].1,
                velocity: vy_in,
            },
            by,
            def,
            dt,
        );

        let (_, bx_stopped) = try_stop(bx, fwd[i].0, def, precision);
        let (_, by_stopped) = try_stop(by, fwd[i].1, def, precision);
        bx = bx_stopped;
        by = by_stopped;
        out[i] = (bx.value.clamp(0.0, 1.0), by.value.clamp(0.0, 1.0));
    }

    out
}

fn insert_click_grid_points(
    times: &[f64],
    xy: &[(f64, f64)],
    clicks: &[PointerEvent],
) -> (Vec<f64>, Vec<(f64, f64)>) {
    if times.is_empty() || clicks.is_empty() {
        return (times.to_vec(), xy.to_vec());
    }
    let max_t = *times.last().unwrap();
    let min_t = times[0];
    let mut out_t: Vec<f64> = Vec::with_capacity(times.len() + clicks.len());
    let mut out_xy: Vec<(f64, f64)> = Vec::with_capacity(xy.len() + clicks.len());
    let mut ci = 0;

    for i in 0..times.len() {
        while ci < clicks.len() && clicks[ci].t < times[i] - 1e-7 {
            if clicks[ci].t >= min_t && clicks[ci].t <= max_t && i > 0 {
                let prev_t = *out_t.last().unwrap();
                let prev_xy = *out_xy.last().unwrap();
                if (clicks[ci].t - prev_t).abs() > 1e-7 {
                    let u = ((clicks[ci].t - prev_t) / (times[i] - prev_t)).clamp(0.0, 1.0);
                    out_t.push(clicks[ci].t);
                    out_xy.push((
                        prev_xy.0 + (xy[i].0 - prev_xy.0) * u,
                        prev_xy.1 + (xy[i].1 - prev_xy.1) * u,
                    ));
                }
            }
            ci += 1;
        }
        while ci < clicks.len() && (clicks[ci].t - times[i]).abs() <= 1e-7 {
            ci += 1;
        }
        out_t.push(times[i]);
        out_xy.push(xy[i]);
    }

    (out_t, out_xy)
}

fn anchor_clicks(times: &[f64], xy: &mut [(f64, f64)], clicks: &[PointerEvent], window: f64) {
    if times.is_empty() || clicks.is_empty() || window <= 0.0 {
        return;
    }
    let first_t = times[0];
    let last_t = *times.last().unwrap();

    for (ci, click) in clicks.iter().enumerate() {
        if click.t < first_t - 1e-7 || click.t > last_t + 1e-7 {
            continue;
        }
        let anchor_idx = times.partition_point(|&t| t < click.t - 1e-7);
        if anchor_idx >= times.len() || (times[anchor_idx] - click.t).abs() > 1e-6 {
            continue;
        }

        let prev_mid = if ci > 0 {
            (clicks[ci - 1].t + click.t) * 0.5
        } else {
            f64::NEG_INFINITY
        };
        let next_mid = if ci + 1 < clicks.len() {
            (click.t + clicks[ci + 1].t) * 0.5
        } else {
            f64::INFINITY
        };

        let support_start = first_t.max((click.t - window).max(prev_mid));
        let support_end = last_t.min((click.t + window).min(next_mid));

        let corr_x = click.x - xy[anchor_idx].0;
        let corr_y = click.y - xy[anchor_idx].1;

        let start_idx = times.partition_point(|&t| t < support_start);
        let end_idx = times.partition_point(|&t| t <= support_end);

        for idx in start_idx..end_idx {
            let t = times[idx];
            let weight = if t <= click.t {
                let d = click.t - support_start;
                if d > 0.0 {
                    smoother_step((t - support_start) / d)
                } else {
                    1.0
                }
            } else {
                let d = support_end - click.t;
                if d > 0.0 {
                    1.0 - smoother_step((t - click.t) / d)
                } else {
                    1.0
                }
            };
            xy[idx] = (
                (xy[idx].0 + corr_x * weight).clamp(0.0, 1.0),
                (xy[idx].1 + corr_y * weight).clamp(0.0, 1.0),
            );
        }
        xy[anchor_idx] = (click.x, click.y);
    }
}

fn compute_drag_spans(events: &[PointerEvent], duration: f64) -> Vec<DragSpan> {
    let mut spans = Vec::new();
    let mut open: Option<(f64, f64, f64)> = None;
    for e in events {
        match e.kind {
            PointerKind::DragStart => {
                if open.is_none() {
                    open = Some((e.t, e.x, e.y));
                }
            }
            PointerKind::DragEnd | PointerKind::Up => {
                if let Some((start_t, origin_x, origin_y)) = open.take() {
                    spans.push(DragSpan {
                        start_t,
                        end_t: e.t.max(start_t),
                        origin_x,
                        origin_y,
                    });
                }
            }
            _ => {}
        }
    }
    if let Some((start_t, origin_x, origin_y)) = open {
        spans.push(DragSpan {
            start_t,
            end_t: duration.max(start_t),
            origin_x,
            origin_y,
        });
    }
    spans
}

fn compute_press_scales(
    times: &[f64],
    presses: &[PointerEvent],
    drag_spans: &[DragSpan],
    cfg: &MotionConfig,
) -> Vec<f64> {
    let n = times.len();
    if n == 0 {
        return Vec::new();
    }
    let precision = DynamicsPrecision {
        maximum_error: 1e-4,
    };
    let mut out = Vec::with_capacity(n);
    let mut state = DynamicsState {
        value: 1.0,
        velocity: 0.0,
    };

    let target_at = |t: f64| -> f64 {
        let active = presses
            .iter()
            .any(|p| t >= p.t - cfg.press_lead && t <= p.t + 0.08)
            || drag_spans
                .iter()
                .any(|s| t >= s.start_t - cfg.press_lead && t <= s.end_t);
        if active { cfg.press_scale } else { 1.0 }
    };

    let mut prev_target = target_at(times[0]);
    state.value = prev_target;
    out.push(state.value);

    for i in 1..n {
        let dt = (times[i] - times[i - 1]).max(1e-6);
        let target = target_at(times[i]);
        let delta = target - prev_target;
        if delta != 0.0 {
            state = kick(state, delta, cfg.press_dynamics);
        }
        state = step(
            DynamicsState {
                value: target,
                velocity: 0.0,
            },
            state,
            cfg.press_dynamics,
            dt,
        );
        let (_, snapped) = try_stop(state, target, cfg.press_dynamics, precision);
        state = snapped;
        prev_target = target;
        out.push(state.value.clamp(0.4, 1.5));
    }

    out
}

fn compute_rotations(times: &[f64], xy: &[(f64, f64)], cfg: &MotionConfig) -> Vec<f64> {
    let n = times.len();
    if n == 0 {
        return Vec::new();
    }
    let precision = DynamicsPrecision {
        maximum_error: 1e-4,
    };
    let mut out = Vec::with_capacity(n);
    let mut state = DynamicsState {
        value: 0.0,
        velocity: 0.0,
    };
    let mut prev_target = 0.0;
    out.push(0.0);

    for i in 1..n {
        let dt = (times[i] - times[i - 1]).max(1e-6);
        let vx = (xy[i].0 - xy[i - 1].0) / dt;
        let vy = (xy[i].1 - xy[i - 1].1) / dt;
        let speed = vx.hypot(vy);
        let target_deg = if speed > 0.02 {
            let torque = ((vx - vy) / (speed * SQRT_2)).clamp(-1.0, 1.0);
            let gain = (speed / 1.5).clamp(0.0, 1.0);
            -cfg.tilt_max_deg * gain * torque
        } else {
            0.0
        };
        let vel_in = (target_deg - prev_target) / dt;
        state = step(
            DynamicsState {
                value: prev_target,
                velocity: vel_in,
            },
            state,
            cfg.tilt_dynamics,
            dt,
        );
        let (_, snapped) = try_stop(state, target_deg, cfg.tilt_dynamics, precision);
        state = snapped;
        prev_target = target_deg;
        out.push(state.value.to_radians());
    }

    out
}

impl PointerTrack {
    pub fn build(events: &[PointerEvent], duration: f64, cfg: &MotionConfig) -> Self {
        let dense = synthesize_discrete_moves(events, cfg);
        let drag_spans = compute_drag_spans(events, duration.max(0.0));
        let clicks: Vec<PointerEvent> = events
            .iter()
            .filter(|e| e.kind.is_click())
            .cloned()
            .collect();
        let presses: Vec<PointerEvent> = events
            .iter()
            .filter(|e| e.kind.is_press_event())
            .cloned()
            .collect();

        if dense.is_empty() || duration < 0.0 {
            return Self {
                events: dense,
                clicks,
                drag_spans,
                samples: Vec::new(),
                duration: duration.max(0.0),
                cfg: cfg.clone(),
            };
        }

        let dt = 1.0 / 240.0;
        let mut grid_t: Vec<f64> = Vec::new();
        if duration == 0.0 {
            grid_t.push(0.0);
        } else {
            let steps = (duration / dt).ceil() as usize;
            grid_t.reserve(steps + 1);
            for i in 0..=steps {
                let t = (i as f64 * dt).min(duration);
                if grid_t.last().is_none_or(|&prev| (t - prev).abs() > 1e-9) {
                    grid_t.push(t);
                }
            }
        }

        let raw: Vec<(f64, f64)> = grid_t
            .iter()
            .map(|&t| sample_raw_target(&dense, t, duration, cfg.loop_return))
            .collect();
        let filtered = filter_xy(&grid_t, &raw, &dense, &clicks, cfg);
        let (times, mut xy) = insert_click_grid_points(&grid_t, &filtered, &clicks);
        anchor_clicks(&times, &mut xy, &clicks, cfg.click_anchor_window);

        let press_scales = compute_press_scales(&times, &presses, &drag_spans, cfg);
        let rotations = compute_rotations(&times, &xy, cfg);

        let samples = times
            .into_iter()
            .enumerate()
            .map(|(i, t)| TrackSample {
                t,
                x: xy[i].0,
                y: xy[i].1,
                press_scale: press_scales[i],
                rotation: rotations[i],
            })
            .collect();

        Self {
            events: dense,
            clicks,
            drag_spans,
            samples,
            duration,
            cfg: cfg.clone(),
        }
    }

    fn active_drag(&self, t: f64) -> Option<DragSpan> {
        self.drag_spans
            .iter()
            .copied()
            .find(|s| t >= s.start_t && t <= s.end_t)
    }

    fn active_cursor(&self, t: f64, drag: Option<DragSpan>) -> CursorShape {
        let idx = self.events.partition_point(|e| e.t <= t);
        if let Some(span) = drag {
            for e in self.events[..idx].iter().rev() {
                if e.t < span.start_t {
                    break;
                }
                if let Some(c) = e.cursor {
                    return c;
                }
            }
            return CursorShape::Hand;
        }
        for e in self.events[..idx].iter().rev() {
            if let Some(c) = e.cursor {
                return c;
            }
        }
        CursorShape::Arrow
    }

    fn compute_alpha(&self, t: f64, cursor: CursorShape) -> f64 {
        if cursor == CursorShape::Hidden {
            return 0.0;
        }
        let Some(idle_after) = self.cfg.idle_hide_after else {
            return 1.0;
        };

        let idx = self.events.partition_point(|e| e.t <= t);
        let time_since_prev = if idx > 0 {
            t - self.events[idx - 1].t
        } else {
            t
        };
        let time_until_next = if idx < self.events.len() {
            self.events[idx].t - t
        } else {
            f64::INFINITY
        };

        if time_until_next <= self.cfg.idle_reveal_lead {
            if self.cfg.idle_reveal_lead <= 0.0 || time_since_prev <= idle_after {
                return 1.0;
            }
            let p = ((self.cfg.idle_reveal_lead - time_until_next) / self.cfg.idle_reveal_lead)
                .clamp(0.0, 1.0);
            return smoother_step(p);
        }

        if time_since_prev <= idle_after {
            return 1.0;
        }

        let fade_dur = 0.15;
        let elapsed_idle = time_since_prev - idle_after;
        if elapsed_idle >= fade_dur {
            0.0
        } else {
            1.0 - smoother_step(elapsed_idle / fade_dur)
        }
    }

    pub fn evaluate(&self, t: f64) -> Option<PointerFrame> {
        if self.samples.is_empty() {
            return None;
        }
        let tc = t.clamp(0.0, self.duration);
        let n = self.samples.len();
        let upper = self.samples.partition_point(|s| s.t <= tc);

        let (x, y, press_scale, rotation, vx, vy) = if upper == 0 {
            let s = self.samples[0];
            let (vx, vy) = if n > 1 {
                let dt = (self.samples[1].t - s.t).max(1e-6);
                (
                    (self.samples[1].x - s.x) / dt,
                    (self.samples[1].y - s.y) / dt,
                )
            } else {
                (0.0, 0.0)
            };
            (s.x, s.y, s.press_scale, s.rotation, vx, vy)
        } else if upper >= n {
            let s = self.samples[n - 1];
            let (vx, vy) = if n > 1 {
                let prev = self.samples[n - 2];
                let dt = (s.t - prev.t).max(1e-6);
                ((s.x - prev.x) / dt, (s.y - prev.y) / dt)
            } else {
                (0.0, 0.0)
            };
            (s.x, s.y, s.press_scale, s.rotation, vx, vy)
        } else {
            let a = self.samples[upper - 1];
            let b = self.samples[upper];
            let dt = (b.t - a.t).max(1e-9);
            let u = ((tc - a.t) / dt).clamp(0.0, 1.0);
            (
                a.x + (b.x - a.x) * u,
                a.y + (b.y - a.y) * u,
                a.press_scale + (b.press_scale - a.press_scale) * u,
                a.rotation + (b.rotation - a.rotation) * u,
                (b.x - a.x) / dt,
                (b.y - a.y) / dt,
            )
        };

        let drag = self.active_drag(tc);
        let cursor = self.active_cursor(tc, drag);
        let alpha = self.compute_alpha(tc, cursor);

        let (click_progress, double_click) =
            if self.cfg.ripple_enabled && self.cfg.ripple_duration > 0.0 {
                let idx = self.clicks.partition_point(|c| c.t <= tc);
                if idx > 0 {
                    let c = &self.clicks[idx - 1];
                    let elapsed = tc - c.t;
                    if elapsed >= 0.0 && elapsed <= self.cfg.ripple_duration {
                        (
                            Some((elapsed / self.cfg.ripple_duration).clamp(0.0, 1.0)),
                            c.kind == PointerKind::DoubleClick,
                        )
                    } else {
                        (None, false)
                    }
                } else {
                    (None, false)
                }
            } else {
                (None, false)
            };

        let (dragging, drag_origin) = match drag {
            Some(span) => (true, Some((span.origin_x, span.origin_y))),
            None => (false, None),
        };

        Some(PointerFrame {
            t: tc,
            x,
            y,
            vx,
            vy,
            rotation,
            press_scale,
            alpha,
            cursor,
            click_progress,
            double_click,
            dragging,
            drag_origin,
        })
    }
}
