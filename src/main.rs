use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use stylus::{
    AudioMode, CameraFrame, CameraParams, CameraSource, CameraTrack, CoordSpace, CursorSpec,
    CursorSprites, DEFAULT_COLS, DEFAULT_CURSOR_SCALE, DEFAULT_FPS_STR, DEFAULT_STEP_DURATION_SEC,
    DEFAULT_TILE_WIDTH, DEFAULT_ZOOM_SCALE, FrameRate, MIN_TILE_WIDTH, ManifestIssue, NonNeg,
    OutputSchedule, PointerEvent, PointerFrame, PointerParams, PointerTrack, PosF64,
    PreflightReport, ResolvedPolicy, StylusError, TimedFrame, ValidDims, VideoMetadata, Zoom,
    analyze_timeline, blank_canvas, collect_frame_sequence, collect_timed_frames,
    compose_frame_grid, composite_frame, derive_camera_keyframes, extract_video_frames_by_indices,
    load_png_rgba, parse_camera_keyframes, parse_cursor_registry, parse_frame_manifest,
    parse_pointer_events, paths_refer_to_same_file, plan_audio_mux, probe_video,
    render_video_stream, timed_frame_index_at, validate_event_cursors, verify_video,
    write_bytes_atomic,
};

const TRACE_BUF_BYTES: usize = 64 * 1024;
const DURATION_OVERFLOW_EPS_SEC: f64 = 0.002;
const DEFAULT_FALLBACK_DIMS: (u32, u32) = (1920, 1080);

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
    #[arg(long)] cursors: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = CoordSpace::Normalized)]
    coords: CoordSpace,
    #[arg(long)] width: Option<u32>,
    #[arg(long)] height: Option<u32>,
}

#[derive(Args)]
struct TuningArgs {
    #[command(flatten)] input: InputArgs,
    #[arg(long)] synthesize: bool,
    #[arg(long, conflicts_with = "camera")] auto_zoom: bool,
    #[arg(long, default_value_t = DEFAULT_ZOOM_SCALE, allow_negative_numbers = true)] zoom_scale: f64,
    #[arg(long, default_value_t = DEFAULT_CURSOR_SCALE, allow_negative_numbers = true)] cursor_scale: f64,
}

#[derive(Args)]
struct SourceArgs {
    #[arg(long, conflicts_with_all = ["frames", "frame_manifest", "video"])]
    blank: Option<String>,
    #[arg(long, conflicts_with_all = ["frame_manifest", "video"])]
    frames: Option<PathBuf>,
    #[arg(long, conflicts_with = "video")]
    frame_manifest: Option<PathBuf>,
    #[arg(long)]
    video: Option<PathBuf>,
    #[arg(long, default_value_t = DEFAULT_STEP_DURATION_SEC, allow_negative_numbers = true)]
    step_duration: f64,
    #[arg(long, allow_negative_numbers = true)]
    duration: Option<f64>,
}

impl SourceArgs {
    fn has_any(&self) -> bool {
        self.blank.is_some() || self.frames.is_some() || self.frame_manifest.is_some() || self.video.is_some()
    }
}

