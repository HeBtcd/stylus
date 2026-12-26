# stylus

[English](README.md) / [简体中文](README.zh-CN.md)

Turn a recording and timestamped pointer events into a contact sheet or a video with click markers and a following camera. A reviewer can inspect the few frames around a failed action. The preflight report also tells you when the action fell between samples or outside the crop.

## Make a contact sheet

Build the Rust CLI and library with Rust 1.88 or later. Run the examples from the repository root. The blank canvas example works without a recording or FFmpeg.

```sh
cargo build --locked --release
```

Save these two lines as `events.jsonl`. Time is in seconds. By default, `(0, 0)` is the top left and `(1, 1)` the bottom right.

```jsonl
{"t":0.0,"x":0.2,"y":0.5,"kind":"move"}
{"t":0.5,"x":0.6,"y":0.5,"kind":"click"}
```

```sh
cargo run --release --locked -- check --blank 640x480 --duration 1 --fps 30 --events events.jsonl --strict --report report.json
cargo run --release --locked -- frame --blank 640x480 --duration 1 --fps 30 --events events.jsonl --at-frame 12,15,18 --cols 3 --out review.png
```

Open `review.png`. At 30 fps the middle tile is frame 15, the click at 0.5 s. Check `report.json` for the event audit. With `--strict`, a missed or fully clipped click fails the check. A visible click proves only where the driver acted. Check the application response separately.

## Review a recording

Put `target/release`, `ffmpeg` and `ffprobe` on `PATH`. Use events from the same take as the video.

```sh
stylus render --video take/video.mp4 --events take/events.jsonl --fps 30 --auto-zoom --mute --strict --out demo.mp4
stylus verify demo.mp4
```

- [The CLI](src/main.rs) accepts one source at a time. Choose `--video`, `--frames` for a PNG sequence, `--frame-manifest` for timed images, or `--blank`. Omit `--mute` to keep supported source audio.
- Use `stylus trace --events events.jsonl --duration 1 --fps 30 --auto-zoom` to inspect [pointer positions](src/pointer.rs) and [camera framing](src/camera.rs) without encoding. Choose either `--camera` for a supplied track or `--auto-zoom`. `--cursor-scale` adjusts the pointer independently.
- [Preflight](src/check.rs), the contact sheet and the renderer share an [output timeline](src/model.rs). [Video sampling](src/video.rs) uses the frame rate for constant-rate inputs and presentation timestamps for variable-rate inputs.

## Capture a Unity Game View

Use **Add package from disk** in Unity Package Manager to select the [package manifest](integrations/unity/package.json). The Editor adapter targets Unity 2022.3 and Recorder 4.0.3. Keep a single Game View visible in Play Mode, with even pixel dimensions, normal time scale and no other Recorder session. Capture is silent.

Call [Stylus.GameViewCapture](integrations/unity/Editor/GameViewCapture.cs) on the Editor main thread across successive updates. Reference `Stylus.Editor` if your driver uses an assembly definition.

1. Call `Begin(absoluteTakeDirectory, 30)` with a new directory. Wait for `Ready` before interacting.
2. The driver supplies `Mark("move", x, y)` for movement and `Mark("click", x, y)` on release. It can also mark `refused` and `double_click`. Convert a Unity screen point with `x = point.x / Screen.width` and `y = 1f - point.y / Screen.height`.
3. Wait for the UI response and another captured frame (`FrameCount`). Call `End()` on a later update. Check the Boolean returns and use `Abort()` on failure. Pausing, leaving Play Mode or a ten-second frame stall cancels capture.

For a take with at least one mark, run `python integrations/unity/Tools~/align.py take` with Python 3.9+ and FFmpeg before the render command above. The [aligner](integrations/unity/Tools~/align.py) checks frame continuity, mark coverage and decoded timestamps before writing `events.jsonl`. The tolerance is the larger of 1 ms and one video time-base unit. A mark attaches to the first sampled frame following the action. Repeat the capture check after upgrading Recorder because the adapter uses internal callbacks.

## Tests

Video [end-to-end tests](tests/e2e.rs) need FFmpeg and ffprobe. Run the Python alignment tests independently.

```sh
python -B integrations/unity/Tools~/test_align.py
cargo test --locked
cargo clippy --all-targets -- -D warnings
```

[MIT](LICENSE)
