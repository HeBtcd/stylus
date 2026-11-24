---
name: stylus
description: Validate pointer event logs, evaluate smoothed pointer and auto-zoom camera tracks, composite diagnostic PNG frames or multi-frame grid sheets, and render cursor-animated videos with stylus.
---

# stylus

Operational reference for the `stylus` CLI and library crate.

## Workflow

1. Validate event syntax and coordinates with `stylus validate`.
2. Inspect numeric pointer/camera trajectories with `stylus trace`, or inspect single/multi-timestamp frames with `stylus frame --blank <WxH>`, `stylus frame --frames <dir>` (no `ffmpeg` required), or `stylus frame --in <video>`.
3. Render final video with `stylus render`.

## CLI Subcommands

`<EVENTS>` is required on every subcommand. Passing `-` reads events from `stdin`. Passing `-` to `--config` reads configuration JSON from `stdin`. `stdin` (`-`) may be read at most once per invocation.

External binary requirements:
- `validate`, `trace`, `frame --blank`, and `frame --frames` run standalone without external tools.
- `frame --in` and `render --in` invoke `ffprobe` and `ffmpeg`.
- `render --blank` and `render --frames` invoke `ffmpeg`.

### `validate`

```text
stylus validate [OPTIONS] <EVENTS>
```

| Flag | Type / Values | Default | Notes |
|---|---|---|---|
| `--coords` | `normalized` \| `pixels` | `normalized` | Input event coordinate space |
| `--width` | `u32` | — | Positive; must be paired with `--height` |
| `--height` | `u32` | — | Positive; must be paired with `--width` |

- Silent on valid input (exit `0`).
- Prints `stylus: <reason>` lines to `stderr` and exits `1` on coordinate/bounds errors or if only one of `--width`/`--height` is given.
- Exits `2` on I/O or JSON parse errors.

### `trace`

```text
stylus trace [OPTIONS] --duration <DURATION> <EVENTS>
```

| Flag | Type / Values | Default | Notes |
|---|---|---|---|
| `--duration` | `f64` (required) | — | Finite, `>= 0` |
| `--fps` | `f64` | `60` | Finite, `> 0` |
| Common tuning flags | see below | — | `pixels` requires `--width` and `--height` |

- Samples at `t = idx / fps` for `idx = 0, 1, ...` while `t <= duration + 1e-9` (clamped to `duration`; emits one sample at `t = 0.0` when `duration == 0.0`).
- Prints JSONL to `stdout`, one object per sample:
  `{"t": <f64>, "pointer": <PointerFrame | null>, "camera": <CameraFrame>}`

### `frame`

```text
stylus frame [OPTIONS] --at <AT>... --out <OUT> <EVENTS>
```

| Flag | Type / Values | Default | Notes |
|---|---|---|---|
| `--at` | `f64` list (required) | — | One or more finite timestamps `>= 0` (comma-separated `--at <t1,t2,...>` or repeated `--at <t>`); each `req_t` is evaluated at `tc = req_t.min(track_duration)` |
| `--out` | `Path` (required) | — | Output PNG path; parent directories created if needed |
| `--in` | `Path` | — | Source video (conflicts with `--blank` and `--frames`) |
| `--blank` | `<WIDTH>x<HEIGHT>` | — | Case-insensitive `x`; positive `u32` dimensions; dark `#141821` canvas with `#222936` `64` px grid (conflicts with `--in` and `--frames`) |
| `--frames` | `Path` | — | Directory of `.png` frames (case-insensitive extension, sorted lexicographically); dimensions probed from first PNG (conflicts with `--in` and `--blank`) |
| `--step-duration` | `f64` | `0.5` | Finite, `> 0`; seconds per frame when `--frames` is used |
| `--duration` | `f64` | — | With `--blank`: finite, `> 0`; if omitted with `--blank`, uses `max(max_at + 1.0, 1.0, last_event_t + 0.5)` where `max_at` is the maximum requested `--at`. With `--frames`: overrides `paths.len() * step_duration` before `.max(max_at)`. Ignored with `--in` |
| `--fps` | `f64` | `60` | Finite, `> 0`; scales per-frame velocity for motion blur |
| `--cols` | `u32` | `4` | Grid column cap when multiple `--at` timestamps are supplied; must be `>= 1` when `at.len() > 1` |
| `--tile-width` | `u32` | `320` | Tile width in pixels when multiple `--at` timestamps are supplied; must be `>= 16` when `at.len() > 1` |
| Common tuning flags | see below | — | If `--width`/`--height` are omitted, `--coords pixels` falls back to source/frames/blank dimensions |