#[derive(Subcommand)]
enum Cmd {
    Check {
        #[command(flatten)] src: SourceArgs,
        #[arg(long)] fps: Option<String>,
        #[arg(long)] strict: bool,
        #[arg(long)] report: Option<PathBuf>,
        #[command(flatten)] tuning: TuningArgs,
    },
    Trace {
        #[arg(long, allow_negative_numbers = true)] duration: f64,
        #[arg(long, default_value = DEFAULT_FPS_STR)] fps: String,
        #[command(flatten)] tuning: TuningArgs,
    },
    Frame {
        #[arg(long, value_delimiter = ',', num_args = 1.., required = true)]
        at_frame: Vec<usize>,
        #[arg(long)] out: PathBuf,
        #[command(flatten)] src: SourceArgs,
        #[arg(long)] fps: Option<String>,
        #[arg(long, default_value_t = DEFAULT_COLS)] cols: u32,
        #[arg(long, default_value_t = DEFAULT_TILE_WIDTH)] tile_width: u32,
        #[command(flatten)] tuning: TuningArgs,
    },
    Render {
        #[arg(long)] out: PathBuf,
        #[command(flatten)] src: SourceArgs,
        #[arg(long)] fps: Option<String>,
        #[arg(long)] mute: bool,
        #[arg(long)] strict: bool,
        #[arg(long)] report: Option<PathBuf>,
        #[command(flatten)] tuning: TuningArgs,
    },
    Verify {
        video: PathBuf,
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
    Video { path: PathBuf, meta: Box<VideoMetadata> },
}

struct OpenedMedia {
    source: MediaSource,
    dims: ValidDims,
    dur: NonNeg,
    manifest_issues: Vec<ManifestIssue>,
    source_end_sec: Option<f64>,
    extra_warnings: Vec<String>,
}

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

fn resolve_fps(raw: Option<&str>, media: &OpenedMedia) -> Result<(FrameRate, String), StylusError> {
    if let Some(s) = raw {
        return Ok((FrameRate::parse(s)?, "explicit".into()));
    }
    if let MediaSource::Video { meta, .. } = &media.source {
        return match meta.frame_rate {
            Some(fr) => Ok((fr, "video_cfr".into())),
            None => Ok((FrameRate::DEFAULT, "vfr_default_60".into())),
        };
    }
    Ok((FrameRate::DEFAULT, "default_60".into()))
}

impl MediaSource {
    fn open(cmd: &str, reader: &mut InputReader, args: SourceArgs, need_blank_pixels: bool) -> Result<OpenedMedia, StylusError> {
        let step = PosF64::try_new(args.step_duration).ok_or_else(|| StylusError::Cli("--step-duration must be finite and > 0".into()))?;
        match (args.blank, args.frames, args.frame_manifest, args.video) {
            (None, Some(dir), None, None) => {
                let (frames, dims) = collect_frame_sequence(&dir, step)?;
                let source_end = frames.last().map_or(0.0, |f| f.t.get()) + step.get();
                let dur = match args.duration {
                    Some(d) => NonNeg::try_new(PosF64::try_new(d).ok_or_else(|| StylusError::Cli("--duration must be finite and > 0".into()))?.get()).unwrap(),
                    None => NonNeg::try_new(source_end).unwrap(),
                };
                Ok(OpenedMedia {
                    source: MediaSource::TimedFrames(frames),
                    dims,
                    dur,
                    manifest_issues: Vec::new(),
                    source_end_sec: Some(source_end),
                    extra_warnings: Vec::new(),
                })
            }
            (None, None, Some(manifest), None) => {
                let text = reader.read_text(&manifest)?;
                let base_dir = (manifest != Path::new("-")).then(|| manifest.parent()).flatten().filter(|p| !p.as_os_str().is_empty());
                let (frames, manifest_issues) = parse_frame_manifest(&text, base_dir)?;
                let dims = collect_timed_frames(&frames)?;
                let source_end = frames.last().map_or(0.0, |f| f.t.get()) + step.get();
                let dur = match args.duration {
                    Some(d) => NonNeg::try_new(PosF64::try_new(d).ok_or_else(|| StylusError::Cli("--duration must be finite and > 0".into()))?.get()).unwrap(),
                    None => NonNeg::try_new(source_end).unwrap(),
                };
                Ok(OpenedMedia {
                    source: MediaSource::TimedFrames(frames),
                    dims,
                    dur,
                    manifest_issues,
                    source_end_sec: Some(source_end),
                    extra_warnings: Vec::new(),
                })
            }
            (None, None, None, Some(path)) => {
                let meta = probe_video(&path)?;
                let dims = meta.dims();
                let mut warnings = meta.warnings.clone();
                if meta.is_vfr {
                    warnings.push("source video is VFR; frames selected by real PTS".into());
                }
                let dur = match args.duration {
                    Some(d) => {
                        let req = PosF64::try_new(d).ok_or_else(|| StylusError::Cli("--duration must be finite and > 0".into()))?.get();
                        if req > meta.effective_duration_sec + DURATION_OVERFLOW_EPS_SEC {
                            return Err(StylusError::Validation(vec![format!(
                                "requested duration {req:.6}s exceeds source video duration {:.6}s",
                                meta.effective_duration_sec
                            )]));
                        }
                        NonNeg::try_new(req.min(meta.effective_duration_sec)).unwrap()
                    }
                    None => NonNeg::try_new(meta.effective_duration_sec).unwrap(),
                };
                let source_end = meta.effective_duration_sec;
                Ok(OpenedMedia {
                    source: MediaSource::Video { path, meta: Box::new(meta) },
                    dims,
                    dur,
                    manifest_issues: Vec::new(),
                    source_end_sec: Some(source_end),
                    extra_warnings: warnings,
                })
            }
            (Some(spec), None, None, None) => {
                let dims = parse_dimensions(&spec)?;
                let d = args.duration.ok_or_else(|| StylusError::Cli(format!("--blank requires --duration for {cmd}")))?;
                let dur = NonNeg::try_new(PosF64::try_new(d).ok_or_else(|| StylusError::Cli("--duration must be finite and > 0".into()))?.get()).unwrap();
                let rgba = if need_blank_pixels { blank_canvas(dims) } else { Vec::new() };
                Ok(OpenedMedia {
                    source: MediaSource::Blank(rgba),
                    dims,
                    dur,
                    manifest_issues: Vec::new(),
                    source_end_sec: None,
                    extra_warnings: Vec::new(),
                })
            }
            _ => Err(StylusError::Cli(format!("{cmd} requires exactly one of --video, --frames, --frame-manifest, or --blank"))),
        }
    }

