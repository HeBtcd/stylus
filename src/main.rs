use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use serde_json::json;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use stylus::{
    CameraTrack, CoordSpace, PointerEvent, PointerTrack, StylusConfig, VideoSource, blank_canvas,
    collect_frame_sequence, compose_frame_grid, composite_frame, extract_video_frame,
    load_png_rgba, normalize_and_validate_events, parse_events, probe_video, render_video_stream,
    validate_config,
};

#[derive(Parser)]
#[command(name = "stylus")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args)]
struct CommonTuningArgs {
    #[arg(long, value_enum, default_value_t = CoordSpace::Normalized)]
    coords: CoordSpace,
    #[arg(long)]
    width: Option<u32>,
    #[arg(long)]
    height: Option<u32>,
    #[arg(long)]
    no_synthesize: bool,
    #[arg(long)]
    no_zero_phase: bool,
    #[arg(long)]
    no_auto_zoom: bool,
    #[arg(long, allow_negative_numbers = true)]
    zoom_scale: Option<f64>,
    #[arg(long, allow_negative_numbers = true)]
    cursor_scale: Option<f64>,
    #[arg(long)]
    no_ripple: bool,
    #[arg(long)]
    blur_samples: Option<usize>,
    #[arg(long, allow_negative_numbers = true)]
    idle_hide: Option<f64>,
    #[arg(long, allow_negative_numbers = true)]
    loop_return: Option<f64>,
    #[arg(long)]
    config: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    Validate {
        events: PathBuf,
        #[arg(long, value_enum, default_value_t = CoordSpace::Normalized)]
        coords: CoordSpace,
        #[arg(long)]
        width: Option<u32>,
        #[arg(long)]
        height: Option<u32>,
    },
    Trace {
        events: PathBuf,
        #[arg(long, allow_negative_numbers = true)]
        duration: f64,
        #[arg(long, default_value_t = 60.0, allow_negative_numbers = true)]
        fps: f64,
        #[command(flatten)]
        tuning: CommonTuningArgs,
    },
    Frame {
        events: PathBuf,
        #[arg(
            long,
            value_delimiter = ',',
            num_args = 1..,
            required = true,
            allow_negative_numbers = true
        )]
        at: Vec<f64>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long = "in", conflicts_with_all = ["blank", "frames"])]
        input_video: Option<PathBuf>,
        #[arg(long, conflicts_with = "frames")]
        blank: Option<String>,
        #[arg(long)]
        frames: Option<PathBuf>,
        #[arg(long, default_value_t = 0.5, allow_negative_numbers = true)]
        step_duration: f64,
        #[arg(long, allow_negative_numbers = true)]
        duration: Option<f64>,
        #[arg(long, default_value_t = 60.0, allow_negative_numbers = true)]
        fps: f64,
        #[arg(long, default_value_t = 4)]
        cols: u32,
        #[arg(long, default_value_t = 320)]
        tile_width: u32,
        #[command(flatten)]
        tuning: CommonTuningArgs,
    },
    Render {
        events: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long = "in", conflicts_with_all = ["blank", "frames"])]
        input_video: Option<PathBuf>,
        #[arg(long, conflicts_with = "frames")]
        blank: Option<String>,
        #[arg(long)]
        frames: Option<PathBuf>,
        #[arg(long, default_value_t = 0.5, allow_negative_numbers = true)]
        step_duration: f64,
        #[arg(long, allow_negative_numbers = true)]
        duration: Option<f64>,
        #[arg(long, allow_negative_numbers = true)]
        fps: Option<f64>,
        #[command(flatten)]
        tuning: CommonTuningArgs,
    },
}

struct InputReader {
    stdin_used: bool,
}

impl InputReader {
    fn new() -> Self {
        Self { stdin_used: false }
    }

    fn read_text(&mut self, path: &Path) -> Result<String> {
        if path == Path::new("-") {
            if self.stdin_used {
                bail!("stdin `-` cannot be read more than once in a single invocation");
            }
            self.stdin_used = true;
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf).context("read stdin")?;
            Ok(buf)
        } else {
            fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
        }
    }
}