- Requires exactly one of `--in`, `--frames`, or `--blank`.
- With `--in`, probes source video and sets `track_duration = info.duration.max(max_at)`. For each requested timestamp `req_t`, extracts the video frame at `req_t.min(info.duration - 0.001).max(0.0)` when `info.duration > 0.002` (else `req_t`).
- With `--frames`, sets `track_duration = duration.unwrap_or(paths.len() * step_duration).max(max_at)`. For each requested timestamp `req_t`, selects PNG index `floor(req_t / step_duration).max(0).min(paths.len() - 1)` and verifies its dimensions match the first frame.
- **Single-timestamp mode** (`--at <t>`, `at.len() == 1`):
  - Composites a full-size (`src_w x src_h`) PNG and writes it to `--out`.
  - Prints pretty-printed single-frame JSON summary to `stdout`.
- **Multi-timestamp grid mode** (`--at <t1,t2,...>` or repeated `--at`, `at.len() > 1`):
  - Requires `--cols >= 1` and `--tile-width >= 16`.
  - Computes aspect-preserved tile dimensions `tile_w = tile_width` and `tile_h = round(tile_w * src_h / src_w).max(16)`, compositing each timestamp into a `tile_w x tile_h` tile.
  - Arranges tiles via `compose_frame_grid` with `actual_cols = cols.min(tiles.len()).max(1)`, `rows = ceil(tiles.len() / actual_cols)`, `4` px padding (`pad = 4`) around and between tiles on a `#0F131A` (`rgb(15, 19, 26)`) background, and a `1` px `#465268` (`rgb(70, 82, 104)`) border around each tile (`grid_w = actual_cols * tile_w + (actual_cols + 1) * 4`, `grid_h = rows * tile_h + (rows + 1) * 4`).
  - Writes the tiled grid PNG to `--out` and prints pretty-printed grid JSON summary to `stdout`.

### `render`

```text
stylus render [OPTIONS] --out <OUT> <EVENTS>
```

| Flag | Type / Values | Default | Notes |
|---|---|---|---|
| `--out` | `Path` (required) | — | Output video path; parent directories created if needed |
| `--in` | `Path` | — | Source video (conflicts with `--blank` and `--frames`); preserves optional audio stream |
| `--blank` | `<WIDTH>x<HEIGHT>` | — | Case-insensitive `x`; positive `u32` dimensions (conflicts with `--in` and `--frames`) |
| `--frames` | `Path` | — | Directory of `.png` frames (case-insensitive extension, sorted lexicographically); dimensions probed from first PNG (conflicts with `--in` and `--blank`) |
| `--step-duration` | `f64` | `0.5` | Finite, `> 0`; seconds per frame when `--frames` is used |
| `--duration` | `f64` | — | Required when `--blank` is used; optional with `--frames` (defaults to `paths.len() * step_duration`). Finite, `> 0` for `--blank` and `--frames`; ignored with `--in` |
| `--fps` | `f64` | source fps / `60` | Finite, `> 0`; defaults to probed `avg_frame_rate` (or `r_frame_rate`, fallback `60.0`) for `--in`, or `60.0` for `--blank` and `--frames` |
| Common tuning flags | see below | — | If `--width`/`--height` are omitted, `--coords pixels` falls back to source/frames/blank dimensions |