    fn as_video_source(&self, dims: ValidDims) -> stylus::VideoSource<'_> {
        match self {
            MediaSource::TimedFrames(frames) => stylus::VideoSource::TimedFrames { frames },
            MediaSource::Blank(_) => stylus::VideoSource::Blank { dims },
            MediaSource::Video { path, meta } => stylus::VideoSource::Video { path, meta },
        }
    }
}

fn load_cursor_registry(reader: &mut InputReader, path: Option<&Path>) -> Result<BTreeMap<String, CursorSpec>, StylusError> {
    let Some(p) = path else { return Ok(BTreeMap::new()); };
    let text = reader.read_text(p)?;
    let base_dir = (p != Path::new("-")).then(|| p.parent()).flatten().filter(|d| !d.as_os_str().is_empty());
    parse_cursor_registry(&text, base_dir)
}

struct PreparedTracks {
    events: Vec<PointerEvent>,
    pointer_track: Option<PointerTrack>,
    camera_track: CameraTrack,
    track_dur: NonNeg,
    cursor_scale: PosF64,
    cursor_registry: BTreeMap<String, CursorSpec>,
    policy: ResolvedPolicy,
}

fn prepare_tracks(
    reader: &mut InputReader, tuning: &TuningArgs, fallback_dims: Option<ValidDims>,
    dur: NonNeg, fps: FrameRate, fps_source: String,
) -> Result<PreparedTracks, StylusError> {
    if tuning.auto_zoom && tuning.input.camera.is_some() {
        return Err(StylusError::Cli("--auto-zoom conflicts with explicit --camera".into()));
    }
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
    let cursor_registry = load_cursor_registry(reader, tuning.input.cursors.as_deref())?;
    validate_event_cursors(&events, &cursor_registry)?;

    let (keyframes, auto_zoom, camera_source) = match &tuning.input.camera {
        Some(p) => (parse_camera_keyframes(&reader.read_text(p)?, tuning.input.coords, dims, default_hold)?, false, CameraSource::Explicit),
        None if tuning.auto_zoom && !events.is_empty() => (derive_camera_keyframes(&events, zoom_scale, default_hold), true, CameraSource::AutoDerived),
        None => (Vec::new(), tuning.auto_zoom, CameraSource::None),
    };

    let pointer_track = (!events.is_empty()).then(|| PointerTrack::build(&events, dur, tuning.synthesize, ptr_params));
    let camera_track = CameraTrack::build(&keyframes, dur, cam_params);
    let policy = ResolvedPolicy { synthesize: tuning.synthesize, auto_zoom, camera_source, fps, fps_source };
    Ok(PreparedTracks { events, pointer_track, camera_track, track_dur: dur, cursor_scale, cursor_registry, policy })
}

