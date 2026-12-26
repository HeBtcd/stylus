# stylus

[English](README.md) / [简体中文](README.zh-CN.md)

把录屏和带时间戳的指针事件合成为关键帧拼图或带点击标记、镜头跟随的回放视频。开发和 QA 可以直接查看操作失败前后的几帧。预检报告会指出哪些操作没有被采到，哪些落在取景范围外。

## 生成关键帧拼图

使用 Rust 1.88 或更高版本在仓库根目录构建命令行工具和库。下例使用空白画布，无需录屏或 FFmpeg。

```sh
cargo build --locked --release
```

将下面两行保存为 `events.jsonl`。时间单位为秒，默认使用归一化坐标，左上角为 `(0, 0)`，右下角为 `(1, 1)`。

```jsonl
{"t":0.0,"x":0.2,"y":0.5,"kind":"move"}
{"t":0.5,"x":0.6,"y":0.5,"kind":"click"}
```

```sh
cargo run --release --locked -- check --blank 640x480 --duration 1 --fps 30 --events events.jsonl --strict --report report.json
cargo run --release --locked -- frame --blank 640x480 --duration 1 --fps 30 --events events.jsonl --at-frame 12,15,18 --cols 3 --out review.png
```

打开 `review.png`。按每秒 30 帧计算，中间一格正好是第 15 帧，对应 0.5 秒时的点击。`report.json` 记录每个事件的检查结果。启用 `--strict` 后，漏采或完全落在画面外的点击会使检查失败。点击标记只显示操作位置，应用是否响应还需查看后续画面。

## 查看录屏

将 `target/release`、`ffmpeg` 和 `ffprobe` 所在目录加入 `PATH`。事件和视频需来自同一次录制。

```sh
stylus render --video take/video.mp4 --events take/events.jsonl --fps 30 --auto-zoom --mute --strict --out demo.mp4
stylus verify demo.mp4
```

- [命令行入口](src/main.rs)一次接受一种输入。可选 `--video` 视频、`--frames` PNG 序列、`--frame-manifest` 带时间戳的图片清单或 `--blank` 空白画布。去掉 `--mute` 可保留受支持的源音频。
- 使用 `stylus trace --events events.jsonl --duration 1 --fps 30 --auto-zoom` 检查[指针位置](src/pointer.rs)和[镜头取景](src/camera.rs)，无需编码视频。`--camera` 指定镜头轨迹，和 `--auto-zoom` 二选一。`--cursor-scale` 单独控制光标尺寸。
- [预检](src/check.rs)、拼图和视频合成共用同一条[输出时间轴](src/model.rs)。[视频采样](src/video.rs)对恒定帧率按帧率换算，对可变帧率按显示时间戳查找。

## 录制 Unity Game View

在 Unity Package Manager 中通过 **Add package from disk** 选择[包清单](integrations/unity/package.json)。编辑器适配器面向 Unity 2022.3 和 Recorder 4.0.3。进入 Play Mode 后只保留一个可见的 Game View，宽高均为偶数像素，时间倍率正常，关闭其他 Recorder 会话。录制不含音频。

在编辑器主线程的多次更新中调用 [Stylus.GameViewCapture](integrations/unity/Editor/GameViewCapture.cs)。驱动脚本使用程序集定义时需引用 `Stylus.Editor`。

1. 用新目录的绝对路径调用 `Begin(absoluteTakeDirectory, 30)`，等 `Ready` 为真再操作。
2. 驱动脚本移动指针时调用 `Mark("move", x, y)`，松开时调用 `Mark("click", x, y)`。也可以标记 `refused` 和 `double_click`。Unity 屏幕坐标按 `x = point.x / Screen.width` 和 `y = 1f - point.y / Screen.height` 转换。
3. 等界面响应且 `FrameCount` 再增加一帧，随后调用 `End()`。检查各次调用的布尔返回值，失败时调用 `Abort()`。暂停、退出 Play Mode 或连续十秒没有新帧都会取消录制。

至少标记一次操作后，使用 Python 3.9 以上版本和 FFmpeg 执行 `python integrations/unity/Tools~/align.py take`，再运行上面的渲染命令。[对齐脚本](integrations/unity/Tools~/align.py)检查帧连续性、标记覆盖率和解码时间戳，通过后写入 `events.jsonl`。时间误差上限取 1 毫秒与一个视频时基单位中的较大值。标记对应操作后的首个采样帧。适配器依赖 Recorder 内部回调，升级后需重新验证录制。

## 测试

视频[端到端测试](tests/e2e.rs)需要 FFmpeg 和 ffprobe。Python 时间轴对齐测试可单独运行。

```sh
python -B integrations/unity/Tools~/test_align.py
cargo test --locked
cargo clippy --all-targets -- -D warnings
```

[MIT](LICENSE)
