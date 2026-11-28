# Pointer Physics & Camera Auto-Zoom

## 1. Discrete Move Synthesis (`synthesize_discrete_moves`)

Runs when `motion.synthesize_discrete == true` and `events.len() >= 2`. For each adjacent `(prev, next)` pair with `dx = next.x - prev.x`, `dy = next.y - prev.y`, `dist = dx.hypot(dy)`, `gap = next.t - prev.t`:

1. **Trigger**: `dist > 0.005 && gap > 0.12`.
2. **Fitts duration**:
   - `target_w = next.target_box.map_or(0.05, |b| b.w.min(b.h).max(1e-4))`
   - `raw_dur = (fitts_a + fitts_b * (dist / target_w + 1.0).log2()).clamp(min_move_dur, max_move_dur)`
   - `dwell = if next.kind.is_click() { 0.08_f64.min(gap * 0.15) } else { 0.0 }`
   - `move_dur = raw_dur.min((gap - dwell).max(0.0))` (skipped if `move_dur <= 0.01`).
3. **Timing & kind**:
   - `arrive_t = next.t - dwell`, `start_t = (arrive_t - move_dur).max(prev.t)`.
   - `step_kind = DragMove` if `prev.kind` in `{DragStart, DragMove}` and `next.kind` in `{DragMove, DragEnd}`; else `Move`.
   - Emits hold event at `(start_t, prev.x, prev.y)` if `start_t > prev.t + 1e-6`, and arrival event at `(arrive_t, next.x, next.y)` with `next.cursor.or(prev.cursor)` if `arrive_t < next.t - 1e-6`. Both hold events (`cursor: prev.cursor`) and intermediate arc events (`cursor: prev.cursor`) leave `target_box`, `dx`, and `dy` as `None`.
4. **Arc trajectory**:
   - `steps = ((arrive_t - start_t) * 120.0).round().max(2.0) as usize`.
   - Unit normal `(nx, ny) = (-dy / dist, dx / dist)`, `sign = if dx * 0.7 + dy * 1.3 >= 0.0 { 1.0 } else { -1.0 }`, `arc_amp = dist * arc_ratio * sign`.
   - For `s in 1..steps`, `u = s / steps`: `mj = u^3 * (10 - 15u + 6u^2)` (`smoother_step`), `bow = 4 * u * (1 - u) * arc_amp`, `pos = (prev + d * mj + n * bow).clamp(0.0, 1.0)`.

## 2. `PointerTrack` Construction & Evaluation

If `dense.is_empty()` or `duration < 0.0`, `samples` is empty and `evaluate()` returns `None`.
Otherwise samples on a `240 Hz` grid (`dt = 1.0 / 240.0`) over `[0.0, duration]` (single `0.0` sample if `duration == 0.0`; points within `1e-9` deduplicated).

### Raw Target Sampling (`sample_raw_target`)
- Clamps `t < dense[0].t` to `(first.x, first.y)` and `t >= dense.last().t` to `(last.x, last.y)`.
- **`loop_return`**: if `Some(loop_dur)` with `loop_dur > 0.0 && duration > loop_dur` and `t > duration - loop_dur`, blends via `smoother_step((t - loop_start) / loop_dur)` from `base` (`last` if `last.t <= loop_start`, else raw sample at `loop_start`) back to `(first.x, first.y)`.
- **Segment interpolation**: linearly interpolates `(lower, upper)` if `is_continuous_move`: `gap > 0.0` AND (`gap <= 0.12` OR (`gap <= 0.50 && dist <= 0.03`)); otherwise holds `(lower.x, lower.y)`.

### Spring-Damper XY Filter (`filter_xy`)
Uses `dynamics::{step, try_stop}` with `DynamicsPrecision { maximum_error: 1e-5 }`:
- **`dynamics_for_time(t)`**: `near_click_dynamics` if next click satisfies `0 <= click.t - t <= 0.14`; else `drag_dynamics` if latest event `<= t` is `DragStart | DragMove`; else `move_dynamics`.
- **Forward pass**: starts at `(raw[0], v=0)`. If `zero_phase`, doubles `frequency` (`base_def.frequency * 2.0`). Clamps output to `[0.0, 1.0]`.
- **Backward pass** (when `zero_phase && n > 2`): starts at `(fwd[n-1], v=0)` and steps backward using `frequency = base_def.frequency * 2.0` and `response = 0.0`; clamps to `[0.0, 1.0]`.

### Click Anchoring
1. `insert_click_grid_points`: inserts exact `click.t` timestamps into the time grid (linearly interpolated XY) if not already within `1e-7`.
2. `anchor_clicks`: if `click_anchor_window > 0.0`, for each click in `[first_t - 1e-7, last_t + 1e-7]`:
   - `support_start = first_t.max((click.t - window).max(prev_mid))`
   - `support_end = last_t.min((click.t + window).min(next_mid))`
   - Adds `(click.xy - xy[anchor_idx]) * weight` clamped to `[0.0, 1.0]`, where `weight` is `smoother_step` up to `click.t` and `1 - smoother_step` after `click.t`, then pins `xy[anchor_idx] = (click.x, click.y)`.

