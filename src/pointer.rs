use crate::model::{EPS, NonNeg, PointerEvent, PointerKind, PointerParams, Unit, UnitPoint, smoother_step};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActiveImpact {
    pub event_index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_line: Option<usize>,
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub kind: PointerKind,
    pub progress: f64,
}

fn default_visible() -> bool { true }
fn is_true(v: &bool) -> bool { *v }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PointerFrame {
    pub t: f64,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub dragging: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drag_origin: Option<(f64, f64)>,
    #[serde(default = "default_visible", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_impacts: Vec<ActiveImpact>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImpactVisualKey {
    x: u64,
    y: u64,
    kind: PointerKind,
    progress: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerVisualKey {
    x: u64,
    y: u64,
    dragging: bool,
    drag_origin: Option<(u64, u64)>,
    visible: bool,
    cursor: Option<String>,
    impacts: Vec<ImpactVisualKey>,
}

impl PointerFrame {
    pub fn visual_key(&self) -> PointerVisualKey {
        let impacts = self.active_impacts.iter().map(|imp| ImpactVisualKey {
            x: imp.x.to_bits(),
            y: imp.y.to_bits(),
            kind: imp.kind,
            progress: imp.progress.to_bits(),
        }).collect();
        PointerVisualKey {
            x: self.x.to_bits(),
            y: self.y.to_bits(),
            dragging: self.dragging,
            drag_origin: self.drag_origin.map(|(ox, oy)| (ox.to_bits(), oy.to_bits())),
            visible: self.visible,
            cursor: self.cursor.clone(),
            impacts,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Segment {
    t0: f64,
    t1: f64,
    p0: UnitPoint,
    p1: UnitPoint,
    smooth: bool,
    drag_origin: Option<UnitPoint>,
    cursor_idx: Option<usize>,
    visible: bool,
}

#[derive(Debug, Clone)]
pub struct PointerTrack {
    segments: Vec<Segment>,
    cursor_names: Vec<String>,
    impacts: Vec<PointerEvent>,
    duration: NonNeg,
    first_event_t: Option<f64>,
    hide_before_first: bool,
    ripple_sec: f64,
}

impl PointerTrack {
    pub fn build(events: &[PointerEvent], duration: NonNeg, synthesize: bool, params: PointerParams) -> Self {
        let hide_before_first = !synthesize;
        let dur = duration.get();
        let mut impacts: Vec<PointerEvent> = events.iter().filter(|e| e.kind.is_impact()).cloned().collect();
        impacts.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()).then_with(|| a.source_index.cmp(&b.source_index)));

        if events.is_empty() {
            return Self { segments: Vec::new(), cursor_names: Vec::new(), impacts, duration, first_event_t: None, hide_before_first, ripple_sec: params.ripple_sec };
        }

        let mut sorted: Vec<&PointerEvent> = events.iter().collect();
        sorted.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()).then_with(|| a.source_index.cmp(&b.source_index)));
        let first_t = sorted[0].t.get();

        let mut cursor_names: Vec<String> = Vec::new();
        let mut intern = |name: &str| -> usize {
            if let Some(idx) = cursor_names.iter().position(|n| n == name) {
                idx
            } else {
                let idx = cursor_names.len();
                cursor_names.push(name.to_string());
                idx
            }
        };
        let mut cur_cursor: Option<usize> = None;
        let mut cur_visible = true;
        let mut resolved_state: Vec<(Option<usize>, bool)> = Vec::with_capacity(sorted.len());
        for ev in &sorted {
            if let Some(name) = &ev.cursor {
                cur_cursor = Some(intern(name));
            }
            if let Some(vis) = ev.visible {
                cur_visible = vis;
            }
            resolved_state.push((cur_cursor, cur_visible));
        }

        let mut segments = Vec::with_capacity(sorted.len() * 3 + 2);
        let push = |segs: &mut Vec<Segment>, t0: f64, t1: f64, p0: UnitPoint, p1: UnitPoint, smooth: bool, drag_origin: Option<UnitPoint>, state: (Option<usize>, bool)| {
            segs.push(Segment { t0, t1, p0, p1, smooth, drag_origin, cursor_idx: state.0, visible: state.1 });
        };

        if !hide_before_first && first_t > 0.0 {
            push(&mut segments, 0.0, first_t, sorted[0].pos, sorted[0].pos, false, sorted[0].drag_origin, resolved_state[0]);
        }
        for (i, w) in sorted.windows(2).enumerate() {
            let (prev, next) = (w[0], w[1]);
            let state = resolved_state[i];
            let (t_prev, t_next) = (prev.t.get(), next.t.get());
            let gap = t_next - t_prev;
            if gap <= 0.0 { continue; }
            if !synthesize {
                push(&mut segments, t_prev, t_next, prev.pos, prev.pos, false, prev.drag_origin, state);
                continue;
            }
            let dist = prev.pos.dist(next.pos);
            let target_w = match next.target_box {
                Some(b) => b.w.get().min(b.h.get()).max(params.min_target_frac),
                None => params.default_target_frac,
            };
            let fitts = (params.fitts_a_sec + params.fitts_b_sec * (dist / target_w + 1.0).log2())
                .clamp(params.min_move_sec, params.max_move_sec);
            let dwell = if next.kind.is_impact() {
                params.impact_dwell_max_sec.min(gap * params.impact_dwell_gap_frac)
            } else { 0.0 };
            let move_dur = fitts.min((gap - dwell).max(0.0));
            let arrive_t = t_next - dwell;
            let start_t = (arrive_t - move_dur).max(t_prev);

            if start_t > t_prev + EPS {
                push(&mut segments, t_prev, start_t, prev.pos, prev.pos, false, prev.drag_origin, state);
            }
            if arrive_t > start_t + EPS {
                push(&mut segments, start_t, arrive_t, prev.pos, next.pos, true, prev.drag_origin, state);
            }
            if t_next > arrive_t + EPS {
                push(&mut segments, arrive_t, t_next, next.pos, next.pos, false, next.drag_origin, state);
            }
        }
        let last = sorted.last().unwrap();
        let last_state = *resolved_state.last().unwrap();
        if dur >= last.t.get() {
            push(&mut segments, last.t.get(), dur, last.pos, last.pos, false, last.drag_origin, last_state);
        }

        Self { segments, cursor_names, impacts, duration, first_event_t: Some(first_t), hide_before_first, ripple_sec: params.ripple_sec }
    }

    pub fn ripple_sec(&self) -> f64 { self.ripple_sec }

    pub fn evaluate(&self, t: NonNeg) -> Option<PointerFrame> {
        if self.segments.is_empty() { return None; }
        let tc = t.get().min(self.duration.get());
        if self.hide_before_first && let Some(ft) = self.first_event_t && tc + EPS < ft {
            return None;
        }
        let idx = self.segments.partition_point(|s| s.t0 <= tc + EPS).saturating_sub(1);
        let s = self.segments[idx.min(self.segments.len() - 1)];
        let span = s.t1 - s.t0;
        let u = if span > EPS { Unit::from_ratio(tc - s.t0, span).unwrap_or(Unit::ONE) } else { Unit::ONE };
        let f = if s.smooth { smoother_step(u) } else { u };
        let pos = s.p0.lerp(s.p1, f);

        let mut active_impacts = Vec::new();
        if self.ripple_sec > 0.0 && !self.impacts.is_empty() {
            let lo = self.impacts.partition_point(|c| c.t.get() + self.ripple_sec <= tc + EPS);
            let hi = self.impacts.partition_point(|c| c.t.get() <= tc + EPS);
            for c in &self.impacts[lo..hi] {
                let el = tc - c.t.get();
                if el >= -EPS && el < self.ripple_sec - EPS {
                    let progress = Unit::from_ratio(el.max(0.0), self.ripple_sec).map_or(0.0, Unit::get);
                    active_impacts.push(ActiveImpact {
                        event_index: c.source_index,
                        source_line: c.source_line,
                        t: c.t.get(),
                        x: c.pos.x.get(),
                        y: c.pos.y.get(),
                        kind: c.kind,
                        progress,
                    });
                }
            }
        }

        Some(PointerFrame {
            t: tc,
            x: pos.x.get(),
            y: pos.y.get(),
            dragging: s.drag_origin.is_some(),
            drag_origin: s.drag_origin.map(|p| (p.x.get(), p.y.get())),
            visible: s.visible,
            cursor: s.cursor_idx.map(|i| self.cursor_names[i].clone()),
            active_impacts,
        })
    }
}
