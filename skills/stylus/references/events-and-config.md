# Events, Coordinates, and Configuration

## 1. Event Input Format (`parse_events`)

- **Empty/whitespace input**: returns an empty `Vec<PointerEvent>` (`Ok(Vec::new())`).
- **JSON array**: if trimmed text starts with `[`, parses as `Vec<PointerEvent>`.
- **JSONL**: otherwise iterates `text.lines()`, skipping blank lines, and parses each trimmed line as `PointerEvent` (errors report 1-based line numbers).

## 2. `PointerEvent`, `TargetBox`, and Enums

All event and config structs (`PointerEvent`, `TargetBox`, `StylusConfig`, `MotionConfig`, `CameraConfig`, and `DynamicsDef`) use `#[serde(deny_unknown_fields)]`; unknown keys fail deserialization.

### `PointerEvent` Fields
| Field | Type | Required | Rules / Notes |
| --- | --- | --- | --- |
| `t` | `f64` | Yes | Seconds; finite and `>= 0.0` |
| `x`, `y` | `f64` | Yes | Finite; normalized `[0.0, 1.0]` after scaling |
| `kind` | `PointerKind` | Yes | `snake_case` enum |
| `cursor` | `Option<CursorShape>` | No | Default `None` (inherits previous/drag default) |
| `target_box` | `Option<TargetBox>` | No | `{ x, y, w, h }`; all finite, `w > 0.0 && h > 0.0` |
| `dx`, `dy` | `Option<f64>` | No | If present, must be finite (not scaled in `pixels` mode) |

### `PointerKind` (`snake_case`)
`move`, `down`, `up`, `click`, `right_click`, `double_click`, `drag_start`, `drag_move`, `drag_end`, `scroll`.
- `is_click()`: `click`, `right_click`, `double_click`, `down` (used for click anchoring, ripples, Fitts dwell, near-click dynamics, and auto-zoom clustering).
- `is_press_event()`: `click`, `right_click`, `double_click`, `down`, `drag_start` (used for press-scale squash).

### `CursorShape` (`snake_case`)
`arrow` (default), `hand`, `text`, `crosshair`, `hidden`.

## 3. Coordinate Normalization & Validation (`normalize_and_validate_events`)

- **`CoordSpace::Normalized`** (`--coords normalized`, default): no scaling; `x` and `y` must lie in `[0.0, 1.0]`. `--width`/`--height` positivity is not checked in `Normalized` mode (only unpaired CLI flags error).
- **`CoordSpace::Pixels`** (`--coords pixels`): requires positive `dims = Some((w, h))`. Divides `x` and `target_box.{x, w}` by `w as f64`, and `y` and `target_box.{y, h}` by `h as f64`. `dx` and `dy` are not scaled (finite-checked only).
- After scaling, `norm.x` and `norm.y` must lie in `[0.0, 1.0]` (`target_box` is not bounds-checked against `[0.0, 1.0]`).
- Events are sorted in ascending `t` order via `f64::total_cmp`.

## 4. `StylusConfig` Schema, Defaults, and Validation

Top-level `StylusConfig` (`#[serde(deny_unknown_fields)]`, `#[serde(default)]`) contains `motion: MotionConfig` and `camera: CameraConfig`.
Each `DynamicsDef` (`#[serde(deny_unknown_fields)]`) is `{ frequency: f64, damping: f64, response: f64 }`.

### `MotionConfig` Defaults & Constraints
| Field | Default | Validation Rule |
| --- | --- | --- |
| `synthesize_discrete` | `true` | `bool` |
| `fitts_a` | `0.14` | finite, `>= 0.0` |
| `fitts_b` | `0.11` | finite, `>= 0.0` |
| `min_move_dur` | `0.16` | finite, `>= 0.0` |
| `max_move_dur` | `0.72` | finite, `>= 0.0`, `>= min_move_dur` |
| `arc_ratio` | `0.08` | finite, `>= 0.0` |
| `move_dynamics` | `{4.5, 0.92, 1.15}` | valid `DynamicsDef` |
| `near_click_dynamics` | `{7.5, 1.0, 1.0}` | valid `DynamicsDef` |
| `drag_dynamics` | `{8.5, 1.0, 1.0}` | valid `DynamicsDef` |
| `zero_phase` | `true` | `bool` |
| `click_anchor_window` | `0.18` | finite, `>= 0.0` |
| `press_lead` | `0.06` | finite, `>= 0.0` |
| `press_scale` | `0.82` | finite, `(0.1, 2.0]` |
| `press_dynamics` | `{6.0, 0.65, -0.25}` | valid `DynamicsDef` |
| `tilt_max_deg` | `12.0` | finite, `>= 0.0` |
| `tilt_dynamics` | `{5.0, 0.85, 0.5}` | valid `DynamicsDef` |
| `motion_blur_samples` | `5` | `>= 1` |
| `motion_blur_shutter` | `0.45` | finite, `>= 0.0` |
| `idle_hide_after` | `null` | if `Some`: finite, `>= 0.0` |
| `idle_reveal_lead` | `0.25` | finite, `>= 0.0` |
| `loop_return` | `null` | if `Some`: finite, `>= 0.0` |
| `cursor_scale` | `1.0` | finite, `> 0.0` |
| `ripple_duration` | `0.42` | finite, `>= 0.0` |
| `ripple_enabled` | `true` | `bool` |

### `CameraConfig` Defaults & Constraints
| Field | Default | Validation Rule |
| --- | --- | --- |
| `auto_zoom` | `true` | `bool` |
| `zoom_scale` | `1.85` | finite, `>= 1.0` |
| `zoom_hold` | `1.2` | finite, `>= 0.0` |
| `cluster_gap` | `2.6` | finite, `>= 0.0` |
| `camera_dynamics` | `{1.6, 0.96, 0.15}` | valid `DynamicsDef` |
| `snap_edges` | `0.25` | finite, `>= 0.0` |

`DynamicsDef::is_valid()` requires finite `response` and finite non-negative `frequency` and `damping`.

## 5. CLI Override Precedence (`load_and_apply_config`)

1. Start from `--config <PATH>` JSON (if given) or `StylusConfig::default()`.
2. Apply explicit CLI flags over the config:
   - `--no-synthesize` -> `motion.synthesize_discrete = false`
   - `--no-zero-phase` -> `motion.zero_phase = false`
   - `--no-auto-zoom` -> `camera.auto_zoom = false`
   - `--zoom-scale <V>` -> `camera.zoom_scale = V`
   - `--cursor-scale <V>` -> `motion.cursor_scale = V`
   - `--no-ripple` -> `motion.ripple_enabled = false`
   - `--blur-samples <N>` -> `motion.motion_blur_samples = N`
   - `--idle-hide <V>` -> `motion.idle_hide_after = Some(V)`
   - `--loop-return <V>` -> `motion.loop_return = Some(V)`
3. Run `validate_config(&cfg)` (failures exit `2`).
