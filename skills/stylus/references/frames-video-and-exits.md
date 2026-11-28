# Frame Compositing, Video I/O, Output Schemas, Exit Codes, and Rust API

## 1. Pixel Compositing (`render.rs`)

- **`blank_canvas(w, h)`**: RGBA (`A=255`) `#141821` `(20, 24, 33)` with 64px grid lines (`x % 64 == 0 || y % 64 == 0`) in `#222936` `(34, 41, 54)`.
- **`crop_and_scale_rgba`**: returns zeroed `dst_w * dst_h * 4` buffer when any dimension is `0` or `src.len() < src_w * src_h * 4`. Uses direct copy with `A=255` when `src_w == dst_w && src_h == dst_h && crop == (0, 0, 1, 1)` (`1e-9` tolerance); otherwise bilinear interpolation sampling pixel centers `ny = crop_y + ((dy + 0.5) / dst_h) * crop_h`, `sy = (ny * src_h - 0.5).clamp(0.0, src_h - 1)` with `A=255`.
- **`composite_frame`**:
  - Skips all pointer drawing if `pointer` is `None` or `pf.alpha <= 0.005`.
  - Screen coords: `vx_px = ((pf.x - crop_x) / crop_w) * dst_w`, `vy_px = ((pf.y - crop_y) / crop_h) * dst_h`.
  - Scale: `base_scale = (dst_w.min(dst_h).max(1) as f64 / 1080.0).max(0.5) * motion.cursor_scale`.
  - **Layer order**:
    1. **Drag feedback** (`pf.dragging`): dashed blue line from `drag_origin` to cursor (when `dist > 4.0`), origin dot (`4.5 * base_scale`), and cursor halo (`12.0 * base_scale`).
    2. **Click ripple** (`pf.click_progress`): blue ring `radius = (8.0 + 34.0 * (1.0 - (1.0 - p)^3)) * base_scale`; if `pf.double_click && p > 0.18`, draws second ring with `p2 = (p - 0.18) / 0.82`.
    3. **Motion blur + Cursor** (`pf.cursor != Hidden`): `total_scale = base_scale * pf.press_scale`, `rot_deg = pf.rotation.to_degrees()`. Per-frame pixel velocity: `dvx_px = (pf.vx / crop_w) * dst_w / fps.max(1.0)`, `dvy_px = (pf.vy / crop_h) * dst_h / fps.max(1.0)`, `speed_px = dvx_px.hypot(dvy_px)`. When `motion_blur_samples > 1 && speed_px > 2.5 && motion_blur_shutter > 0.0`, renders trailing ghosts `k in (1..n).rev()` offset by `(-dvx_px, -dvy_px) * shutter * (k / n)` at alpha `pf.alpha * (1 - k / n) * 0.35`, then the main cursor.
  - **Cursor geometry**: `Arrow` & `Hand` draw drop shadow (`+1.5*scale, +2.2*scale`), `#12141A` fill, and `2.2` white stroke; `Text` & `Crosshair` draw `4.0` white halo and `1.8` `#12141A` core.

## 2. Output Schemas (`validate`, `trace`, `frame`, `render`)

### `PointerFrame` JSON Schema
- `t`, `x`, `y`, `vx`, `vy`: `f64`
- `rotation`: `f64` (**radians**)
- `press_scale`, `alpha`: `f64`
- `cursor`: `"arrow" | "hand" | "text" | "crosshair" | "hidden"`
- `click_progress`: `f64 | null` (always serialized as `null` when inactive)
- `double_click`, `dragging`: `bool`
- `drag_origin`: `[f64, f64]` (**key omitted** via `skip_serializing_if = "Option::is_none"` when `None`)

### `CameraFrame` JSON Schema
- `t`, `zoom`, `focus_x`, `focus_y`, `crop_x`, `crop_y`, `crop_w`, `crop_h`: `f64`

### `validate` Output
- Exit `0`: `stdout` is **completely empty**.
- Exit `1` or `2`: prints `stylus: <reason>` lines to `stderr` (`--width`/`--height` unpaired check happens after `parse_events`).

### `trace`
- Requires `--duration` finite `>= 0.0` and `--fps` finite `> 0.0`.
- Evaluates `t = idx / fps` while `t <= duration + 1e-9` (clamped `tc = t.min(duration)`; breaks after `t = 0.0` when `duration == 0.0`).
- Prints one compact JSON line per sample: `{"t": <f64>, "pointer": <PointerFrame|null>, "camera": <CameraFrame>}`.

### `frame`
- Constraints: `--at` non-empty, finite, `>= 0.0`; `--fps` finite `> 0.0`; `--step-duration` finite `> 0.0`; `--blank <WIDTH>x<HEIGHT>` (`x`/`X` separator, positive `u32` dims); if `at.len() > 1`, `--cols >= 1` and `--tile-width >= 16`.
- Source duration & sampling:
  - `--in <video>`: **silently ignores `--duration`**; seeks `req_t.min(info.duration - 0.001).max(0.0)` when `info.duration > 0.002`; `track_duration = info.duration.max(max_at)`.
  - `--frames <dir>`: does **not** validate `--duration` positivity; `src_duration = duration.unwrap_or(paths.len() as f64 * step_duration).max(max_at)`; frame index `((req_t / step_duration).floor().max(0.0) as usize).min(paths.len() - 1)`.
  - `--blank <WxH>`: if `--duration <D>` is passed (must be finite `> 0.0`), **`track_duration = D`** directly (no `.max(max_at)` or `last_event_t + 0.5`; `--at` timestamps clamp to `tc = req_t.min(D)`); if omitted, `track_duration = ((max_at + 1.0).max(1.0)).max(last_event_t + 0.5)`.