fn parse_dimensions(raw: &str) -> Result<(u32, u32)> {
    let parts: Vec<&str> = raw.split(['x', 'X']).collect();
    if parts.len() != 2 {
        bail!("invalid dimensions `{raw}`; expected <WIDTH>x<HEIGHT>");
    }
    let w = parts[0]
        .parse::<u32>()
        .with_context(|| format!("invalid width in `{raw}`"))?;
    let h = parts[1]
        .parse::<u32>()
        .with_context(|| format!("invalid height in `{raw}`"))?;
    if w == 0 || h == 0 {
        bail!("dimensions `{raw}` must be positive");
    }
    Ok((w, h))
}

fn load_and_apply_config(
    reader: &mut InputReader,
    tuning: &CommonTuningArgs,
) -> Result<StylusConfig> {
    let mut cfg = if let Some(path) = &tuning.config {
        let raw = reader.read_text(path)?;
        serde_json::from_str::<StylusConfig>(&raw)
            .with_context(|| format!("parse config {}", path.display()))?
    } else {
        StylusConfig::default()
    };

    if tuning.no_synthesize {
        cfg.motion.synthesize_discrete = false;
    }
    if tuning.no_zero_phase {
        cfg.motion.zero_phase = false;
    }
    if tuning.no_auto_zoom {
        cfg.camera.auto_zoom = false;
    }
    if let Some(z) = tuning.zoom_scale {
        cfg.camera.zoom_scale = z;
    }
    if let Some(cs) = tuning.cursor_scale {
        cfg.motion.cursor_scale = cs;
    }
    if tuning.no_ripple {
        cfg.motion.ripple_enabled = false;
    }
    if let Some(bs) = tuning.blur_samples {
        cfg.motion.motion_blur_samples = bs;
    }
    if let Some(ih) = tuning.idle_hide {
        cfg.motion.idle_hide_after = Some(ih);
    }
    if let Some(lr) = tuning.loop_return {
        cfg.motion.loop_return = Some(lr);
    }

    if let Err(errs) = validate_config(&cfg) {
        bail!("invalid configuration: {}", errs.join("; "));
    }

    Ok(cfg)
}

fn resolve_dims(
    width: Option<u32>,
    height: Option<u32>,
    fallback: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    match (width, height) {
        (Some(w), Some(h)) => Some((w, h)),
        (None, None) => fallback,
        _ => None,
    }
}

fn read_and_prepare_events(
    reader: &mut InputReader,
    path: &Path,
    coords: CoordSpace,
    dims: Option<(u32, u32)>,
) -> Result<Vec<PointerEvent>> {
    let text = reader.read_text(path)?;
    let parsed = parse_events(&text).map_err(|e| anyhow::anyhow!("parse events: {e}"))?;
    normalize_and_validate_events(&parsed, coords, dims)
        .map_err(|errs| anyhow::anyhow!("invalid events: {}", errs.join("; ")))
}