- Requires exactly one of `--in`, `--frames`, or `--blank`.
- Output pixel dimensions are rounded down to even values with a floor of `2`: `dst_w = (src_w & !1).max(2)`, `dst_h = (src_h & !1).max(2)`.
- Codec selection by `--out` extension:
  - `.webm` (case-insensitive): `libvpx-vp9` (`-crf 24 -b:v 0 -pix_fmt yuv420p`, plus `libopus` if `--in` has audio).
  - Other extensions: `libx264` (`-preset medium -crf 18 -pix_fmt yuv420p -movflags +faststart`, plus `aac` if `--in` has audio).
- With `--frames`, renders `round(duration * fps).max(1)` frames at `t = idx / fps`, sampling PNG index `floor(t / step_duration).max(0).min(paths.len() - 1)` (verifying dimensions match the first frame) with no audio stream.
- With `--blank`, renders `round(duration * fps).max(1)` frames.
- Prints pretty-printed JSON summary to `stdout`.

### Common Tuning Flags (`trace`, `frame`, `render`)

CLI flags override values loaded from `--config`.

| Flag | Type / Values | Effect / Default |
|---|---|---|
| `--coords` | `normalized` \| `pixels` | Default `normalized` |
| `--width` | `u32` | Must be paired with `--height` |
| `--height` | `u32` | Must be paired with `--width` |
| `--config` | `Path` | JSON configuration path (`-` for `stdin`) |
| `--no-synthesize` | bool flag | Sets `motion.synthesize_discrete = false` |
| `--no-zero-phase` | bool flag | Sets `motion.zero_phase = false` |
| `--no-auto-zoom` | bool flag | Sets `camera.auto_zoom = false` |
| `--zoom-scale` | `f64` | Overrides `camera.zoom_scale` (validated `>= 1.0`) |
| `--cursor-scale` | `f64` | Overrides `motion.cursor_scale` (validated `> 0`) |
| `--no-ripple` | bool flag | Sets `motion.ripple_enabled = false` |
| `--blur-samples` | `usize` | Overrides `motion.motion_blur_samples` (validated `>= 1`) |
| `--idle-hide` | `f64` | Sets `motion.idle_hide_after` (validated `>= 0`) |
| `--loop-return` | `f64` | Sets `motion.loop_return` (validated `>= 0`) |

## Events Input Schema

- **Framing**: Empty/whitespace-only input parses as `[]`. Trimmed input starting with `[` parses as a JSON array of `PointerEvent`. Otherwise parses as JSONL (one `PointerEvent` JSON object per non-empty line).
- **Strict fields**: All event objects reject unknown fields.
- **Sorting**: Events may be unsorted on input; after validation they are stably sorted by `t`.

### `PointerEvent`

| Field | Type | Required | Constraints / Notes |
|---|---|---|---|
| `t` | `f64` | yes | Seconds; finite, `>= 0.0` |
| `x` | `f64` | yes | Finite; must normalize into `[0.0, 1.0]` |
| `y` | `f64` | yes | Finite; must normalize into `[0.0, 1.0]` |
| `kind` | `PointerKind` | yes | `move`, `down`, `up`, `click`, `right_click`, `double_click`, `drag_start`, `drag_move`, `drag_end`, `scroll` |
| `cursor` | `CursorShape` | no | `arrow`, `hand`, `text`, `crosshair`, `hidden`. Defaults to `arrow` initially; sticky across events when omitted (`null`) |
| `target_box` | `TargetBox` | no | `{"x": f64, "y": f64, "w": f64, "h": f64}` (`deny_unknown_fields`). Finite coordinates, `w > 0.0`, `h > 0.0`. Used for Fitts target width `min(w, h)` |
| `dx` | `f64` | no | Finite if present |
| `dy` | `f64` | no | Finite if present |

