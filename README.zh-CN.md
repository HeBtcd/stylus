# stylus

[English](README.md) / [简体中文](README.zh-CN.md)

无头 Rust 命令行工具与库，把带时间戳的指针事件和录屏、PNG 序列或空白画布合成为关键帧拼图或镜头跟随视频。

* `check --strict` 按统一输出时间轴（[`model.rs`](src/model.rs)、[`check.rs`](src/check.rs)）做预检，在渲染前抓出漏采或落在裁切区外的点击
* `frame --at-frame` 导出拼图，`render --auto-zoom` 配合 `tiny-skia` 合成带 `smoother_step` 平滑光标、点击波纹与自动缩放镜头的 MP4，兼容恒定与可变帧率（[`pointer.rs`](src/pointer.rs)、[`camera.rs`](src/camera.rs)、[`video.rs`](src/video.rs)）
* 支持 `--video`、`--frames`、`--frame-manifest` 和 `--blank` 四种输入；`trace` 可免编码检查取景轨迹，`verify` 校验成片
* 提供 Unity 2022.3 编辑器包 [`integrations/unity/package.json`](integrations/unity/package.json)（[`GameViewCapture.cs`](integrations/unity/Editor/GameViewCapture.cs)）和时间戳对齐脚本 [`align.py`](integrations/unity/Tools~/align.py)

## 快速开始

需要 Rust 1.88+（`render`、`verify` 与 [`tests/e2e.rs`](tests/e2e.rs) 需 `ffmpeg`/`ffprobe`，Unity 对齐需 Python 3.9+）。空白画布预检和拼图无需 FFmpeg：

```sh
cargo build --locked --release
printf '{"t":0.0,"x":0.2,"y":0.5,"kind":"move"}\n{"t":0.5,"x":0.6,"y":0.5,"kind":"click"}\n' > events.jsonl
cargo run --release --locked -- check --blank 640x480 --duration 1 --fps 30 --events events.jsonl --strict --report report.json
cargo run --release --locked -- frame --blank 640x480 --duration 1 --fps 30 --events events.jsonl --at-frame 12,15,18 --cols 3 --out review.png
```

测试命令：`python -B integrations/unity/Tools~/test_align.py`、`cargo test --locked` 与 `cargo clippy --all-targets -- -D warnings`。入口见 [`src/main.rs`](src/main.rs) 和 [`src/lib.rs`](src/lib.rs)。[MIT](LICENSE)。
