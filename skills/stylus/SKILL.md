---
name: stylus
description: Validate pointer event logs, evaluate smoothed pointer and auto-zoom camera tracks, composite diagnostic PNG frames, and render cursor-animated videos with stylus.
---

# stylus

Operational reference for the `stylus` CLI.

## Workflow

1. Validate event syntax and coordinates with `stylus validate`.
2. Inspect numeric pointer/camera trajectories with `stylus trace`, or inspect a single frame with `stylus frame --blank <WxH>` (no `ffmpeg` required) or `stylus frame --in <video>`.
3. Render final video with `stylus render`.

## CLI Subcommands

`<EVENTS>` is required on every subcommand. Passing `-` reads events from `stdin`. Passing `-` to `--config` reads configuration JSON from `stdin`. `stdin` (`-`) may be read at most once per invocation.

External binary requirements:
- `validate`, `trace`, and `frame --blank` run standalone without external tools.
- `frame --in` and `render --in` invoke `ffprobe` and `ffmpeg`.
- `render --blank` invokes `ffmpeg`.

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
stylus frame [OPTIONS] --at <AT> --out <OUT> <EVENTS>
```

| Flag | Type / Values | Default | Notes |
|---|---|---|---|
| `--at` | `f64` (required) | — | Finite, `>= 0`; evaluated at `at.min(track_duration)` |
| `--out` | `Path` (required) | — | Output PNG path; parent directories created if needed |
| `--in` | `Path` | — | Source video (conflicts with `--blank`) |
| `--blank` | `<WIDTH>x<HEIGHT>` | — | Case-insensitive `x`; positive `u32` dimensions; dark `#141821` canvas with `#222936` `64` px grid (conflicts with `--in`) |
| `--duration` | `f64` | — | With `--blank`: finite, `> 0`; if omitted with `--blank`, uses `max(at + 1.0, 1.0, last_event_t + 0.5)`. Ignored with `--in` |
| `--fps` | `f64` | `60` | Finite, `> 0`; scales per-frame velocity for motion blur |
| Common tuning flags | see below | — | If `--width`/`--height` are omitted, `--coords pixels` falls back to source/blank dimensions |

- Requires exactly one of `--in` or `--blank`.
- With `--in`, extracts video frame at `at.min(duration - 0.001).max(0.0)` (when `duration > 0.002`, else `at`), and sets `track_duration = info.duration.max(at)`.
- Writes PNG to `--out` and prints pretty-printed JSON summary to `stdout`.

### `render`

```text
stylus render [OPTIONS] --out <OUT> <EVENTS>
```

| Flag | Type / Values | Default | Notes |
|---|---|---|---|
| `--out` | `Path` (required) | — | Output video path; parent directories created if needed |
| `--in` | `Path` | — | Source video (conflicts with `--blank`); preserves optional audio stream |
| `--blank` | `<WIDTH>x<HEIGHT>` | — | Case-insensitive `x`; positive `u32` dimensions (conflicts with `--in`) |
| `--duration` | `f64` | — | Required when `--blank` is used; finite, `> 0` |
| `--fps` | `f64` | source fps / `60` | Finite, `> 0`; defaults to probed `avg_frame_rate` (or `r_frame_rate`, fallback `60.0`) for `--in`, or `60.0` for `--blank` |
| Common tuning flags | see below | — | If `--width`/`--height` are omitted, `--coords pixels` falls back to source/blank dimensions |

- Requires exactly one of `--in` or `--blank`.
- Output pixel dimensions are rounded down to even values with a floor of `2`: `dst_w = (src_w & !1).max(2)`, `dst_h = (src_h & !1).max(2)`.
- Codec selection by `--out` extension:
  - `.webm` (case-insensitive): `libvpx-vp9` (`-crf 24 -b:v 0 -pix_fmt yuv420p`, plus `libopus` if `--in` has audio).
  - Other extensions: `libx264` (`-preset medium -crf 18 -pix_fmt yuv420p -movflags +faststart`, plus `aac` if `--in` has audio).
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
- `pixels` (`--coords pixels`): requires positive `(width, height)` from `--width`/`--height` (or fallback to `--in`/`--blank` dimensions in `frame`/`render`). Normalizes `x /= width`, `y /= height`, and `target_box` `{x /= width, y /= height, w /= width, h /= height}`, then requires `0.0 <= x <= 1.0` and `0.0 <= y <= 1.0`.
- All track evaluations (`trace`, `frame`) emit normalized coordinates in `[0.0, 1.0]`.
- **Viewport projection**: When `zoom > 1.0001`, `crop_w = crop_h = 1.0 / zoom` (otherwise `crop_x = 0, crop_y = 0, crop_w = 1, crop_h = 1`). `snap_edges` anchors viewport borders within `[0, 1 - crop_w]` and `[0, 1 - crop_h]`. Screen pixel position of cursor is `((x - crop_x) / crop_w) * dst_w`, `((y - crop_y) / crop_h) * dst_h`.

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

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | Success (including `validate` on valid input) |
| `1` | `validate` only: event validation failed (`t < 0`, non-finite values, out-of-range coordinates, invalid `target_box`, missing `--width`/`--height` for `pixels`, or only one of `--width`/`--height` supplied) |
| `2` | CLI argument parse error; I/O failure; reading `stdin` (`-`) more than once; invalid JSON or unknown fields in events/config; invalid config values; invalid flags (`--duration`, `--fps`, `--at`, `--blank`, unpaired `--width`/`--height` on `trace`/`frame`/`render`, missing/conflicting `--in`/`--blank`, missing `--duration` on `render --blank`); `ffprobe`/`ffmpeg` failure |