- **Single `--at`**: renders at `(src_w, src_h)`, writes `--out` PNG (creating parent dirs), prints pretty JSON `{ t, out, width, height, pointer, camera }`.
- **Multi `--at` (`compose_frame_grid`)**: returns `None` on empty slices or zero `cols`/`tile_w`/`tile_h`. Computes `tile_w = tile_width`, `tile_h = ((tile_w as f64 * src_h as f64 / src_w as f64).round() as u32).max(16)`, `pad = 4`, `actual_cols = cols.min(tiles.len()).max(1)`, `rows = tiles.len().div_ceil(actual_cols)`, `grid_w = actual_cols * tile_w + (actual_cols + 1) * 4`, `grid_h = rows * tile_h + (rows + 1) * 4`. Tile `(c, r)` sits at `ox = 4 + c * (tile_w + 4)`, `oy = 4 + r * (tile_h + 4)` on `#0F131A` with 1px `#465268` border around active tiles (unused cells stay plain `#0F131A` with no border). Prints pretty JSON `{ width, height, cols, rows, tile_width, tile_height, out, frames: [{ index, t, pointer, camera }, ...] }`.

## 3. Video Probing, Sequence Loading, and `render` (`video.rs`)

- **`collect_frame_sequence(dir)`**: non-recursive top-level scan (`p.is_file()`) for `.png` files (case-insensitive), sorts lexicographically, errors if empty or if first PNG fails to decode; `load_png_rgba` errors if any frame differs from `(w, h)`.
- **`probe_video(path)`**: runs `ffprobe -v error -select_streams v:0 -show_entries stream=width,height,r_frame_rate,avg_frame_rate,duration -show_entries format=duration -of json`. Errors if no video stream or `width == 0`/`height == 0`. `fps` prefers `avg_frame_rate`, then `r_frame_rate`, fallback `60.0`; `duration` prefers `stream.duration`, then `format.duration`, fallback `0.0`.
- **`render` source defaults**:
  - `--in`: **silently ignores `--duration`**; uses probed `(w, h, fps, duration)`.
  - `--frames`: `src_fps = 60.0`; `duration` defaults to `paths.len() as f64 * step_duration` (must be finite `> 0.0`).
  - `--blank <WxH>`: **requires** `--duration` (finite `> 0.0`); `src_fps = 60.0`.
- **`render_video_stream`**:
  - Rounds odd dimensions down to even, floored at `2`: `dst_w = (src_w & !1).max(2)`, `dst_h = (src_h & !1).max(2)`.
  - Uses `fps = fps_override.unwrap_or(src_fps)` (`-vf fps={fps:.6}` on `--in` decode) and invokes `ffmpeg -y` (silently overwrites existing `--out`).
  - Frame count for `--frames` and `--blank`: `(duration * fps).round().max(1.0) as usize`.
  - **Codec selection** by `--out` extension (case-insensitive): `.webm` uses `libvpx-vp9 -crf 24 -b:v 0 -pix_fmt yuv420p` (`+ libopus`); all others use `libx264 -preset medium -crf 18 -pix_fmt yuv420p -movflags +faststart` (`+ aac`).
  - **Audio**: only `--in` (`VideoSource::Video`) passes audio via `-map 0:v:0 -map 1:a? -shortest`. Decoder truncation, EOF mid-frame, or non-zero `ffmpeg` status fail with exit `2`.
  - Prints pretty `RenderSummary` JSON: `{ width, height, fps, frames, duration, out }` (`duration = frames_written / fps` if `> 0`).

## 4. Exact CLI Exit Codes (`main.rs`)

| Exit Code | Trigger |
| --- | --- |
| `0` | Success across all subcommands |
| `1` | `validate` only: unpaired `--width`/`--height` OR `normalize_and_validate_events` bounds/finiteness error |
| `2` | `clap` CLI parse error OR any `Err` from `run()` (`validate` `parse_events` JSON/JSONL error, duplicate `-` stdin, invalid flags/dimensions/config/events, I/O errors, missing/failing/truncated `ffmpeg`/`ffprobe`) |

## 5. Rust Library Exports (`src/lib.rs`)

- **Modules**: `pub mod camera, model, render, synthesize, track, video;` + `pub use dynamics;`
- **Re-exports**: `CameraFrame`, `CameraTrack`, `place_viewport`, `DynamicsDef`, `DynamicsPrecision`, `DynamicsState`, `kick`, `step`, `try_stop`, `CameraConfig`, `CoordSpace`, `CursorShape`, `MotionConfig`, `PointerEvent`, `PointerKind`, `StylusConfig`, `TargetBox`, `normalize_and_validate_events`, `parse_events`, `validate_config`, `blank_canvas`, `compose_frame_grid`, `composite_frame`, `crop_and_scale_rgba`, `synthesize_discrete_moves`, `PointerFrame`, `PointerTrack`, `RenderSummary`, `VideoInfo`, `VideoSource`, `collect_frame_sequence`, `extract_video_frame`, `load_png_rgba`, `probe_video`, `render_video_stream`.
