---
name: stylus
description: CLI and Rust library for deterministic pointer synthesis, spring-damper cursor physics, auto-zoom camera tracks, frame inspection, and video compositing. Use when validating pointer event logs, inspecting trace/frame output, rendering cursor-animated video from MP4/PNG sequences/blank canvases, authoring StylusConfig JSON, or integrating the stylus Rust library.
---

# Stylus Workflow & CLI

Follow the deterministic pipeline order: **validate -> trace / frame -> render**.

## Subcommands

| Command | Purpose | Required Inputs | Key Flags & Notes |
| --- | --- | --- | --- |
| `validate` | Check event JSON/JSONL & bounds | `<EVENTS>` | `--coords` (`normalized`), `--width`, `--height` (empty stdout on pass) |
| `trace` | Emit JSONL pointer + camera samples | `<EVENTS>`, `--duration` | `--fps` (`60`), tuning |
| `frame` | Composite PNG or contact-sheet grid | `<EVENTS>`, `--at <T,...>`, `--out`, 1 source | `--in` \| `--frames` \| `--blank <WxH>`, `--cols` (`4`), `--tile-width` (`320`), `--fps` (`60`), `--step-duration` (`0.5`), `--duration`, tuning |
| `render` | Encode composited video stream | `<EVENTS>`, `--out`, 1 source | `--in` \| `--frames` \| `--blank <WxH>` (needs `--duration`), `--fps` (probed / `60`), `--step-duration` (`0.5`), `--duration`, tuning |

## Universal Input & Environment Rules

- **Stdin `-` single-use**: `InputReader` permits `-` at most once per invocation across `<EVENTS>` and `--config`; passing `-` for both fails with exit code `2`.
- **Source mutual exclusivity**: `frame` and `render` require **exactly one** of `--in <video>`, `--frames <dir>`, or `--blank <WxH>` (`<WIDTH>x<HEIGHT>`, `x`/`X`).
- **Coordinate dimensions**: `--width` and `--height` must be passed together when specified (`validate` exits `1` on unpaired flag even with `--coords normalized`; other subcommands exit `2`). `validate` and `trace` require both for `--coords pixels`, while `frame` and `render` fall back to source dimensions.
- **External binaries**: `probe_video`, `extract_video_frame`, and `render_video_stream` require `ffprobe` and `ffmpeg` on `PATH` for `--in` video inputs and `render` encoding.
- **Common tuning flags** (`trace`, `frame`, `render`): `--coords`, `--width`, `--height`, `--config`, `--no-synthesize`, `--no-zero-phase`, `--no-auto-zoom`, `--zoom-scale`, `--cursor-scale`, `--no-ripple`, `--blur-samples`, `--idle-hide`, `--loop-return`.

## Reference Routing

- Read [events-and-config.md](references/events-and-config.md) when constructing or validating `PointerEvent` JSON/JSONL, `TargetBox`, `CoordSpace`, `StylusConfig` JSON, or `CommonTuningArgs` precedence.
- Read [physics-and-camera.md](references/physics-and-camera.md) when tuning or debugging Fitts move synthesis, `PointerTrack` spring-damper physics, `zero_phase`, click anchoring, idle fade, drag spans, or `CameraTrack` auto-zoom clustering and `place_viewport`.
- Read [frames-video-and-exits.md](references/frames-video-and-exits.md) when inspecting `validate`/`trace`/`frame`/`render` output schemas (`PointerFrame`, `CameraFrame`, `RenderSummary`), cursor/ripple/blur compositing, multi-`--at` tile grids, `ffmpeg` codecs/even dimensions, exit codes (`0`/`1`/`2`), or Rust `stylus` library exports.