### Secondary Motion, Drag Spans, Cursor, Alpha, and Ripples
- **Drag spans (`compute_drag_spans`)**: opens on `DragStart` (ignores nested `DragStart` while open), closes on `DragEnd | Up`, or at `duration.max(start_t)` if unclosed. `active_drag(t)` matches `t in [start_t, end_t]`.
- **Press scale (`compute_press_scales`)**: target is `press_scale` when any `is_press_event()` has `t in [p.t - press_lead, p.t + 0.08]` or any `DragSpan` has `t in [start_t - press_lead, end_t]`, else `1.0`. Uses `kick` on target changes + `step`/`try_stop` (`maximum_error: 1e-4`) with `press_dynamics`; `out[0]` takes `target_at(times[0])` unclamped, and subsequent samples clamp to `[0.4, 1.5]`.
- **Tilt rotation (`compute_rotations`)**: from post-anchor XY finite-difference velocity `(vx, vy)` and `speed = vx.hypot(vy)`: if `speed > 0.02`, `target_deg = -tilt_max_deg * (speed / 1.5).clamp(0.0, 1.0) * ((vx - vy) / (speed * SQRT_2)).clamp(-1.0, 1.0)`, else `0.0`. Filtered by `tilt_dynamics` (`maximum_error: 1e-4`), stored in radians.
- **Evaluation (`PointerTrack::evaluate`)**: clamps `t` to `[0.0, duration]`, linearly interpolates `x, y, press_scale, rotation`, computes segment slope `(vx, vy)`.
- **Active cursor**: during active drag, searches backward from `t` down to `span.start_t` for `Some(cursor)`, defaulting to `CursorShape::Hand`; otherwise searches all prior synthesized events `<= t`, defaulting to `CursorShape::Arrow`.
- **Alpha (`compute_alpha`)**: `CursorShape::Hidden -> 0.0`. Without `idle_hide_after`, `1.0`. With `idle_hide_after`, `prev` and `next` are computed against the **synthesized `dense` event list** (not raw input events; e.g., synthesized moves wake the cursor `idle_reveal_lead` before `start_t`):
  - `time_since_prev = t - prev.t` (or `t` before first `dense` event); `time_until_next = next.t - t` (or `INFINITY` after last `dense` event).
  - If `time_until_next <= idle_reveal_lead`: `1.0` if `idle_reveal_lead <= 0.0 || time_since_prev <= idle_after`, else `smoother_step((idle_reveal_lead - time_until_next) / idle_reveal_lead)`.
  - Else if `time_since_prev <= idle_after`: `1.0`.
  - Else fades over `0.15s`: `(1.0 - smoother_step((time_since_prev - idle_after) / 0.15)).max(0.0)`.
- **Ripple**: if `ripple_enabled && ripple_duration > 0.0`, tracks most recent click `<= tc` within `elapsed <= ripple_duration`: `click_progress = Some((elapsed / ripple_duration).clamp(0.0, 1.0))`, `double_click = (kind == DoubleClick)`.

## 3. `CameraTrack` Auto-Zoom & `place_viewport`

### Zoom Clip & Spatial Cluster Construction
- Clicks filtered to `e.kind.is_click() && e.t <= dur`.
- If `!auto_zoom || zoom_scale <= 1.0001 || clicks.is_empty() || dur == 0.0`: emits 2 constant samples (`t=0.0`, `t=dur`) at `zoom = 1.0, focus = (0.5, 0.5)`.
- **Temporal grouping**: groups consecutive clicks with `c.t - last.t <= cluster_gap`.
- **Clip bounds**: `start = (first_t - 0.30).max(0.0)`, `end = (last_t + zoom_hold).min(dur)`; clamps `start = start.max(prev.end)` to prevent overlap; drops clip if `end <= start + 0.01`.
- **Spatial sub-clustering**: greedy bounding-box grouping within `max_span_x = 0.50 / zoom_scale`, `max_span_y = 0.70 / zoom_scale`; focus is box center `((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)`. Multi-cluster focus spans transition at `next_cluster.first_t - 0.25` (clamped to `[prev_start, end]`).
- **Target at `t`**: inside clip -> `(zoom_scale, span.focus_x, span.focus_y)`; within `0.35s` before clip start -> `(1.0, first.focus_x, first.focus_y)`; after ended clip -> `(1.0, last.focus_x, last.focus_y)`; fallback `(1.0, first_focus)` or `(1.0, 0.5, 0.5)`.
- Integrates `zoom`, `focus_x`, `focus_y` at `240 Hz` using `camera_dynamics` (`kick`/`step`/`try_stop`, `maximum_error: 1e-5`), clamping `zoom >= 1.0` and `focus in [0.0, 1.0]`.
- `evaluate(t)` linearly interpolates samples and snaps `zoom = 1.0` if `zoom <= 1.0001`.

### Viewport Placement (`place_viewport`)
- If `zoom.max(1.0) <= 1.000_001`: returns `(0.0, 0.0, 1.0, 1.0)`.
- `crop_w = 1.0 / z`, `crop_h = 1.0 / z`.
- `rx = snap_edges.clamp(0.0, 0.45).min(crop_w * 0.45)`, `ry = snap_edges.clamp(0.0, 0.45).min(crop_h * 0.45)`.
- `sx = ((focus_x - rx) / (1.0 - 2.0 * rx)).clamp(0.0, 1.0)` (if `1.0 - 2.0 * rx > 1e-9`, else `focus_x.clamp(0.0, 1.0)`), same for `sy`.
- `crop_x = ((1.0 - crop_w) * sx).clamp(0.0, 1.0 - crop_w)`, `crop_y = ((1.0 - crop_h) * sy).clamp(0.0, 1.0 - crop_h)`.