Event kind groupings:
- **Click kinds** (`click`, `right_click`, `double_click`, `down`): trigger click dwell, `near_click_dynamics`, click anchoring, click ripple, and camera auto-zoom clusters.
- **Press kinds** (`click`, `right_click`, `double_click`, `down`, `drag_start`): trigger `press_scale` compression animation.

## Coordinate Rules

- Origin `(0, 0)` is top-left; `+x` points right, `+y` points down.
- `normalized` (`--coords normalized`, default): `x` and `y` must satisfy `0.0 <= x <= 1.0` and `0.0 <= y <= 1.0`.
- `pixels` (`--coords pixels`): requires positive `(width, height)` from `--width`/`--height` (or fallback to `--in`/`--frames`/`--blank` dimensions in `frame`/`render`). Normalizes `x /= width`, `y /= height`, and `target_box` `{x /= width, y /= height, w /= width, h /= height}`, then requires `0.0 <= x <= 1.0` and `0.0 <= y <= 1.0`.
- All track evaluations (`trace`, `frame`) emit normalized coordinates in `[0.0, 1.0]`.
- **Viewport projection**: When `zoom > 1.0001` (`place_viewport` threshold `> 1.000_001`), `crop_w = crop_h = 1.0 / zoom` (otherwise `crop_x = 0, crop_y = 0, crop_w = 1, crop_h = 1`). `snap_edges` anchors viewport borders within `[0, 1 - crop_w]` and `[0, 1 - crop_h]`. Screen pixel position of cursor is `((x - crop_x) / crop_w) * dst_w`, `((y - crop_y) / crop_h) * dst_h`.

## Physics & Track Evaluation Behavior (`src/track.rs`, `src/camera.rs`)

Both `PointerTrack` and `CameraTrack` precompute samples on a `240` Hz grid (`dt = 1.0 / 240.0` seconds) over `[0.0, duration]` using the 3-atom second-order dynamics primitives (`step`, `kick`, `try_stop`):

- **Pointer `(x, y)` filtering (`filter_xy`)**:
  - Samples raw target positions across the `240` Hz grid (linearly interpolating between events when `0 < gap <= 0.12`, or `gap <= 0.50` with `dist <= 0.03`, otherwise holding the previous position; applies smootherstep `loop_return` toward the first event over the trailing `loop_return` seconds if configured).
  - Selects per-step dynamics (`dynamics_for_time`): `near_click_dynamics` when the next click is within `0.14s` (`0 <= click.t - t <= 0.14`), else `drag_dynamics` when the latest event at or before `t` is `drag_start` or `drag_move`, else `move_dynamics`.
  - **Forward pass**: Advances `sx` and `sy` using analytical `step(DynamicsState { value: raw[i - 1], velocity: (raw[i] - raw[i - 1]) / dt }, state, def, dt)` (linearly varying target from `raw[i - 1]` with slope `v_in = (raw[i] - raw[i - 1]) / dt` over `dt`), followed by `try_stop(state, raw[i], def, DynamicsPrecision { maximum_error: 1e-5 })` and clamping to `[0.0, 1.0]`. When `zero_phase` is `true`, `def.frequency` is doubled (`frequency * 2.0`).
  - **Backward pass** (when `zero_phase && n > 2`): Reverses across the forward trajectory using `def = DynamicsDef { frequency: base_def.frequency * 2.0, damping: base_def.damping, response: 0.0 }`, advancing via analytical `step(DynamicsState { value: fwd[i + 1], velocity: (fwd[i] - fwd[i + 1]) / dt }, state, def, dt)` and `try_stop(..., maximum_error: 1e-5)`.
  - **Click grid insertion & anchoring**: Inserts exact click timestamps into the sample grid (`insert_click_grid_points`) and blends a smootherstep position correction over `[max(first_t, click.t - click_anchor_window, prev_click_mid), min(last_t, click.t + click_anchor_window, next_click_mid)]` (`anchor_clicks`) so `xy` equals `(click.x, click.y)` at `click.t`.
