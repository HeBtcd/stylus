use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::json;
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use stylus::{
    CameraFrame, CameraParams, CameraTrack, CoordSpace, DEFAULT_COLS, DEFAULT_CURSOR_SCALE,
    DEFAULT_FPS, DEFAULT_STEP_DURATION_SEC, DEFAULT_TILE_WIDTH, DEFAULT_ZOOM_SCALE, MAX_FPS,
    MAX_FRAMES, MIN_TILE_WIDTH, NonNeg, PointerFrame, PointerParams, PointerTrack, PosF64,
    StylusError, TimedFrame, ValidDims, Zoom, blank_canvas, collect_frame_sequence,
    collect_timed_frames, compose_frame_grid, composite_frame, derive_camera_keyframes,
    load_png_rgba, parse_camera_keyframes, parse_frame_manifest, parse_pointer_events,
    render_video_stream, timed_frame_index_at,
};

const TRACE_BUF_BYTES: usize = 64 * 1024;
const TRAILING_MARGIN_SEC: f64 = 0.5;
const MIN_BLANK_DUR_SEC: f64 = 1.0;

#[derive(Parser)]
#[command(name = "stylus")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Args)]
struct InputArgs {
    #[arg(long)] events: Option<PathBuf>,
    #[arg(long)] camera: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = CoordSpace::Normalized)]
    coords: CoordSpace,
    #[arg(long)] width: Option<u32>,
    #[arg(long)] height: Option<u32>,
}

#[derive(Args)]
struct TuningArgs {
    #[command(flatten)] input: InputArgs,
    #[arg(long)] no_synthesize: bool,
    #[arg(long)] no_auto_zoom: bool,
    #[arg(long, default_value_t = DEFAULT_ZOOM_SCALE, allow_negative_numbers = true)] zoom_scale: f64,
    #[arg(long, default_value_t = DEFAULT_CURSOR_SCALE, allow_negative_numbers = true)] cursor_scale: f64,
}

#[derive(Args)]
struct SourceArgs {
    #[arg(long, conflicts_with_all = ["frames", "frame_manifest"])]
    blank: Option<String>,
    #[arg(long, conflicts_with = "frame_manifest")]
    frames: Option<PathBuf>,
    #[arg(long)]
    frame_manifest: Option<PathBuf>,
    #[arg(long, default_value_t = DEFAULT_STEP_DURATION_SEC, allow_negative_numbers = true)]
    step_duration: f64,
    #[arg(long, allow_negative_numbers = true)]
    duration: Option<f64>,
}

#[derive(Subcommand)]
enum Cmd {
    Validate {
        #[command(flatten)] input: InputArgs,
    },
    Trace {
        #[arg(long, allow_negative_numbers = true)] duration: f64,
        #[arg(long, default_value_t = DEFAULT_FPS, allow_negative_numbers = true)] fps: f64,
        #[command(flatten)] tuning: TuningArgs,
    },
    Frame {
        #[arg(long, value_delimiter = ',', num_args = 1.., required = true, allow_negative_numbers = true)]
        at: Vec<f64>,
        #[arg(long)] out: PathBuf,
        #[command(flatten)] src: SourceArgs,
        #[arg(long, default_value_t = DEFAULT_COLS)] cols: u32,
        #[arg(long, default_value_t = DEFAULT_TILE_WIDTH)] tile_width: u32,
        #[command(flatten)] tuning: TuningArgs,
    },
    Render {
        #[arg(long)] out: PathBuf,
        #[command(flatten)] src: SourceArgs,
        #[arg(long, default_value_t = DEFAULT_FPS, allow_negative_numbers = true)] fps: f64,
        #[command(flatten)] tuning: TuningArgs,
    },
}

struct InputReader { stdin_used: bool }

impl InputReader {
    fn read_text(&mut self, path: &Path) -> Result<String, StylusError> {
        if path != Path::new("-") {
            return Ok(fs::read_to_string(path)?);
        }
        if self.stdin_used {
            return Err(StylusError::Cli("stdin `-` used more than once".into()));
        }
        self.stdin_used = true;
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf)?;
        Ok(buf)
    }
}

enum MediaSource {
    TimedFrames(Vec<TimedFrame>),
    Blank(Vec<u8>),
}

struct OpenedMedia { source: MediaSource, dims: ValidDims, dur: NonNeg, explicit_dur: bool }

