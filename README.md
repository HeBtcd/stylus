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

## Build & Test

Requires Rust `>= 1.88` and `ffmpeg` / `ffprobe` on `PATH` for video commands and video E2E tests.

```sh
cargo test --locked
cargo clippy --all-targets -- -D warnings
cargo build --release --locked
```
