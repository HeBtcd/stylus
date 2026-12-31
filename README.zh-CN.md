<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/hero-light.svg">
  <img alt="stylus" src="assets/hero-dark.svg" width="100%">
</picture>

# stylus

[English](README.md) / [简体中文](README.zh-CN.md)

无头 Rust 指针轨迹合成器：`smoother_step` 光标、自动缩放镜头与 `tiny-skia`/FFmpeg CLI 及库。

* `check --strict`：按统一时间轴预检（[`model.rs`](src/model.rs)、[`check.rs`](src/check.rs)），报告未采样或裁切区外点击
* `frame --at-frame`：输出关键帧拼图；`render --auto-zoom`：经 `tiny-skia` 合成带 `smoother_step` 光标（支持 `--cursors` 自定义精灵与粘性 `cursor`/`visible` 状态）与点击波纹的 CFR/VFR MP4（[`pointer.rs`](src/pointer.rs)、[`camera.rs`](src/camera.rs)、[`video.rs`](src/video.rs)）
* 输入：`--video`、`--frames`、`--frame-manifest`、`--blank`；`trace` 输出取景轨迹，`verify` 校验成片
* Unity 2022.3 包：[`integrations/unity/package.json`](integrations/unity/package.json)（[`GameViewCapture.cs`](integrations/unity/Editor/GameViewCapture.cs)，支持可选 `cursor`/`visible` 标记），[`align.py`](integrations/unity/Tools~/align.py) 对齐时间戳

## 快速开始

Rust 1.88+（`render`、`verify`、[`tests/e2e.rs`](tests/e2e.rs) 需 `ffmpeg`/`ffprobe`；`align.py` 需 Python 3.9+）：

```sh
cargo build --locked --release
printf '{"t":0.0,"x":0.2,"y":0.5,"kind":"move"}
{"t":0.5,"x":0.6,"y":0.5,"kind":"click"}
' > events.jsonl
cargo run --release --locked -- check --blank 640x480 --duration 1 --fps 30 --events events.jsonl --strict --report report.json
cargo run --release --locked -- frame --blank 640x480 --duration 1 --fps 30 --events events.jsonl --at-frame 12,15,18 --cols 3 --out review.png
```

`python -B integrations/unity/Tools~/test_align.py` · `cargo test --locked` · `cargo clippy --all-targets -- -D warnings` · [`src/main.rs`](src/main.rs) · [`src/lib.rs`](src/lib.rs) · [MIT](LICENSE)
