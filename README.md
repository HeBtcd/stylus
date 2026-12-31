<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/hero-light.svg">
  <img alt="stylus" src="assets/hero-dark.svg" width="100%">
</picture>

# stylus

[English](README.md) / [简体中文](README.zh-CN.md)

Headless Rust pointer-log compositor, `smoother_step` trajectory renderer, auto-zoom camera, and `tiny-skia`/FFmpeg CLI and library.

* `check --strict`: timeline pre-check ([`model.rs`](src/model.rs), [`check.rs`](src/check.rs)) reporting unsampled or out-of-crop clicks
* `frame --at-frame`: contact-sheet PNG output; `render --auto-zoom`: CFR/VFR MP4 with `smoother_step` cursor, optional `--cursors` sprites and sticky `cursor`/`visible` states, click rings, and `tiny-skia` compositing ([`pointer.rs`](src/pointer.rs), [`camera.rs`](src/camera.rs), [`video.rs`](src/video.rs))
* Inputs: `--video`, `--frames`, `--frame-manifest`, `--blank`; `trace` framing dump; `verify` output probe
* Unity 2022.3 package: [`integrations/unity/package.json`](integrations/unity/package.json) ([`GameViewCapture.cs`](integrations/unity/Editor/GameViewCapture.cs) with optional `cursor`/`visible` marks), timestamp alignment in [`align.py`](integrations/unity/Tools~/align.py)

## Getting Started

Rust 1.88+ (`ffmpeg`/`ffprobe` on `PATH` for `render`, `verify`, [`tests/e2e.rs`](tests/e2e.rs); Python 3.9+ for `align.py`):

```sh
cargo build --locked --release
printf '{"t":0.0,"x":0.2,"y":0.5,"kind":"move"}
{"t":0.5,"x":0.6,"y":0.5,"kind":"click"}
' > events.jsonl
cargo run --release --locked -- check --blank 640x480 --duration 1 --fps 30 --events events.jsonl --strict --report report.json
cargo run --release --locked -- frame --blank 640x480 --duration 1 --fps 30 --events events.jsonl --at-frame 12,15,18 --cols 3 --out review.png
```

`python -B integrations/unity/Tools~/test_align.py` · `cargo test --locked` · `cargo clippy --all-targets -- -D warnings` · [`src/main.rs`](src/main.rs) · [`src/lib.rs`](src/lib.rs) · [MIT](LICENSE)
