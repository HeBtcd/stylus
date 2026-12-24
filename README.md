<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/hero-light.svg">
    <img alt="stylus" src="assets/hero-light.svg" width="880">
  </picture>
</p>

# stylus

Headless Rust CLI and library for pointer trajectory evaluation, camera framing, contact-sheet rendering, and video compositing (`MIT` license, Rust `>= 1.88`, edition 2024).

## Architecture

- `src/pointer.rs` and `src/camera.rs` are strictly decoupled with zero mutual imports; `derive_camera_keyframes` joins them only at the CLI edge.
- Input validation normalizes raw events and camera tracks into strongly-typed IR (`Unit`, `UnitPoint`, `NonNeg`, `PosF64`, `Zoom`, `ValidDims`, `Viewport`).
- Supports continuous `--video` input (exact rational CFR mapping and strict VFR PTS lookup), PNG frame sequences, frame manifests, or blank canvases.
- Uses rational `FrameRate` and a shared `OutputSchedule` across `check`, `trace`, `frame`, and `render`.
- Writes video, reports, and PNG frames atomically and rejects read/write path collisions before touching disk.

## CLI Commands

| Command | Purpose |
| --- | --- |
| `stylus check` | Validate media source, timing, events, and camera framing (`--strict`, `--report`) |
| `stylus trace` | Evaluate analytical pointer/camera trajectories over `--duration` and `--fps` |
| `stylus frame` | Render a contact sheet at `--at-frame <i,j,...>` with `--cols` and `--tile-width` |
| `stylus render` | Composite pointer overlay, camera zoom, and optional audio into `--out` |
| `stylus verify` | Probe and verify rendered video output integrity |

Common options include `--events`, `--camera`, `--coords`, `--width`, `--height`, `--auto-zoom`, `--zoom-scale`, and `--cursor-scale`. `--camera` and `--auto-zoom` are mutually exclusive.

## Capture a Unity Game View

Install [the local package](integrations/unity/package.json) with Unity Package Manager's **Add package from disk**. It targets Unity 2022.3 and Recorder 4.0.3. Keep a single Game View visible at an even resolution in Play Mode, with normal time scale and no other Recorder session. The package runs only in the Editor. Capture is silent and uses the current Game View size.

Call `Stylus.GameViewCapture` from an Editor driver on the main thread across successive updates. Reference `Stylus.Editor` if the driver has an assembly definition.

1. Call `Begin(absoluteTakeDirectory, 30)` with a new directory. Wait for `Ready` before driving the UI.
2. Call `Mark("move", x, y)` on dispatched movement and `Mark("click", x, y)` on release. Coordinates are normalized from the top left. For a Unity screen point use `x = point.x / Screen.width` and `y = 1f - point.y / Screen.height`. The driver supplies these marks, including any `refused` or `double_click` events.
3. Wait for the UI result and at least one more captured frame (`FrameCount`), then call `End()` on a subsequent update. Check each boolean return. On failure or interruption call `Abort()` for the take you started. Pausing, leaving Play Mode or a ten-second frame stall cancels the take.

Recorder can briefly pause simulation at startup and limit capture speed. The adapter uses two internal Recorder callbacks to latch pending marks in LateUpdate and log each frame's timestamp before encoding. After an upgrade, repeat a capture and verify the output. A mark identifies the first sampled frame after dispatch. UI responses can arrive later.

From the repository root, for a take in `take/` with at least one mark, run the following with Python 3.9+, FFmpeg and Stylus on PATH.

```sh
python integrations/unity/Tools~/align.py take
stylus render --video take/video.mp4 --events take/events.jsonl --fps 30 --mute --strict --out demo.mp4
stylus verify demo.mp4
```

The aligner checks frame continuity, decoded timestamps and complete mark coverage before writing a new event file. It rejects timing differences above the larger of one video time-base unit and 1 ms. Run `python -B integrations/unity/Tools~/test_align.py` to test the checks.

## Build & Test

Requires Rust `>= 1.88` and `ffmpeg` / `ffprobe` on `PATH` for video commands and video E2E tests.

```sh
cargo test --locked
cargo clippy --all-targets -- -D warnings
cargo build --release --locked
```