fn resolve_dims(w: Option<u32>, h: Option<u32>, fb: Option<ValidDims>) -> Result<Option<ValidDims>, StylusError> {
    match (w, h) {
        (Some(w), Some(h)) => Ok(Some(ValidDims::try_new(w, h)?)),
        (None, None) => Ok(fb),
        _ => Err(StylusError::Validation(vec!["--width and --height must both be provided".into()])),
    }
}

fn parse_dimensions(raw: &str) -> Result<ValidDims, StylusError> {
    let Some((ws, hs)) = raw.split_once(['x', 'X']) else {
        return Err(StylusError::Cli(format!("invalid dimensions `{raw}`")));
    };
    let w = ws.parse::<u32>().map_err(|e| StylusError::Cli(e.to_string()))?;
    let h = hs.parse::<u32>().map_err(|e| StylusError::Cli(e.to_string()))?;
    ValidDims::try_new(w, h)
}

fn parse_fps(raw: f64) -> Result<PosF64, StylusError> {
    let fps = PosF64::try_new(raw).ok_or_else(|| StylusError::Cli("--fps must be finite and > 0".into()))?;
    if fps.get() > MAX_FPS {
        return Err(StylusError::Quota(format!("fps {} > {MAX_FPS}", fps.get())));
    }
    Ok(fps)
}

impl MediaSource {
    fn open(cmd: &str, reader: &mut InputReader, args: SourceArgs, min_blank_dur: Option<NonNeg>) -> Result<OpenedMedia, StylusError> {
        let step = PosF64::try_new(args.step_duration).ok_or_else(|| StylusError::Cli("--step-duration must be finite and > 0".into()))?;
        let (frames, dims) = match (args.blank, args.frames, args.frame_manifest) {
            (None, Some(dir), None) => collect_frame_sequence(&dir, step)?,
            (None, None, Some(manifest)) => {
                let text = reader.read_text(&manifest)?;
                let base_dir = (manifest != Path::new("-")).then(|| manifest.parent()).flatten().filter(|p| !p.as_os_str().is_empty());
                let frames = parse_frame_manifest(&text, base_dir)?;
                let dims = collect_timed_frames(&frames)?;
                (frames, dims)
            }
            (Some(spec), None, None) => {
                let dims = parse_dimensions(&spec)?;
                let dur = match (args.duration, min_blank_dur) {
                    (Some(d), _) => NonNeg::try_new(PosF64::try_new(d).ok_or_else(|| StylusError::Cli("--duration must be finite and > 0".into()))?.get()).unwrap(),
                    (None, Some(min_d)) => min_d,
                    (None, None) => return Err(StylusError::Cli(format!("--blank requires --duration for {cmd}"))),
                };
                let rgba = if cmd == "render" { Vec::new() } else { blank_canvas(dims) };
                return Ok(OpenedMedia { source: MediaSource::Blank(rgba), dims, dur, explicit_dur: args.duration.is_some() });
            }
            _ => return Err(StylusError::Cli(format!("{cmd} requires exactly one of --frames, --frame-manifest, or --blank"))),
        };
        let dur = match args.duration {
            Some(d) => NonNeg::try_new(PosF64::try_new(d).ok_or_else(|| StylusError::Cli("--duration must be finite and > 0".into()))?.get()).unwrap(),
            None => NonNeg::try_new(frames.last().map_or(0.0, |f| f.t.get()) + step.get()).unwrap(),
        };
        Ok(OpenedMedia { source: MediaSource::TimedFrames(frames), dims, dur, explicit_dur: true })
    }

    fn sample_rgba(&self, req_t: NonNeg, dims: ValidDims) -> Result<Vec<u8>, StylusError> {
        match self {
            MediaSource::TimedFrames(frames) => load_png_rgba(&frames[timed_frame_index_at(frames, req_t).min(frames.len() - 1)].path, dims),
            MediaSource::Blank(rgba) => Ok(rgba.clone()),
        }
    }

    fn as_video_source(&self, dims: ValidDims, dur: NonNeg) -> stylus::VideoSource<'_> {
        match self {
            MediaSource::TimedFrames(frames) => stylus::VideoSource::TimedFrames { frames },
            MediaSource::Blank(_) => stylus::VideoSource::Blank { dims, duration: dur },
        }
    }
}

