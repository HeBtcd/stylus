# stylus

```sh
cargo test --locked
cargo clippy --all-targets -- -D warnings
cargo build --release --locked
```

- Requires Rust >= 1.88 (edition 2024) and `ffmpeg`/`ffprobe` on `PATH`.
- `pointer.rs` and `camera.rs` are strictly decoupled; zero imports between them.
- `src/*.rs` must contain zero comments and zero wild magic numbers outside `model.rs` parameter headers and `render.rs` style constants.
