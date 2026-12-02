---
name: stylus
description: Headless cursor spring-physics, auto-zoom camera, and frame/video compositor CLI (`stylus`) and `walk-to-stylus` adapter.
---

# stylus

Pipeline: `walk-to-stylus` (optional) -> `stylus validate` -> `stylus trace` / `stylus frame` -> `stylus render`.

## Non-Obvious CLI Contracts

- Stdin `-` is single-use across `<EVENTS>` and `--config`; passing `-` twice exits `2`.
- `validate` exits `1` on unpaired `--width`/`--height` or out-of-bounds/non-finite event values, and `2` on JSON syntax, unknown fields (`deny_unknown_fields`), or missing files; `stdout` is empty on `0`.
- `frame` and `render` require exactly one of `--in <video>`, `--frames <dir>` (top-level `.png` sorted lexicographically), or `--blank <WxH>` (`render --blank` requires `--duration`).
- `--in` ignores `--duration` and uses probed video duration; `render` rounds odd dimensions down to even (`>= 2`) and invokes `ffmpeg -y` (overwrites `--out`).
- `frame --at` accepts comma-separated timestamps: `1` renders full size; `>1` renders a `#0F131A` contact sheet (`--cols` default `4`, `--tile-width` default `320`, 4px pad).
- `drag_origin` is omitted from `PointerFrame` JSON when not dragging; `click_progress` serializes as `null` when inactive.