fn prepare_tracks(
    reader: &mut InputReader, tuning: &TuningArgs, fallback_dims: Option<ValidDims>,
    src_dur: NonNeg, explicit_dur: bool,
) -> Result<(Option<PointerTrack>, CameraTrack, NonNeg, PosF64), StylusError> {
    let zoom_scale = Zoom::try_new(tuning.zoom_scale).ok_or_else(|| StylusError::Cli("--zoom-scale must be finite and >= 1".into()))?;
    let cursor_scale = PosF64::try_new(tuning.cursor_scale).ok_or_else(|| StylusError::Cli("--cursor-scale must be finite and > 0".into()))?;
    let dims = resolve_dims(tuning.input.width, tuning.input.height, fallback_dims)?;
    let cam_params = CameraParams::default();
    let ptr_params = PointerParams::default();
    let default_hold = NonNeg::try_new(cam_params.default_hold_sec).unwrap();

    let events = match &tuning.input.events {
        Some(p) => parse_pointer_events(&reader.read_text(p)?, tuning.input.coords, dims)?,
        None => Vec::new(),
    };
    let mut keyframes = match &tuning.input.camera {
        Some(p) => parse_camera_keyframes(&reader.read_text(p)?, tuning.input.coords, dims, default_hold)?,
        None => Vec::new(),
    };
    if !tuning.no_auto_zoom && !events.is_empty() {
        keyframes.extend(derive_camera_keyframes(&events, zoom_scale, default_hold));
    }

    let last_t = events.last().map_or(0.0, |e| e.t.get()).max(keyframes.iter().map(|k| k.t.get()).fold(0.0, f64::max));
    let track_dur = if explicit_dur { src_dur } else { NonNeg::try_new(src_dur.get().max(last_t + TRAILING_MARGIN_SEC)).unwrap() };
    let pointer_track = (!events.is_empty()).then(|| PointerTrack::build(&events, track_dur, !tuning.no_synthesize, ptr_params));
    let camera_track = CameraTrack::build(&keyframes, track_dur, cam_params);
    Ok((pointer_track, camera_track, track_dur, cursor_scale))
}

#[derive(Serialize)]
struct TraceRow { t: f64, pointer: Option<PointerFrame>, camera: CameraFrame }

