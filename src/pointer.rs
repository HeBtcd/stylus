use crate::model::{EPS, NonNeg, PointerEvent, PointerKind, PointerParams, Unit, UnitPoint, smoother_step};
use serde::{Deserialize, Serialize};

fn is_false(v: &bool) -> bool { !*v }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PointerFrame {
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub click_progress: Option<f64>,
    pub double_click: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub refused: bool,
    #[serde(default)]
    pub dragging: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drag_origin: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerVisualKey {
    x: u64,
    y: u64,
    click_progress: Option<u64>,
    double_click: bool,
    refused: bool,
    dragging: bool,
    drag_origin: Option<(u64, u64)>,
}

impl PointerFrame {
    pub fn visual_key(&self) -> PointerVisualKey {
        PointerVisualKey {
            x: self.x.to_bits(),
            y: self.y.to_bits(),
            click_progress: self.click_progress.map(f64::to_bits),
            double_click: self.double_click,
            refused: self.refused,
            dragging: self.dragging,
            drag_origin: self.drag_origin.map(|(ox, oy)| (ox.to_bits(), oy.to_bits())),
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
}

#[derive(Debug, Clone)]
pub struct PointerTrack {
    segments: Vec<Segment>,
    impacts: Vec<PointerEvent>,
    duration: NonNeg,
    ripple_sec: f64,
}

impl PointerTrack {
    pub fn build(events: &[PointerEvent], duration: NonNeg, synthesize: bool, params: PointerParams) -> Self {
        let dur = duration.get();
        let mut impacts: Vec<PointerEvent> = Vec::new();
        for ev in events.iter().filter(|e| e.kind.is_impact()) {
            if let Some(last) = impacts.last_mut() && (ev.t.get() - last.t.get()).abs() <= params.dedup_eps_sec {
                *last = ev.clone();
            } else {
                impacts.push(ev.clone());
            }
        }
        if events.is_empty() {
            return Self { segments: Vec::new(), impacts, duration, ripple_sec: params.ripple_sec };
        }

        let mut segments = Vec::with_capacity(events.len() * 3 + 2);
        let push = |segs: &mut Vec<Segment>, t0: f64, t1: f64, p0: UnitPoint, p1: UnitPoint, smooth: bool, drag_origin: Option<UnitPoint>| {
            segs.push(Segment { t0, t1, p0, p1, smooth, drag_origin });
        };

        if events[0].t.get() > 0.0 {
            push(&mut segments, 0.0, events[0].t.get(), events[0].pos, events[0].pos, false, events[0].drag_origin);
        }
        for w in events.windows(2) {
            let (prev, next) = (&w[0], &w[1]);
            let (t_prev, t_next) = (prev.t.get(), next.t.get());
            let gap = t_next - t_prev;
            if gap <= 0.0 { continue; }
            if !synthesize {
                push(&mut segments, t_prev, t_next, prev.pos, prev.pos, false, prev.drag_origin);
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
                push(&mut segments, t_prev, start_t, prev.pos, prev.pos, false, prev.drag_origin);
            }
            if arrive_t > start_t + EPS {
                push(&mut segments, start_t, arrive_t, prev.pos, next.pos, true, prev.drag_origin);
            }
            if t_next > arrive_t + EPS {
                push(&mut segments, arrive_t, t_next, next.pos, next.pos, false, next.drag_origin);
            }
        }
        let last = events.last().unwrap();
        if dur >= last.t.get() {
            push(&mut segments, last.t.get(), dur, last.pos, last.pos, false, last.drag_origin);
        }

        Self { segments, impacts, duration, ripple_sec: params.ripple_sec }
    }

    pub fn evaluate(&self, t: NonNeg) -> Option<PointerFrame> {
        if self.segments.is_empty() { return None; }
        let tc = t.get().min(self.duration.get());
        let idx = self.segments.partition_point(|s| s.t0 <= tc).saturating_sub(1);
        let s = self.segments[idx.min(self.segments.len() - 1)];
        let span = s.t1 - s.t0;
        let u = if span > EPS { Unit::from_ratio(tc - s.t0, span).unwrap_or(Unit::ONE) } else { Unit::ONE };
        let f = if s.smooth { smoother_step(u) } else { u };
        let pos = s.p0.lerp(s.p1, f);

        let cidx = self.impacts.partition_point(|c| c.t.get() <= tc);
        let (click_progress, double_click, refused) = if cidx > 0 && self.ripple_sec > 0.0 {
            let c = &self.impacts[cidx - 1];
            let el = tc - c.t.get();
            if (0.0..=self.ripple_sec).contains(&el) {
                (Some(Unit::from_ratio(el, self.ripple_sec).map_or(0.0, Unit::get)), c.kind == PointerKind::DoubleClick, c.kind == PointerKind::Refused)
            } else { (None, false, false) }
        } else { (None, false, false) };

        Some(PointerFrame {
            t: tc,
            x: pos.x.get(),
            y: pos.y.get(),
            click_progress,
            double_click,
            refused,
            dragging: s.drag_origin.is_some(),
            drag_origin: s.drag_origin.map(|p| (p.x.get(), p.y.get())),
        })
    }
}