- **Pointer press scale (`compute_press_scales`)**:
  - Piecewise-constant target: `cfg.press_scale` when `t` lies within `[p.t - press_lead, p.t + 0.08]` for any press event `p`, else `1.0`.
  - On target jump (`delta = target - prev_target != 0.0`), applies `state = kick(state, delta, cfg.press_dynamics)` to inject the `-r * w * delta` velocity impulse, then advances with stationary target `step(DynamicsState { value: target, velocity: 0.0 }, state, cfg.press_dynamics, dt)`, snaps via `try_stop(state, target, cfg.press_dynamics, DynamicsPrecision { maximum_error: 1e-4 })`, and clamps to `[0.4, 1.5]`.
- **Pointer tilt rotation (`compute_rotations`)**:
  - Computes continuous target tilt angle `target_deg` from filtered velocity `(vx, vy)` when `speed > 0.02` (`-tilt_max_deg * clamp(speed / 1.5, 0, 1) * clamp((vx - vy) / (speed * sqrt(2)), -1, 1)`), else `0.0`.
  - Advances via analytical `step(DynamicsState { value: prev_target, velocity: (target_deg - prev_target) / dt }, state, cfg.tilt_dynamics, dt)`, snaps with `try_stop(..., maximum_error: 1e-4)`, and converts degrees to radians.
- **Camera zoom & focus (`CameraTrack::build`)**:
  - Groups clicks (with `t <= duration`) into temporal groups separated by at most `cluster_gap`, creating zoom clips over `[max(0, first_t - 0.30), min(duration, last_t + zoom_hold)]` (clamped to not overlap the previous clip and skipped if `end <= start + 0.01`). Within each clip, greedily partitions clicks into spatial clusters of bounding span `<= (0.50 / zoom_scale, 0.70 / zoom_scale)` and switches focus `0.25s` before the next spatial cluster's `first_t` (with `0.35s` pre-clip focus pre-aim at zoom `1.0`).
  - Evaluates piecewise-constant targets `(zoom, focus_x, focus_y)` across the `240` Hz grid. Whenever a target component changes (`dz != 0.0`, `dx != 0.0`, `dy != 0.0`), applies `kick(state, delta, cfg.camera_dynamics)`, advances with stationary target `step(DynamicsState { value: target, velocity: 0.0 }, state, cfg.camera_dynamics, step_dt)`, and snaps with `try_stop(..., DynamicsPrecision { maximum_error: 1e-5 })`.

## Configuration Schema (`--config`)

Top-level JSON object (`deny_unknown_fields`):
```json
{
  "motion": { ... },
  "camera": { ... }
}
```
Both `motion` and `camera` are optional and default to the values below. All structs reject unknown fields.

### `DynamicsDef`

Object `{"frequency": f64, "damping": f64, "response": f64}` (`deny_unknown_fields`):
- `frequency`: finite, `>= 0.0`
- `damping`: finite, `>= 0.0`
- `response`: finite

### `motion` (`MotionConfig`)