fn run(cli: Cli) -> Result<u8, StylusError> {
    let mut reader = InputReader { stdin_used: false };
    match cli.cmd {
        Cmd::Validate { input } => {
            if input.events.is_none() && input.camera.is_none() {
                return Err(StylusError::Cli("validate requires --events and/or --camera".into()));
            }
            let dims = resolve_dims(input.width, input.height, None)?;
            let default_hold = NonNeg::try_new(CameraParams::default().default_hold_sec).unwrap();
            if let Some(p) = &input.events {
                parse_pointer_events(&reader.read_text(p)?, input.coords, dims)?;
            }
            if let Some(p) = &input.camera {
                parse_camera_keyframes(&reader.read_text(p)?, input.coords, dims, default_hold)?;
            }
            Ok(0)
        }
        Cmd::Trace { duration, fps, tuning } => {
            let dur = NonNeg::try_new(duration).ok_or_else(|| StylusError::Cli("--duration must be finite and >= 0".into()))?;
            let fps = parse_fps(fps)?;
            let est_frames = (dur.get() * fps.get()).floor();
            if est_frames > MAX_FRAMES as f64 {
                return Err(StylusError::Quota(format!("trace frames {est_frames} > {MAX_FRAMES}")));
            }
            let (pt, ct, _, _) = prepare_tracks(&mut reader, &tuning, None, dur, true)?;
            let mut out = BufWriter::with_capacity(TRACE_BUF_BYTES, io::stdout().lock());
            let mut idx = 0usize;
            loop {
                let t_raw = idx as f64 / fps.get();
                if t_raw > dur.get() + 1e-9 { break; }
                let tc = NonNeg::try_new(t_raw.min(dur.get())).unwrap();
                let pointer = pt.as_ref().and_then(|tr| tr.evaluate(tc));
                serde_json::to_writer(&mut out, &TraceRow { t: tc.get(), pointer, camera: ct.evaluate(tc) })
                    .map_err(|e| StylusError::Io(io::Error::other(e)))?;
                out.write_all(b"\n")?;
                if dur.get() == 0.0 { break; }
                idx += 1;
            }
            out.flush()?;
            Ok(0)
        }
        Cmd::Frame { at, out, src, cols, tile_width, tuning } => {
            let at_times: Vec<NonNeg> = at.into_iter()
                .map(|t| NonNeg::try_new(t).ok_or_else(|| StylusError::Cli("--at must be finite and >= 0".into())))
                .collect::<Result<Vec<_>, _>>()?;
            if at_times.len() > 1 && (cols == 0 || tile_width < MIN_TILE_WIDTH) {
                return Err(StylusError::Cli(format!("--cols >= 1 and --tile-width >= {MIN_TILE_WIDTH}")));
            }
            let max_at = at_times.iter().map(|t| t.get()).fold(0.0_f64, f64::max);
            let mut media = MediaSource::open("frame", &mut reader, src, Some(NonNeg::try_new((max_at + MIN_BLANK_DUR_SEC).max(MIN_BLANK_DUR_SEC)).unwrap()))?;
            media.dur = NonNeg::try_new(media.dur.get().max(max_at)).unwrap();
            let (pt, ct, track_dur, cursor_scale) = prepare_tracks(&mut reader, &tuning, Some(media.dims), media.dur, media.explicit_dur)?;
            if let Some(p) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(p)?;
            }
            if at_times.len() == 1 {
                let req_t = at_times[0];
                let tc = NonNeg::try_new(req_t.get().min(track_dur.get())).unwrap();
                let pf = pt.as_ref().and_then(|tr| tr.evaluate(tc));
                let cf = ct.evaluate(tc);
                let rgba = media.source.sample_rgba(req_t, media.dims)?;
                composite_frame(&rgba, media.dims, media.dims, pf.as_ref(), cf.viewport(), cursor_scale)
                    .save_png(&out).map_err(|e| StylusError::Png(e.to_string()))?;
                println!("{}", serde_json::to_string_pretty(&json!({ "t": tc.get(), "out": out, "width": media.dims.w, "height": media.dims.h, "pointer": pf, "camera": cf })).unwrap());
                return Ok(0);
            }
            let tile_h = ((tile_width as f64 * media.dims.h as f64 / media.dims.w as f64).round() as u32).max(MIN_TILE_WIDTH);
            let tile_dims = ValidDims::try_new(tile_width, tile_h)?;
            let workers = std::thread::available_parallelism().map_or(1, usize::from).min(at_times.len());
            let next_idx = AtomicUsize::new(0);
            let slots: Vec<std::sync::Mutex<Option<Result<_, StylusError>>>> = (0..at_times.len()).map(|_| std::sync::Mutex::new(None)).collect();
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        while let Some(i) = Some(next_idx.fetch_add(1, Ordering::Relaxed)).filter(|&i| i < at_times.len()) {
                            let req_t = at_times[i];
                            let tc = NonNeg::try_new(req_t.get().min(track_dur.get())).unwrap();
                            let pf = pt.as_ref().and_then(|tr| tr.evaluate(tc));
                            let cf = ct.evaluate(tc);
                            let res = media.source.sample_rgba(req_t, media.dims).map(|rgba| {
                                (composite_frame(&rgba, media.dims, tile_dims, pf.as_ref(), cf.viewport(), cursor_scale), json!({ "index": i, "t": tc.get(), "pointer": pf, "camera": cf }))
                            });
                            *slots[i].lock().unwrap() = Some(res);
                        }
                    });
                }
            });
            let (mut tiles, mut frames_meta) = (Vec::with_capacity(at_times.len()), Vec::with_capacity(at_times.len()));
            for slot in slots {
                let (tile, meta) = slot.into_inner().unwrap().unwrap()?;
                tiles.push(tile);
                frames_meta.push(meta);
            }
            let (grid, actual_cols, rows) = compose_frame_grid(&tiles, cols, tile_dims)
                .ok_or_else(|| StylusError::Quota("grid dimensions overflow".into()))?;
            grid.save_png(&out).map_err(|e| StylusError::Png(e.to_string()))?;
            println!("{}", serde_json::to_string_pretty(&json!({
                "width": grid.width(), "height": grid.height(), "cols": actual_cols, "rows": rows,
                "tile_width": tile_dims.w, "tile_height": tile_dims.h, "out": out, "frames": frames_meta,
            })).unwrap());
            Ok(0)
        }
        Cmd::Render { out, src, fps, tuning } => {
            let fps = parse_fps(fps)?;
            let media = MediaSource::open("render", &mut reader, src, None)?;
            let (pt, ct, _, cursor_scale) = prepare_tracks(&mut reader, &tuning, Some(media.dims), media.dur, true)?;
            let summary = render_video_stream(media.source.as_video_source(media.dims, media.dur), &out, fps, pt.as_ref(), &ct, cursor_scale, media.dims, media.dur)?;
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            Ok(0)
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            let code = if matches!(e, StylusError::Validation(_)) { 1 } else { 2 };
            eprintln!("stylus: {e}");
            ExitCode::from(code)
        }
    }
}
