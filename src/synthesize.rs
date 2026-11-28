use crate::model::{MotionConfig, PointerEvent, PointerKind};

pub fn synthesize_discrete_moves(events: &[PointerEvent], cfg: &MotionConfig) -> Vec<PointerEvent> {
    if !cfg.synthesize_discrete || events.len() < 2 {
        return events.to_vec();
    }

    let mut out = Vec::with_capacity(events.len() * 4);
    out.push(events[0].clone());

    for i in 1..events.len() {
        let prev = &events[i - 1];
        let next = &events[i];
        let dx = next.x - prev.x;
        let dy = next.y - prev.y;
        let dist = dx.hypot(dy);
        let gap = next.t - prev.t;

        if dist > 0.005 && gap > 0.12 {
            let target_w = next.target_box.map_or(0.05, |b| b.w.min(b.h).max(1e-4));
            let fitts = cfg.fitts_a + cfg.fitts_b * (dist / target_w + 1.0).log2();
            let raw_dur = fitts.clamp(cfg.min_move_dur, cfg.max_move_dur);
            let dwell = if next.kind.is_click() {
                0.08_f64.min(gap * 0.15)
            } else {
                0.0
            };
            let avail = (gap - dwell).max(0.0);
            let move_dur = raw_dur.min(avail);

            if move_dur > 0.01 {
                let arrive_t = next.t - dwell;
                let start_t = (arrive_t - move_dur).max(prev.t);
                let step_kind =
                    if matches!(prev.kind, PointerKind::DragStart | PointerKind::DragMove)
                        && matches!(next.kind, PointerKind::DragMove | PointerKind::DragEnd)
                    {
                        PointerKind::DragMove
                    } else {
                        PointerKind::Move
                    };

                if start_t > prev.t + 1e-6 {
                    out.push(PointerEvent {
                        t: start_t,
                        x: prev.x,
                        y: prev.y,
                        kind: step_kind,
                        cursor: prev.cursor,
                        target_box: None,
                        dx: None,
                        dy: None,
                    });
                }

                let span = arrive_t - start_t;
                let steps = (span * 120.0).round().max(2.0) as usize;
                let nx = -dy / dist;
                let ny = dx / dist;
                let sign = if dx * 0.7 + dy * 1.3 >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                let arc_amp = dist * cfg.arc_ratio * sign;

                for s in 1..steps {
                    let u = s as f64 / steps as f64;
                    let u3 = u * u * u;
                    let mj = u3 * (10.0 + u * (-15.0 + 6.0 * u));
                    let bow = 4.0 * u * (1.0 - u) * arc_amp;
                    let px = (prev.x + dx * mj + nx * bow).clamp(0.0, 1.0);
                    let py = (prev.y + dy * mj + ny * bow).clamp(0.0, 1.0);
                    out.push(PointerEvent {
                        t: start_t + span * u,
                        x: px,
                        y: py,
                        kind: step_kind,
                        cursor: prev.cursor,
                        target_box: None,
                        dx: None,
                        dy: None,
                    });
                }

                if arrive_t < next.t - 1e-6 {
                    out.push(PointerEvent {
                        t: arrive_t,
                        x: next.x,
                        y: next.y,
                        kind: step_kind,
                        cursor: next.cursor.or(prev.cursor),
                        target_box: None,
                        dx: None,
                        dy: None,
                    });
                }
            }
        }

        out.push(next.clone());
    }

    out
}
