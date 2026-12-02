# stylus

`stylus` is a headless cross-platform Rust CLI and library for deterministic spring-damper cursor trajectory synthesis, auto-zoom camera tracking, PNG contact-sheet inspection, and MP4/WebM video compositing. It is an AI-Agent Screen Studio for CI: raw `unity-editor-simulator` walk JSONL becomes deterministic pointer evidence and reviewable video without a display server.

![stylus compositing deterministic unity-editor-simulator walk frames](assets/stylus-screen-studio.gif) ([MP4](assets/stylus-screen-studio.mp4))

## Host Requirements

- Rust `>= 1.88` (2024 edition); `ffmpeg` and `ffprobe` on `PATH` for video I/O; Node.js `>= 24.0.0` for `adapters/walk-to-stylus`.

## Subcommands

`<EVENTS>` and `--config <FILE>` accept `-` for stdin (at most once per invocation).

| Subcommand | Purpose | Source / Output | Exit Codes |
|---|---|---|---|
| `stylus validate <EVENTS>` | Validate JSON/JSONL schema and `--coords normalized\|pixels` bounds | Empty stdout | `0`, `1` (semantic/dims), `2` (parse/I/O) |
| `stylus trace <EVENTS> --duration <S>` | Emit `PointerFrame` + `CameraFrame` JSONL at `--fps` (`60`) | Stdout JSONL | `0`, `2` |
| `stylus frame <EVENTS> --at <T...> --out <PNG>` | Render full PNG (`1` timestamp) or tile grid (`>1`) | `--in <VIDEO>` \| `--frames <DIR>` \| `--blank <WxH>` | `0`, `2` |
| `stylus render <EVENTS> --out <VIDEO>` | Encode H.264 `.mp4` or VP9 `.webm` (keeps `--in` audio) | `--in <VIDEO>` \| `--frames <DIR>` \| `--blank <WxH>` | `0`, `2` |

Tuning flags (`trace`, `frame`, `render`): `--coords normalized|pixels`, `--width`, `--height`, `--config`, `--no-synthesize`, `--no-zero-phase`, `--no-auto-zoom`, `--zoom-scale`, `--cursor-scale`, `--no-ripple`, `--blur-samples`, `--idle-hide`, `--loop-return`.

## Event Format & Adapter

Accepts JSON array or JSONL of `PointerEvent` (`#[serde(deny_unknown_fields)]`): `t`, `x`, `y`, `kind` (`move|down|up|click|right_click|double_click|drag_start|drag_move|drag_end|scroll`), optional `cursor` (`arrow|hand|text|crosshair|hidden`), `target_box` (`{x,y,w,h}`), `dx`, `dy`. `adapters/walk-to-stylus/bin/walk-to-stylus.mjs` projects `unity-editor-simulator.walk` JSONL ticks to `PointerEvent` JSONL.

## Deterministic Demo Pipeline

`examples/screen-studio/` contains deterministic walk JSONL and PNG frames emitted by the `unity-editor-simulator` headless core harness. The committed GIF and MP4 are real `stylus` renders composited from those frames, not stock media. Regenerate them after `cargo build --release --locked`:

```sh
node scripts/generate-demo.mjs
```

The script projects the walk with `walk-to-stylus`, composites the checked-in frames with `stylus render`, verifies the MP4 with `ffprobe`, and exports the GIF with `ffmpeg`.

## Build & Test

```sh
cargo test
cargo build --release
node --test adapters/walk-to-stylus/test/project.test.mjs scripts/generate-demo.test.mjs
```