fn run(cli: Cli) -> Result<u8> {
    let mut reader = InputReader::new();
    match cli.cmd {
        Cmd::Validate {
            events,
            coords,
            width,
            height,
        } => {
            let text = reader.read_text(&events)?;
            let parsed = parse_events(&text).map_err(|e| anyhow::anyhow!("parse events: {e}"))?;
            let dims = resolve_dims(width, height, None);
            if matches!((width, height), (Some(_), None) | (None, Some(_))) {
                eprintln!("stylus: --width and --height must both be provided");
                return Ok(1);
            }
            match normalize_and_validate_events(&parsed, coords, dims) {
                Ok(_) => Ok(0),
                Err(errs) => {
                    for e in errs {
                        eprintln!("stylus: {e}");
                    }
                    Ok(1)
                }
            }
        }
        Cmd::Trace {
            events,
            duration,
            fps,
            tuning,
        } => {
            if !duration.is_finite() || duration < 0.0 {
                bail!("--duration must be finite and >= 0");
            }
            if !fps.is_finite() || fps <= 0.0 {
                bail!("--fps must be finite and > 0");
            }
            if matches!(
                (tuning.width, tuning.height),
                (Some(_), None) | (None, Some(_))
            ) {
                bail!("--width and --height must both be provided");
            }
            let cfg = load_and_apply_config(&mut reader, &tuning)?;
            let dims = resolve_dims(tuning.width, tuning.height, None);
            let norm = read_and_prepare_events(&mut reader, &events, tuning.coords, dims)?;
            let pointer_track = PointerTrack::build(&norm, duration, &cfg.motion);
            let camera_track = CameraTrack::build(&norm, duration, &cfg.camera);

            let mut idx = 0usize;
            loop {
                let t = idx as f64 / fps;
                if t > duration + 1e-9 {
                    break;
                }
                let tc = t.min(duration);
                let pf = pointer_track.evaluate(tc);
                let cf = camera_track.evaluate(tc);
                let row = json!({
                    "t": tc,
                    "pointer": pf,
                    "camera": cf,
                });
                println!("{}", serde_json::to_string(&row)?);
                if duration == 0.0 {
                    break;
                }
                idx += 1;
            }
            Ok(0)
        }
        Cmd::Frame {
            events,
            at,
            out,
            input_video,
            blank,
            frames,
            step_duration,
            duration,
            fps,
            cols,
            tile_width,
            tuning,
        } => {
            if at.is_empty() || at.iter().any(|t| !t.is_finite() || *t < 0.0) {
                bail!("--at must be finite and >= 0");
            }
            if !fps.is_finite() || fps <= 0.0 {
                bail!("--fps must be finite and > 0");
            }
            if !step_duration.is_finite() || step_duration <= 0.0 {
                bail!("--step-duration must be finite and > 0");
            }
            if at.len() > 1 && (cols == 0 || tile_width < 16) {
                bail!("--cols must be >= 1 and --tile-width must be >= 16");
            }
            if matches!(
                (tuning.width, tuning.height),
                (Some(_), None) | (None, Some(_))
            ) {
                bail!("--width and --height must both be provided");
            }
            let cfg = load_and_apply_config(&mut reader, &tuning)?;
            let max_at = at.iter().copied().fold(0.0_f64, f64::max);

            enum FrameSource {
                Video(PathBuf, stylus::VideoInfo),
                Frames(Vec<PathBuf>, f64),
                Blank(Vec<u8>),
            }

            let (src_w, src_h, src_duration, frame_src, has_explicit_src_dur) = match (
                input_video,
                blank,
                frames,
            ) {
                (Some(v_path), None, None) => {
                    let info = probe_video(&v_path)?;
                    (
                        info.width,
                        info.height,
                        info.duration.max(max_at),
                        FrameSource::Video(v_path, info),
                        true,
                    )
                }
                (None, None, Some(frames_dir)) => {
                    let (paths, w, h) = collect_frame_sequence(&frames_dir)?;
                    let seq_dur = paths.len() as f64 * step_duration;
                    let d = match duration {
                        Some(d) => {
                            if !d.is_finite() || d <= 0.0 {
                                bail!("--duration must be finite and > 0");
                            }
                            d
                        }
                        None => seq_dur,
                    }
                    .max(max_at);
                    (w, h, d, FrameSource::Frames(paths, step_duration), true)
                }
                (None, Some(blank_spec), None) => {
                    let (w, h) = parse_dimensions(&blank_spec)?;
                    let d = match duration {
                        Some(d) => {
                            if !d.is_finite() || d <= 0.0 {
                                bail!("--duration must be finite and > 0");
                            }
                            d
                        }
                        None => (max_at + 1.0).max(1.0),
                    };
                    (
                        w,
                        h,
                        d,
                        FrameSource::Blank(blank_canvas(w, h)),
                        duration.is_some(),
                    )
                }
                _ => bail!(
                    "frame requires exactly one of --in <video>, --frames <dir>, or --blank <WxH>"
                ),
            };

            let dims = resolve_dims(tuning.width, tuning.height, Some((src_w, src_h)));
            let norm = read_and_prepare_events(&mut reader, &events, tuning.coords, dims)?;
            let last_ev_t = norm.last().map_or(0.0, |e| e.t);
            let track_duration = if has_explicit_src_dur {
                src_duration
            } else {
                src_duration.max(last_ev_t + 0.5)
            };

            let pointer_track = PointerTrack::build(&norm, track_duration, &cfg.motion);
            let camera_track = CameraTrack::build(&norm, track_duration, &cfg.camera);

            if let Some(parent) = out.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)
                    .with_context(|| format!("create parent dir {}", parent.display()))?;
            }

            if at.len() == 1 {
                let req_t = at[0];
                let raw_rgba = match &frame_src {
                    FrameSource::Video(v_path, info) => {
                        let seek_t = if info.duration > 0.002 {
                            req_t.min(info.duration - 0.001).max(0.0)
                        } else {
                            req_t
                        };
                        extract_video_frame(v_path, seek_t, info)?
                    }
                    FrameSource::Frames(paths, sd) => {
                        let fidx = ((req_t / sd).floor().max(0.0) as usize).min(paths.len() - 1);
                        load_png_rgba(&paths[fidx], src_w, src_h)?
                    }
                    FrameSource::Blank(buf) => buf.clone(),
                };
                let tc = req_t.min(track_duration);
                let pf = pointer_track.evaluate(tc);
                let cf = camera_track.evaluate(tc);

                let pixmap = composite_frame(
                    &raw_rgba,
                    src_w,
                    src_h,
                    src_w,
                    src_h,
                    pf.as_ref(),
                    &cf,
                    &cfg.motion,
                    fps,
                );
                pixmap
                    .save_png(&out)
                    .with_context(|| format!("save PNG {}", out.display()))?;

                let summary = json!({
                    "t": tc,
                    "out": out,
                    "width": src_w,
                    "height": src_h,
                    "pointer": pf,
                    "camera": cf,
                });
                println!("{}", serde_json::to_string_pretty(&summary)?);
                return Ok(0);
            }

            let tile_w = tile_width;
            let tile_h = ((tile_w as f64 * src_h as f64 / src_w as f64).round() as u32).max(16);
            let mut tiles = Vec::with_capacity(at.len());
            let mut frames_meta = Vec::with_capacity(at.len());

            for (index, &req_t) in at.iter().enumerate() {
                let tc = req_t.min(track_duration);
                let pf = pointer_track.evaluate(tc);
                let cf = camera_track.evaluate(tc);
                let buf = match &frame_src {
                    FrameSource::Video(v_path, info) => {
                        let seek_t = if info.duration > 0.002 {
                            req_t.min(info.duration - 0.001).max(0.0)
                        } else {
                            req_t
                        };
                        extract_video_frame(v_path, seek_t, info)?
                    }
                    FrameSource::Frames(paths, sd) => {
                        let fidx = ((req_t / sd).floor().max(0.0) as usize).min(paths.len() - 1);
                        load_png_rgba(&paths[fidx], src_w, src_h)?
                    }
                    FrameSource::Blank(b) => b.clone(),
                };
                let tile = composite_frame(
                    &buf,
                    src_w,
                    src_h,
                    tile_w,
                    tile_h,
                    pf.as_ref(),
                    &cf,
                    &cfg.motion,
                    fps,
                );
                tiles.push(tile);
                frames_meta.push(json!({
                    "index": index,
                    "t": tc,
                    "pointer": pf,
                    "camera": cf,
                }));
            }

            let (grid, actual_cols, rows) =
                compose_frame_grid(&tiles, cols, tile_w, tile_h).context("compose frame grid")?;
            grid.save_png(&out)
                .with_context(|| format!("save PNG {}", out.display()))?;

            let summary = json!({
                "width": grid.width(),
                "height": grid.height(),
                "cols": actual_cols,
                "rows": rows,
                "tile_width": tile_w,
                "tile_height": tile_h,
                "out": out,
                "frames": frames_meta,
            });
            println!("{}", serde_json::to_string_pretty(&summary)?);
            Ok(0)
        }
        Cmd::Render {
            events,
            out,
            input_video,
            blank,
            frames,
            step_duration,
            duration,
            fps,
            tuning,
        } => {
            if let Some(f) = fps
                && (!f.is_finite() || f <= 0.0)
            {
                bail!("--fps must be finite and > 0");
            }
            if !step_duration.is_finite() || step_duration <= 0.0 {
                bail!("--step-duration must be finite and > 0");
            }
            if matches!(
                (tuning.width, tuning.height),
                (Some(_), None) | (None, Some(_))
            ) {
                bail!("--width and --height must both be provided");
            }
            let cfg = load_and_apply_config(&mut reader, &tuning)?;

            enum OwnedSource {
                Video {
                    path: PathBuf,
                    w: u32,
                    h: u32,
                    fps: f64,
                    dur: f64,
                },
                Frames {
                    paths: Vec<PathBuf>,
                    w: u32,
                    h: u32,
                    step_duration: f64,
                    dur: f64,
                },
                Blank {
                    w: u32,
                    h: u32,
                    dur: f64,
                },
            }

            let owned = match (input_video, blank, frames) {
                (Some(v_path), None, None) => {
                    let info = probe_video(&v_path)?;
                    OwnedSource::Video {
                        path: v_path,
                        w: info.width,
                        h: info.height,
                        fps: info.fps,
                        dur: info.duration,
                    }
                }
                (None, None, Some(frames_dir)) => {
                    let (paths, w, h) = collect_frame_sequence(&frames_dir)?;
                    let seq_dur = paths.len() as f64 * step_duration;
                    let d = duration.unwrap_or(seq_dur);
                    if !d.is_finite() || d <= 0.0 {
                        bail!("--duration must be finite and > 0");
                    }
                    OwnedSource::Frames {
                        paths,
                        w,
                        h,
                        step_duration,
                        dur: d,
                    }
                }
                (None, Some(blank_spec), None) => {
                    let (w, h) = parse_dimensions(&blank_spec)?;
                    let d = duration.context("--blank requires --duration <sec> for render")?;
                    if !d.is_finite() || d <= 0.0 {
                        bail!("--duration must be finite and > 0");
                    }
                    OwnedSource::Blank { w, h, dur: d }
                }
                _ => bail!(
                    "render requires exactly one of --in <video>, --frames <dir>, or --blank <WxH>"
                ),
            };

            let (src_w, src_h, src_fps, src_dur) = match &owned {
                OwnedSource::Video { w, h, fps, dur, .. } => (*w, *h, *fps, *dur),
                OwnedSource::Frames { w, h, dur, .. } => (*w, *h, 60.0, *dur),
                OwnedSource::Blank { w, h, dur } => (*w, *h, 60.0, *dur),
            };

            let dims = resolve_dims(tuning.width, tuning.height, Some((src_w, src_h)));
            let norm = read_and_prepare_events(&mut reader, &events, tuning.coords, dims)?;
            let pointer_track = PointerTrack::build(&norm, src_dur, &cfg.motion);
            let camera_track = CameraTrack::build(&norm, src_dur, &cfg.camera);

            let src_ref = match &owned {
                OwnedSource::Video { path, .. } => VideoSource::Video(path.as_path()),
                OwnedSource::Frames {
                    paths,
                    step_duration,
                    ..
                } => VideoSource::Frames {
                    paths: paths.as_slice(),
                    step_duration: *step_duration,
                },
                OwnedSource::Blank { w, h, dur } => VideoSource::Blank {
                    width: *w,
                    height: *h,
                    duration: *dur,
                },
            };

            let summary = render_video_stream(
                src_ref,
                &out,
                fps,
                &pointer_track,
                &camera_track,
                &cfg.motion,
                src_w,
                src_h,
                src_fps,
                src_dur,
            )?;
            println!("{}", serde_json::to_string_pretty(&summary)?);
            Ok(0)
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("stylus: {e:#}");
            ExitCode::from(2)
        }
    }
}