| Field | Type | Default | Constraints / Role |
|---|---|---|---|
| `synthesize_discrete` | `bool` | `true` | Inserts Fitts-timed min-jerk curved intermediate moves when `dist > 0.005` and `gap > 0.12` |
| `fitts_a` | `f64` | `0.14` | Finite, `>= 0.0` |
| `fitts_b` | `f64` | `0.11` | Finite, `>= 0.0` |
| `min_move_dur` | `f64` | `0.16` | Finite, `>= 0.0` |
| `max_move_dur` | `f64` | `0.72` | Finite, `>= min_move_dur` |
| `arc_ratio` | `f64` | `0.08` | Finite, `>= 0.0` |
| `move_dynamics` | `DynamicsDef` | `{"frequency":4.5,"damping":0.92,"response":1.15}` | Base pointer dynamics |
| `near_click_dynamics` | `DynamicsDef` | `{"frequency":7.5,"damping":1.0,"response":1.0}` | Active within `0.14s` before a click |
| `drag_dynamics` | `DynamicsDef` | `{"frequency":8.5,"damping":1.0,"response":1.0}` | Active after `drag_start` / `drag_move` |
| `zero_phase` | `bool` | `true` | Forward-backward filtering (doubles `frequency`, backward `response = 0.0`) |
| `click_anchor_window` | `f64` | `0.18` | Finite, `>= 0.0`; smoothstep correction guaranteeing exact click coordinates at `click.t` |
| `press_lead` | `f64` | `0.06` | Finite, `>= 0.0`; press window `[t - press_lead, t + 0.08]` |
| `press_scale` | `f64` | `0.82` | Finite, `(0.1, 2.0]` |
| `press_dynamics` | `DynamicsDef` | `{"frequency":6.0,"damping":0.65,"response":-0.25}` | Press scale dynamics |
| `tilt_max_deg` | `f64` | `12.0` | Finite, `>= 0.0`; max velocity-based cursor tilt in degrees |
| `tilt_dynamics` | `DynamicsDef` | `{"frequency":5.0,"damping":0.85,"response":0.5}` | Tilt angle dynamics |
| `motion_blur_samples` | `usize` | `5` | `>= 1`; draws trailing ghosts when `> 1`, frame speed `> 2.5` px, and `motion_blur_shutter > 0` |
| `motion_blur_shutter` | `f64` | `0.45` | Finite, `>= 0.0` |
| `idle_hide_after` | `f64 \| null` | `null` | Finite, `>= 0.0` if set; fades out over `0.15s` after idle threshold |
| `idle_reveal_lead` | `f64` | `0.25` | Finite, `>= 0.0`; fades back in ahead of next event |
| `loop_return` | `f64 \| null` | `null` | Finite, `>= 0.0` if set; smoothly returns raw pointer target to first event over trailing `loop_return` seconds |
| `cursor_scale` | `f64` | `1.0` | Finite, `> 0.0` |
| `ripple_duration` | `f64` | `0.42` | Finite, `>= 0.0` |
| `ripple_enabled` | `bool` | `true` | Enables click ripple rings |

### `camera` (`CameraConfig`)

| Field | Type | Default | Constraints / Role |
|---|---|---|---|
| `auto_zoom` | `bool` | `true` | Activates when `true`, `zoom_scale > 1.0001`, `duration > 0`, and at least one click has `t <= duration` |
| `zoom_scale` | `f64` | `1.85` | Finite, `>= 1.0` |
| `zoom_hold` | `f64` | `1.2` | Finite, `>= 0.0`; seconds held after last click in temporal cluster |
| `cluster_gap` | `f64` | `2.6` | Finite, `>= 0.0`; max gap between clicks in the same zoom clip |
| `camera_dynamics` | `DynamicsDef` | `{"frequency":1.6,"damping":0.96,"response":0.15}` | Zoom and focus point dynamics |
| `snap_edges` | `f64` | `0.25` | Finite, `>= 0.0`; clamped internally to `min(0.45, 0.45 * crop_w)` |

## Output Schemas

### `PointerFrame`

Present under `"pointer"` in `trace` and `frame` output, or `null` when event input is empty:

- `t` (`f64`): evaluated timestamp (clamped to `[0, duration]`)
- `x`, `y` (`f64`): normalized position `[0.0, 1.0]`
- `vx`, `vy` (`f64`): normalized velocity (units/sec)
- `rotation` (`f64`): tilt angle in radians
- `press_scale` (`f64`): cursor press animation scale multiplier (clamped to `[0.4, 1.5]` for `t > 0` grid steps)
- `alpha` (`f64`): cursor opacity `[0.0, 1.0]` (`0.0` when `cursor == "hidden"`)
- `cursor` (`CursorShape`): `"arrow"` \| `"hand"` \| `"text"` \| `"crosshair"` \| `"hidden"`
- `click_progress` (`f64 | null`): `[0.0, 1.0]` during `[click.t, click.t + ripple_duration]` when `ripple_enabled && ripple_duration > 0`, else `null`
- `double_click` (`bool`): `true` when active ripple originates from `double_click`

