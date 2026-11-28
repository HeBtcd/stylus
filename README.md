<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/hero-light.svg">
    <img alt="stylus, headless cursor spring-physics and camera compositor" src="assets/hero-light.svg" width="880">
  </picture>
</p>

# stylus

`stylus` is a headless Rust CLI and library that turns discrete pointer event logs and raw screen captures into smooth second-order spring-damper cursor trajectories, auto-zoom camera motion, directional motion blur, click ripples, and hardware-agnostic MP4/WebM video output. Built on [`dynamics`](https://github.com/HeBtcd/dynamics) and [`tiny-skia`](https://crates.io/crates/tiny-skia), it ships diagnostic frame grids (`stylus frame --blank` / `--frames` with zero `ffmpeg` dependency) alongside full video compositing (`stylus render`).

<p align="center">
  <img alt="stylus frame grid across 0.0s, 0.45s, 0.95s, and 1.45s showing spring cursor motion, click ripples, and 1.85x auto-zoom" src="assets/demo-grid.png" width="880">
</p>

## Why `stylus`

- **Physical pointer inertia from discrete UI walks**: Synthesizes human-like pointer travel from sparse click/move timestamps (`synthesize_discrete_moves`) with configurable `dynamics` spring-damper curves, `zero_phase` click anchoring, velocity tilt, press squash, and directional motion blur (`--blur-samples`).
- **Auto-zoom camera clustering**: Groups nearby `target_box` / click interactions, clamps zoomed viewports strictly inside frame bounds, and smoothly eases crop rectangles without hard cuts (`--no-auto-zoom`, `--zoom-scale`).
- **Standalone inspection before encoding**: `stylus validate`, `stylus trace`, and `stylus frame --blank <WxH>` / `--frames <dir>` run as a single Rust binary without `ffmpeg`, emitting structured JSON / JSONL trajectories and tiled PNG strips for fast visual checks.

## Quickstart

Validate a normalized pointer log, inspect simulated frames on a `1280x720` grid, and render an MP4 or WebM video:

```sh
stylus validate events.json
stylus trace events.json --duration 1.6 --fps 60 | head -n 1
stylus frame events.json --blank 1280x720 --at 0.0,0.45,0.95,1.45 --cols 4 --tile-width 320 --out demo-grid.png
stylus render events.json --in capture.mp4 --out polished.mp4
```

Sample output from `stylus trace` (first JSONL frame at `t = 0.0`):

```json
{"camera":{"crop_h":1.0,"crop_w":1.0,"crop_x":0.0,"crop_y":0.0,"focus_x":0.67,"focus_y":0.61,"t":0.0,"zoom":1.0},"pointer":{"alpha":1.0,"click_progress":null,"cursor":"arrow","double_click":false,"dragging":false,"press_scale":1.0,"rotation":0.0,"t":0.0,"vx":0.03462482613243001,"vy":0.34505630843947976,"x":0.17926193167661564,"y":0.2583113451061515},"t":0.0}
```

Sample summary from `stylus frame ... --at 0.0,0.45,0.95,1.45`:

```json
{
  "cols": 4,
  "rows": 1,
  "tile_width": 320,
  "tile_height": 180,
  "width": 1300,
  "height": 188,
  "out": "demo-grid.png"
}
```

## CLI Subcommands & External Tools

Any `<EVENTS>` or `--config <FILE>` argument accepts `-` to read from stdin (at most once per invocation).

| Subcommand | Purpose | Required Input Mode | External Binary | Exit Codes |
| :--- | :--- | :--- | :--- | :--- |
| `stylus validate <EVENTS>` | Validate JSON/JSONL syntax, schema (`deny_unknown_fields`), and `--coords normalized\|pixels` bounds | `<EVENTS>` | None | `0`, `1` (semantic), `2` (I/O or parse) |
| `stylus trace <EVENTS> --duration <S>` | Sample `PointerFrame` + `CameraFrame` JSONL at `--fps` (default `60`) | `<EVENTS>` | None | `0`, `2` |
| `stylus frame <EVENTS> --at <T...> --out <PNG>` | Composite a full-size PNG (`1` timestamp) or tiled grid (`>1` timestamps) | `--in <VIDEO>`, `--frames <DIR>`, or `--blank <WxH>` | `ffmpeg` + `ffprobe` for `--in` only | `0`, `2` |
| `stylus render <EVENTS> --out <VIDEO>` | Render `libx264` MP4 (or `libvpx-vp9` `.webm`, preserving audio from `--in`) | `--in <VIDEO>`, `--frames <DIR>`, or `--blank <WxH>` | `ffmpeg` (`ffprobe` for `--in`) | `0`, `2` |

### Common Tuning Flags (`trace`, `frame`, `render`)

CLI flags override values loaded from `--config <JSON|->`:

- `--coords normalized|pixels`, `--width <u32>`, `--height <u32>`
- `--no-synthesize`, `--no-zero-phase`, `--no-auto-zoom`, `--zoom-scale <f64>`, `--cursor-scale <f64>`
- `--no-ripple`, `--blur-samples <usize>`, `--idle-hide <f64>`, `--loop-return <f64>`

## Event Formats, Rust Crate & Adapter

- **Event logs**: Accepted as a JSON array `[...]` or JSONL (`.jsonl`) of `PointerEvent` objects (`t`, `x`, `y`, `kind` in `move|down|up|click|right_click|double_click|drag_start|drag_move|drag_end|scroll`, plus optional `cursor`, `target_box`, `dx`, `dy`).
- **Walk adapter**: [`adapters/walk-to-stylus`](adapters/walk-to-stylus/package.json) converts deterministic UI walk logs into validated `stylus` event streams (`node --test adapters/walk-to-stylus/test/project.test.mjs`).
- **Rust crate (`src/lib.rs`)**: Exports `StylusConfig`, `PointerEvent`, `PointerTrack`, `CameraTrack`, `dynamics::*`, `parse_events`, `normalize_and_validate_events`, `validate_config`, `synthesize_discrete_moves`, `composite_frame`, `compose_frame_grid`, `blank_canvas`, `probe_video`, `extract_video_frame`, and `render_video_stream`.
- **Agent skill & brand assets**: Progressive-disclosure agent instructions live in [`skills/stylus/SKILL.md`](skills/stylus/SKILL.md); monochrome SVGs (`#0B0B0C` / `#F7F7F5`) live in [`assets/`](assets/stylus-mark.svg).

## Install & Build

Requires Rust (2024 edition), plus `ffmpeg` / `ffprobe` on `PATH` when reading or encoding video streams:

```sh
cargo install --git https://github.com/HeBtcd/stylus
# Or build and run the Rust + adapter test suites locally:
cargo build --release
cargo test
node --test adapters/walk-to-stylus/test/project.test.mjs
```

## License

[MIT](LICENSE)
