# stylus

[English](README.md) / [简体中文](README.zh-CN.md)

Headless Rust CLI and library that composites timestamped pointer logs onto recordings, PNG sequences, or blank canvases as review contact sheets or auto-zoomed videos.

* Audits pointer logs (`check --strict`) against the shared output timeline ([`model.rs`](src/model.rs), [`check.rs`](src/check.rs)) to catch dropped or off-crop clicks before rendering
* Renders contact sheets (`frame --at-frame`) or MP4s (`render --auto-zoom`) using `smoother_step` eased cursors, click rings, and `tiny-skia` compositing across CFR and VFR inputs ([`pointer.rs`](src/pointer.rs), [`camera.rs`](src/camera.rs), [`video.rs`](src/video.rs))
* Accepts `--video`, `--frames`, `--frame-manifest`, or `--blank`, plus `trace` to inspect framing without encoding and `verify` to validate output video
* Captures Unity 2022.3 Game Views via [`integrations/unity/package.json`](integrations/unity/package.json) ([`GameViewCapture.cs`](integrations/unity/Editor/GameViewCapture.cs)) and aligns decoded video timestamps in [`align.py`](integrations/unity/Tools~/align.py)

## Getting Started

Requires Rust 1.88+ (`ffmpeg` and `ffprobe` on `PATH` for `render`, `verify`, and [`tests/e2e.rs`](tests/e2e.rs); Python 3.9+ for Unity alignment). Blank-canvas check and contact sheet need no FFmpeg:

```sh
cargo build --locked --release
printf '{"t":0.0,"x":0.2,"y":0.5,"kind":"move"}\n{"t":0.5,"x":0.6,"y":0.5,"kind":"click"}\n' > events.jsonl
cargo run --release --locked -- check --blank 640x480 --duration 1 --fps 30 --events events.jsonl --strict --report report.json
cargo run --release --locked -- frame --blank 640x480 --duration 1 --fps 30 --events events.jsonl --at-frame 12,15,18 --cols 3 --out review.png
```

Tests: `python -B integrations/unity/Tools~/test_align.py`, `cargo test --locked`, and `cargo clippy --all-targets -- -D warnings`. Entrypoints: [`src/main.rs`](src/main.rs) and [`src/lib.rs`](src/lib.rs). [MIT](LICENSE).