### `CameraFrame`

Present under `"camera"` in `trace` and `frame` output:

- `t` (`f64`): evaluated timestamp
- `zoom` (`f64`): `>= 1.0` (`1.0` when `<= 1.0001`)
- `focus_x`, `focus_y` (`f64`): normalized focus center `[0.0, 1.0]`
- `crop_x`, `crop_y`, `crop_w`, `crop_h` (`f64`): normalized viewport rectangle

### `frame` Summary (`stdout`)

Single timestamp (`--at <t>`):
```json
{
  "t": 0.0,
  "out": "path/to/frame.png",
  "width": 1920,
  "height": 1080,
  "pointer": { ... },
  "camera": { ... }
}
```

Multiple timestamps (`--at <t1,t2,...>` or repeated `--at`):
```json
{
  "width": 1300,
  "height": 376,
  "cols": 4,
  "rows": 2,
  "tile_width": 320,
  "tile_height": 180,
  "out": "path/to/grid.png",
  "frames": [
    {
      "index": 0,
      "t": 0.0,
      "pointer": { ... },
      "camera": { ... }
    }
  ]
}
```

### `render` Summary (`stdout`)

```json
{
  "width": 1920,
  "height": 1080,
  "fps": 60.0,
  "frames": 120,
  "duration": 2.0,
  "out": "path/to/out.mp4"
}
```

## Public Library Exports (`src/lib.rs`)

Public modules: `camera`, `model`, `render`, `synthesize`, `track`, `video`, plus re-exported crate `dynamics`.

Crate-root (`stylus::*`) re-exports:
- **`dynamics` (3-atom second-order dynamics)**: `DynamicsDef`, `DynamicsPrecision`, `DynamicsState`, `kick`, `step`, `try_stop` (and crate module `dynamics`).
- **`camera`**: `CameraFrame`, `CameraTrack`, `place_viewport`.
- **`model`**: `CameraConfig`, `CoordSpace`, `CursorShape`, `MotionConfig`, `PointerEvent`, `PointerKind`, `StylusConfig`, `TargetBox`, `normalize_and_validate_events`, `parse_events`, `validate_config`.
- **`render`**: `blank_canvas`, `compose_frame_grid`, `composite_frame`, `crop_and_scale_rgba`.
- **`synthesize`**: `synthesize_discrete_moves`.
- **`track`**: `PointerFrame`, `PointerTrack`.
- **`video`**: `RenderSummary`, `VideoInfo`, `VideoSource` (`Video`, `Frames`, `Blank`), `collect_frame_sequence`, `extract_video_frame`, `load_png_rgba`, `probe_video`, `render_video_stream`.

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | Success (including `validate` on valid input) |
| `1` | `validate` only: event validation failed (`t < 0`, non-finite values, out-of-range coordinates, invalid `target_box`, missing `--width`/`--height` for `pixels`, or only one of `--width`/`--height` supplied) |
| `2` | CLI argument parse error; I/O failure; reading `stdin` (`-`) more than once; invalid JSON or unknown fields in events/config; invalid config values; invalid flags (`--duration`, `--fps`, `--step-duration`, `--at`, `--cols < 1` or `--tile-width < 16` when `at.len() > 1`, `--blank`, unpaired `--width`/`--height` on `trace`/`frame`/`render`, missing/conflicting `--in`/`--frames`/`--blank`, missing `--duration` on `render --blank`); `--frames` errors (empty/no PNGs, decode failure, or frame dimension mismatch); `ffprobe`/`ffmpeg` failure |