fn emit_warnings_stderr(report: &PreflightReport) {
    for d in &report.diagnostics {
        if d.code.is_info() { continue; }
        let sev = if d.code.is_critical() { "error" } else { "warning" };
        match &d.detail {
            Some(msg) => eprintln!("stylus [{sev}] {:?}: {msg}", d.code),
            None => eprintln!("stylus [{sev}] {:?}", d.code),
        }
    }
}

fn collect_input_paths(input: &InputArgs, src: &SourceArgs) -> Vec<(&'static str, PathBuf)> {
    let mut paths = Vec::new();
    if let Some(p) = &input.events && p != Path::new("-") { paths.push(("--events", p.clone())); }
    if let Some(p) = &input.camera && p != Path::new("-") { paths.push(("--camera", p.clone())); }
    if let Some(p) = &input.cursors && p != Path::new("-") { paths.push(("--cursors", p.clone())); }
    if let Some(p) = &src.video { paths.push(("--video", p.clone())); }
    if let Some(p) = &src.frame_manifest && p != Path::new("-") { paths.push(("--frame-manifest", p.clone())); }
    if let Some(p) = &src.frames { paths.push(("--frames", p.clone())); }
    paths
}

fn append_cursor_input_paths(registry: &BTreeMap<String, CursorSpec>, reads: &mut Vec<(&'static str, PathBuf)>) {
    for spec in registry.values() {
        reads.push(("cursor_sprite", spec.path.clone()));
    }
}

fn append_opened_input_paths(media: &OpenedMedia, reads: &mut Vec<(&'static str, PathBuf)>) {
    if let MediaSource::TimedFrames(frames) = &media.source {
        for f in frames { reads.push(("manifest_frame", f.path.clone())); }
    }
}

fn check_path_collisions(writes: &[(&str, &Path)], reads: &[(&str, PathBuf)]) -> Result<(), StylusError> {
    for i in 0..writes.len() {
        for j in (i + 1)..writes.len() {
            if paths_refer_to_same_file(writes[i].1, writes[j].1) {
                return Err(StylusError::Cli(format!(
                    "output paths {} and {} refer to the same file: {}",
                    writes[i].0, writes[j].0, writes[i].1.display()
                )));
            }
        }
    }
    for (w_label, w_path) in writes {
        for (r_label, r_path) in reads {
            if paths_refer_to_same_file(w_path, r_path) {
                return Err(StylusError::Cli(format!(
                    "output path {w_label} conflicts with input {r_label}: {}",
                    w_path.display()
                )));
            }
        }
    }
    Ok(())
}

fn append_audio_warnings(media: &mut OpenedMedia, audio_mode: AudioMode, encoded_dur: NonNeg) {
    if let MediaSource::Video { path, meta } = &media.source {
        let (spec, strategy) = plan_audio_mux(path, meta, audio_mode, encoded_dur);
        if strategy == "trimmed_out" {
            media.extra_warnings.push("audio starts at or after video duration".into());
        } else if spec.as_ref().is_some_and(|s| s.trimmed_tail) {
            media.extra_warnings.push("audio exceeds video duration and will be trimmed".into());
        }
    }
}

fn write_report_file(path: &Path, report: &PreflightReport) -> Result<(), StylusError> {
    let body = serde_json::to_string_pretty(report).map_err(|e| StylusError::Io(io::Error::other(e)))?;
    write_bytes_atomic(path, format!("{body}\n").as_bytes())
}

fn save_pixmap_atomic(path: &Path, pm: &tiny_skia::Pixmap) -> Result<(), StylusError> {
    let bytes = pm.encode_png().map_err(|e| StylusError::Png(e.to_string()))?;
    write_bytes_atomic(path, &bytes)
}

#[derive(Serialize)]
struct TraceRow {
    frame: usize,
    t: f64,
    pointer: Option<PointerFrame>,
    camera: CameraFrame,
}

fn run(cli: Cli) -> Result<u8, StylusError> {
    let mut reader = InputReader { stdin_used: false };
    match cli.cmd {
        Cmd::Check { src, fps, strict, report, tuning } => {
            let mut reads = collect_input_paths(&tuning.input, &src);
            let writes: Vec<(&str, &Path)> = report.as_deref().map(|p| ("--report", p)).into_iter().collect();
            check_path_collisions(&writes, &reads)?;
            if !src.has_any() {
                if tuning.input.events.is_none() && tuning.input.camera.is_none() && tuning.input.cursors.is_none() {
                    return Err(StylusError::Cli("check requires --events, --camera, --cursors, or a media source".into()));
                }
                if tuning.auto_zoom && tuning.input.camera.is_some() {
                    return Err(StylusError::Cli("--auto-zoom conflicts with explicit --camera".into()));
                }
                let dims = resolve_dims(tuning.input.width, tuning.input.height, None)?;
                let default_hold = NonNeg::try_new(CameraParams::default().default_hold_sec).unwrap();
                let events = match &tuning.input.events {
                    Some(p) => parse_pointer_events(&reader.read_text(p)?, tuning.input.coords, dims)?,
                    None => Vec::new(),
                };
                let registry = load_cursor_registry(&mut reader, tuning.input.cursors.as_deref())?;
                append_cursor_input_paths(&registry, &mut reads);
                check_path_collisions(&writes, &reads)?;
                validate_event_cursors(&events, &registry)?;
                CursorSprites::load(&registry)?;
                if let Some(p) = &tuning.input.camera {
                    parse_camera_keyframes(&reader.read_text(p)?, tuning.input.coords, dims, default_hold)?;
                }
                return Ok(0);
            }
            let mut media = MediaSource::open("check", &mut reader, src, false)?;
            append_opened_input_paths(&media, &mut reads);
            let (fps_r, fps_src) = resolve_fps(fps.as_deref(), &media)?;
            let schedule = OutputSchedule::build(media.dur, fps_r, media.dims)?;
            append_audio_warnings(&mut media, AudioMode::Auto, schedule.encoded_duration);
            let prep = prepare_tracks(&mut reader, &tuning, Some(media.dims), media.dur, fps_r, fps_src)?;
            append_cursor_input_paths(&prep.cursor_registry, &mut reads);
            check_path_collisions(&writes, &reads)?;
            CursorSprites::load(&prep.cursor_registry)?;
            let pf = analyze_timeline(&prep.events, prep.pointer_track.as_ref(), &prep.camera_track, &schedule, prep.policy, &media.manifest_issues, media.source_end_sec, &media.extra_warnings);
            if let Some(rp) = &report { write_report_file(rp, &pf)?; }
            println!("{}", serde_json::to_string_pretty(&pf).unwrap());
            Ok(if strict && pf.has_critical_warnings { 1 } else { 0 })
        }
        Cmd::Trace { duration, fps, tuning } => {
            let dur = NonNeg::try_new(duration).ok_or_else(|| StylusError::Cli("--duration must be finite and >= 0".into()))?;
            let fps_r = FrameRate::parse(&fps)?;
            let fallback = ValidDims::try_new(DEFAULT_FALLBACK_DIMS.0, DEFAULT_FALLBACK_DIMS.1).unwrap();
            let schedule = OutputSchedule::build(dur, fps_r, fallback)?;
            let prep = prepare_tracks(&mut reader, &tuning, None, dur, fps_r, "explicit".into())?;
            let mut out = BufWriter::with_capacity(TRACE_BUF_BYTES, io::stdout().lock());
            for i in 0..schedule.frame_count {
                let tc = schedule.fps.frame_time(i);
                let pointer = prep.pointer_track.as_ref().and_then(|tr| tr.evaluate(tc));
                serde_json::to_writer(&mut out, &TraceRow { frame: i, t: tc.get(), pointer, camera: prep.camera_track.evaluate(tc) })
                    .map_err(|e| StylusError::Io(io::Error::other(e)))?;
                out.write_all(b"\n")?;
            }
            out.flush()?;
            Ok(0)
        }
        Cmd::Frame { at_frame, out, src, fps, cols, tile_width, tuning } => {
            let mut reads = collect_input_paths(&tuning.input, &src);
            let writes = [("--out", out.as_path())];
            check_path_collisions(&writes, &reads)?;
            let media = MediaSource::open("frame", &mut reader, src, true)?;
            append_opened_input_paths(&media, &mut reads);
            check_path_collisions(&writes, &reads)?;
            let (fps_r, fps_src) = resolve_fps(fps.as_deref(), &media)?;
            let schedule = OutputSchedule::build(media.dur, fps_r, media.dims)?;
            let mut req_times = Vec::with_capacity(at_frame.len());
            for &idx in &at_frame { req_times.push(schedule.sample_time(idx)?); }
            if req_times.len() > 1 && (cols == 0 || tile_width < MIN_TILE_WIDTH) {
                return Err(StylusError::Cli(format!("--cols >= 1 and --tile-width >= {MIN_TILE_WIDTH}")));
            }
            let prep = prepare_tracks(&mut reader, &tuning, Some(media.dims), media.dur, fps_r, fps_src)?;
            append_cursor_input_paths(&prep.cursor_registry, &mut reads);
            check_path_collisions(&writes, &reads)?;
            let cursors = CursorSprites::load(&prep.cursor_registry)?;

            let video_cache: HashMap<usize, Vec<u8>> = match &media.source {
                MediaSource::Video { path, meta } => {
                    let src_indices: Vec<usize> = at_frame.iter().map(|&fi| meta.frame_index_for_output(fi, fps_r)).collect();
                    extract_video_frames_by_indices(path, meta, &src_indices)?.into_iter().collect()
                }
                _ => HashMap::new(),
            };
            let fetch_rgba = |i: usize, req_t: NonNeg| -> Result<Vec<u8>, StylusError> {
                match &media.source {
                    MediaSource::TimedFrames(frames) => load_png_rgba(&frames[timed_frame_index_at(frames, req_t).min(frames.len() - 1)].path, media.dims),
                    MediaSource::Blank(rgba) => Ok(rgba.clone()),
                    MediaSource::Video { meta, .. } => {
                        let sidx = meta.frame_index_for_output(at_frame[i], fps_r);
                        Ok(video_cache.get(&sidx).unwrap().clone())
                    }
                }
            };

            let dst_full = schedule.dst_dims;
            if req_times.len() == 1 {
                let req_t = req_times[0];
                let tc = NonNeg::try_new(req_t.get().min(prep.track_dur.get())).unwrap();
                let pf = prep.pointer_track.as_ref().and_then(|tr| tr.evaluate(tc));
                let cf = prep.camera_track.evaluate(tc);
                let rgba = fetch_rgba(0, req_t)?;
                let pm = composite_frame(&rgba, media.dims, dst_full, pf.as_ref(), cf.viewport(), prep.cursor_scale, &cursors);
                save_pixmap_atomic(&out, &pm)?;
                println!("{}", serde_json::to_string_pretty(&json!({
                    "frame": at_frame[0], "t": tc.get(),
                    "out": out, "width": dst_full.w, "height": dst_full.h,
                    "pointer": pf, "camera": cf, "policy": prep.policy,
                })).unwrap());
                return Ok(0);
            }

            let tile_h = ((tile_width as f64 * dst_full.h as f64 / dst_full.w as f64).round() as u32).max(MIN_TILE_WIDTH);
            let tile_dims = ValidDims::try_new(tile_width, tile_h)?;
            let workers = std::thread::available_parallelism().map_or(1, usize::from).min(req_times.len());
            let next_idx = AtomicUsize::new(0);
            let slots: Vec<std::sync::Mutex<Option<Result<_, StylusError>>>> = (0..req_times.len()).map(|_| std::sync::Mutex::new(None)).collect();
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        while let Some(i) = Some(next_idx.fetch_add(1, Ordering::Relaxed)).filter(|&i| i < req_times.len()) {
                            let req_t = req_times[i];
                            let tc = NonNeg::try_new(req_t.get().min(prep.track_dur.get())).unwrap();
                            let pf = prep.pointer_track.as_ref().and_then(|tr| tr.evaluate(tc));
                            let cf = prep.camera_track.evaluate(tc);
                            let res = fetch_rgba(i, req_t).map(|rgba| {
                                (
                                    composite_frame(&rgba, media.dims, tile_dims, pf.as_ref(), cf.viewport(), prep.cursor_scale, &cursors),
                                    json!({ "index": i, "frame": at_frame[i], "t": tc.get(), "pointer": pf, "camera": cf }),
                                )
                            });
                            *slots[i].lock().unwrap() = Some(res);
                        }
                    });
                }
            });
            let (mut tiles, mut frames_meta) = (Vec::with_capacity(req_times.len()), Vec::with_capacity(req_times.len()));
            for slot in slots {
                let (tile, meta) = slot.into_inner().unwrap().unwrap()?;
                tiles.push(tile);
                frames_meta.push(meta);
            }
            let (grid, actual_cols, rows) = compose_frame_grid(&tiles, cols, tile_dims)
                .ok_or_else(|| StylusError::Quota("grid dimensions overflow".into()))?;
            save_pixmap_atomic(&out, &grid)?;
            println!("{}", serde_json::to_string_pretty(&json!({
                "width": grid.width(), "height": grid.height(),
                "cols": actual_cols, "rows": rows, "tile_width": tile_dims.w, "tile_height": tile_dims.h,
                "out": out, "frames": frames_meta, "policy": prep.policy,
            })).unwrap());
            Ok(0)
        }
        Cmd::Render { out, src, fps, mute, strict, report, tuning } => {
            let mut reads = collect_input_paths(&tuning.input, &src);
            let mut writes: Vec<(&str, &Path)> = vec![("--out", out.as_path())];
            if let Some(rp) = report.as_deref() { writes.push(("--report", rp)); }
            check_path_collisions(&writes, &reads)?;
            let mut media = MediaSource::open("render", &mut reader, src, false)?;
            append_opened_input_paths(&media, &mut reads);
            check_path_collisions(&writes, &reads)?;
            let (fps_r, fps_src) = resolve_fps(fps.as_deref(), &media)?;
            let schedule = OutputSchedule::build(media.dur, fps_r, media.dims)?;
            let audio_mode = if mute { AudioMode::Mute } else { AudioMode::Auto };
            append_audio_warnings(&mut media, audio_mode, schedule.encoded_duration);
            let prep = prepare_tracks(&mut reader, &tuning, Some(media.dims), media.dur, fps_r, fps_src)?;
            append_cursor_input_paths(&prep.cursor_registry, &mut reads);
            check_path_collisions(&writes, &reads)?;
            let cursors = CursorSprites::load(&prep.cursor_registry)?;

            let pf = analyze_timeline(&prep.events, prep.pointer_track.as_ref(), &prep.camera_track, &schedule, prep.policy.clone(), &media.manifest_issues, media.source_end_sec, &media.extra_warnings);
            if let Some(rp) = &report { write_report_file(rp, &pf)?; }
            emit_warnings_stderr(&pf);
            if strict && pf.has_critical_warnings {
                return Ok(1);
            }

            let (audio_spec, audio_strategy) = match &media.source {
                MediaSource::Video { path, meta } => plan_audio_mux(path, meta, audio_mode, schedule.encoded_duration),
                _ => (None, if mute { "muted".into() } else { "none".into() }),
            };

            let mut summary = render_video_stream(
                media.source.as_video_source(media.dims), &out, &schedule,
                prep.pointer_track.as_ref(), &prep.camera_track, prep.cursor_scale, &cursors, audio_spec.as_ref(),
            )?;
            summary.audio_strategy = audio_strategy;
            summary.policy = Some(prep.policy);
            summary.warnings_count = pf.diagnostics.iter().filter(|d| !d.code.is_info()).count();
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            Ok(0)
        }
        Cmd::Verify { video } => {
            let report = verify_video(&video)?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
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
