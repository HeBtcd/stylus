use crate::camera::CameraTrack;
use crate::media::{AudioMuxSpec, VideoDecoder, VideoMetadata, audio_bitrate_arg, finish_stderr, paths_refer_to_same_file, spawn_stderr_drain};
use crate::model::{FrameRate, NonNeg, OutputSchedule, PosF64, ResolvedPolicy, StylusError, TimedFrame, ValidDims};
use crate::pointer::{PointerTrack, PointerVisualKey};
use crate::render::{CursorSprites, blank_canvas, composite_frame_into, rgba_to_yuv420p_into};
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

const PIPE_BUFFER_BYTES: usize = 1 << 20;
const PIPE_QUEUE_DEPTH: usize = 2;
const POOL_SIZE: usize = 4;
const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;
const X264_CRF_ARG: &str = "18";

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderStats {
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub frames: usize,
    pub unique_renders: usize,
    pub duration: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderSummary {
    #[serde(flatten)]
    pub stats: RenderStats,
    pub out: PathBuf,
    pub audio_strategy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_video_stream: Option<usize>,
    pub schedule: OutputSchedule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ResolvedPolicy>,
    pub warnings_count: usize,
}

pub enum VideoSource<'a> {
    TimedFrames { frames: &'a [TimedFrame] },
    Blank { dims: ValidDims },
    Video { path: &'a Path, meta: &'a VideoMetadata },
}

pub trait FrameSink: Send {
    fn write_yuv420p(&mut self, frame: &[u8]) -> Result<(), StylusError>;
    fn finish(self) -> Result<(), StylusError>;
}

#[derive(Default)]
pub struct MemorySink {
    pub frame_count: usize,
    pub total_bytes: usize,
    pub frame_hashes: Vec<u64>,
    pub last_frame: Vec<u8>,
}

impl FrameSink for MemorySink {
    fn write_yuv420p(&mut self, frame: &[u8]) -> Result<(), StylusError> {
        let mut h = FNV_OFFSET;
        for &b in frame {
            h ^= b as u64;
            h = h.wrapping_mul(FNV_PRIME);
        }
        self.frame_count += 1;
        self.total_bytes += frame.len();
        self.frame_hashes.push(h);
        self.last_frame.resize(frame.len(), 0);
        self.last_frame.copy_from_slice(frame);
        Ok(())
    }

    fn finish(self) -> Result<(), StylusError> { Ok(()) }
}

impl FrameSink for &mut MemorySink {
    fn write_yuv420p(&mut self, frame: &[u8]) -> Result<(), StylusError> {
        MemorySink::write_yuv420p(self, frame)
    }

    fn finish(self) -> Result<(), StylusError> { Ok(()) }
}

struct FfmpegSink {
    child: Child,
    writer: Option<BufWriter<ChildStdin>>,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    stderr_handle: Option<JoinHandle<()>>,
    tmp_path: PathBuf,
    out_path: PathBuf,
    expected_frames: usize,
    frames_written: usize,
    committed: bool,
    waited: bool,
}

impl FfmpegSink {
    fn spawn(out_path: &Path, schedule: &OutputSchedule, audio: Option<&AudioMuxSpec>) -> Result<Self, StylusError> {
        if let Some(parent) = out_path.parent() && !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
        let parent = out_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let ext = out_path.extension().and_then(|s| s.to_str()).unwrap_or("mp4");
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".stylus_tmp_{}_{seq}.{ext}", std::process::id()));

        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "yuv420p",
            "-s", &format!("{}x{}", schedule.dst_dims.w, schedule.dst_dims.h),
            "-r", &schedule.fps.ffmpeg_arg(), "-i", "pipe:0",
        ]);
        if let Some(a) = audio {
            if let Some(ss) = a.seek_sec {
                cmd.args(["-ss", &format!("{ss:.6}")]);
            }
            if let Some(t) = a.read_duration_sec {
                cmd.args(["-t", &format!("{t:.6}")]);
            }
            cmd.arg("-i").arg(&a.input_path);
            cmd.args(["-map", "0:v:0", "-map", &format!("1:{}", a.stream_index)]);
            if a.copy_codec {
                cmd.args(["-c:a", "copy"]);
            } else {
                cmd.args(["-c:a", "aac", "-b:a", audio_bitrate_arg()]);
            }
        }
        cmd.args([
            "-c:v", "libx264", "-preset", "ultrafast", "-crf", X264_CRF_ARG,
            "-pix_fmt", "yuv420p", "-movflags", "+faststart",
        ]);
        cmd.arg(&tmp_path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| StylusError::Ffmpeg(e.to_string()))?;
        let stdin = child.stdin.take().ok_or_else(|| StylusError::Ffmpeg("missing stdin".into()))?;
        let stderr = child.stderr.take().ok_or_else(|| StylusError::Ffmpeg("missing stderr".into()))?;
        let (stderr_buf, stderr_handle) = spawn_stderr_drain(stderr);
        Ok(Self {
            child,
            writer: Some(BufWriter::with_capacity(PIPE_BUFFER_BYTES, stdin)),
            stderr_buf,
            stderr_handle: Some(stderr_handle),
            tmp_path,
            out_path: out_path.to_path_buf(),
            expected_frames: schedule.frame_count,
            frames_written: 0,
            committed: false,
            waited: false,
        })
    }
}

impl FrameSink for FfmpegSink {
    fn write_yuv420p(&mut self, frame: &[u8]) -> Result<(), StylusError> {
        let w = self.writer.as_mut().ok_or_else(|| StylusError::Ffmpeg("encoder stdin closed".into()))?;
        w.write_all(frame).map_err(StylusError::Io)?;
        self.frames_written += 1;
        Ok(())
    }

    fn finish(mut self) -> Result<(), StylusError> {
        if self.frames_written != self.expected_frames {
            return Err(StylusError::Ffmpeg(format!("incomplete frame stream ({}/{})", self.frames_written, self.expected_frames)));
        }
        if let Some(mut w) = self.writer.take() {
            w.flush().map_err(StylusError::Io)?;
        }
        let status = self.child.wait().map_err(StylusError::Io)?;
        self.waited = true;
        let err_msg = match self.stderr_handle.take() {
            Some(h) => finish_stderr(&self.stderr_buf, h),
            None => String::new(),
        };
        if !status.success() {
            let _ = std::fs::remove_file(&self.tmp_path);
            return Err(StylusError::Ffmpeg(if err_msg.is_empty() { "ffmpeg encoder exited non-zero".into() } else { err_msg }));
        }
        std::fs::rename(&self.tmp_path, &self.out_path).map_err(StylusError::Io)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for FfmpegSink {
    fn drop(&mut self) {
        self.writer.take();
        if !self.waited {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.waited = true;
        }
        if let Some(h) = self.stderr_handle.take() {
            let _ = h.join();
        }
        if !self.committed {
            let _ = std::fs::remove_file(&self.tmp_path);
        }
    }
}

pub fn collect_frame_sequence(dir: &Path, step_duration: PosF64) -> Result<(Vec<TimedFrame>, ValidDims), StylusError> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_file() && p.extension().and_then(|s| s.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png")))
        .collect();
    paths.sort();
    let first = paths.first().ok_or_else(|| StylusError::Validation(vec!["frames dir has no png".into()]))?;
    let pm = tiny_skia::Pixmap::load_png(first).map_err(|e| StylusError::Png(e.to_string()))?;
    let dims = ValidDims::try_new(pm.width(), pm.height())?;
    let mut frames = Vec::with_capacity(paths.len());
    for (i, path) in paths.into_iter().enumerate() {
        let t = NonNeg::try_new(i as f64 * step_duration.get()).ok_or_else(|| StylusError::Validation(vec!["frame timestamp invalid".into()]))?;
        frames.push(TimedFrame { t, path });
    }
    Ok((frames, dims))
}

pub fn collect_timed_frames(frames: &[TimedFrame]) -> Result<ValidDims, StylusError> {
    let first = frames.first().ok_or_else(|| StylusError::Validation(vec!["manifest empty".into()]))?;
    let pm = tiny_skia::Pixmap::load_png(&first.path).map_err(|e| StylusError::Png(e.to_string()))?;
    ValidDims::try_new(pm.width(), pm.height())
}

pub fn timed_frame_index_at(frames: &[TimedFrame], t: NonNeg) -> usize {
    frames.partition_point(|f| f.t.get() <= t.get() + 1e-9).saturating_sub(1)
}

pub fn load_png_rgba(path: &Path, expected: ValidDims) -> Result<Vec<u8>, StylusError> {
    let pm = tiny_skia::Pixmap::load_png(path).map_err(|e| StylusError::Png(e.to_string()))?;
    let got = ValidDims::try_new(pm.width(), pm.height())?;
    if got != expected {
        return Err(StylusError::Validation(vec![format!("{} is {}x{}, expected {}x{}", path.display(), got.w, got.h, expected.w, expected.h)]));
    }
    Ok(pm.take())
}

#[derive(PartialEq, Eq)]
struct FrameKey {
    src_id: usize,
    viewport: [u64; 4],
    pointer: Option<PointerVisualKey>,
}

pub fn render_to_sink<S: FrameSink>(
    source: VideoSource<'_>, mut sink: S, schedule: &OutputSchedule,
    pointer_track: Option<&PointerTrack>, camera_track: &CameraTrack, cursor_scale: PosF64,
    cursors: &CursorSprites,
) -> Result<RenderStats, StylusError> {
    let total = schedule.frame_count;
    let src_dims = schedule.src_dims;
    let dst = schedule.dst_dims;
    let yuv_bytes = dst.yuv420p_bytes();
    let mut frames_written = 0usize;
    let mut unique_renders = 0usize;

    let stream_res: Result<(), StylusError> = std::thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel::<Arc<Vec<u8>>>(PIPE_QUEUE_DEPTH);
        let (ret_tx, ret_rx) = mpsc::sync_channel::<Vec<u8>>(POOL_SIZE);
        let mut pool: Vec<Vec<u8>> = (0..POOL_SIZE).map(|_| vec![0u8; yuv_bytes]).collect();

        let writer_handle = scope.spawn(move || -> Result<S, StylusError> {
            for arc_buf in rx {
                sink.write_yuv420p(&arc_buf)?;
                if let Ok(vec) = Arc::try_unwrap(arc_buf) { let _ = ret_tx.try_send(vec); }
            }
            Ok(sink)
        });

        let produce_res: Result<(), StylusError> = (|| {
            let mut rgba_scratch = Vec::with_capacity(dst.rgba_bytes());
            let mut prev_key: Option<FrameKey> = None;
            let mut last_yuv: Option<Arc<Vec<u8>>> = None;

            let mut emit = |src_id: usize, src_rgba: &[u8], sd: ValidDims, t: NonNeg| -> Result<(), StylusError> {
                let pf = pointer_track.and_then(|tr| tr.evaluate(t));
                let cf = camera_track.evaluate(t);
                let vp = cf.viewport();
                let key = FrameKey { src_id, viewport: vp.bits(), pointer: pf.as_ref().map(|p| p.visual_key()) };
                let arc_to_send = if prev_key.as_ref() == Some(&key) && let Some(cached) = &last_yuv {
                    Arc::clone(cached)
                } else {
                    if let Some(old) = last_yuv.take() && let Ok(vec) = Arc::try_unwrap(old) { pool.push(vec); }
                    while let Ok(vec) = ret_rx.try_recv() { pool.push(vec); }
                    let mut yuv = pool.pop().unwrap_or_else(|| vec![0u8; yuv_bytes]);
                    composite_frame_into(src_rgba, sd, dst, pf.as_ref(), vp, cursor_scale, cursors, &mut rgba_scratch);
                    rgba_to_yuv420p_into(&rgba_scratch, dst, &mut yuv);
                    let arc = Arc::new(yuv);
                    last_yuv = Some(Arc::clone(&arc));
                    prev_key = Some(key);
                    unique_renders += 1;
                    arc
                };
                tx.send(arc_to_send).map_err(|_| StylusError::Ffmpeg("sink closed early".into()))?;
                frames_written += 1;
                Ok(())
            };

            match source {
                VideoSource::TimedFrames { frames } => {
                    let mut cached: Option<(usize, Vec<u8>)> = None;
                    for idx in 0..total {
                        let t = schedule.fps.frame_time(idx);
                        let fidx = timed_frame_index_at(frames, t).min(frames.len() - 1);
                        if cached.as_ref().is_none_or(|(ci, _)| *ci != fidx) {
                            cached = Some((fidx, load_png_rgba(&frames[fidx].path, src_dims)?));
                        }
                        emit(fidx, &cached.as_ref().unwrap().1, src_dims, t)?;
                    }
                }
                VideoSource::Blank { dims } => {
                    let blank = blank_canvas(dims);
                    for idx in 0..total {
                        let t = schedule.fps.frame_time(idx);
                        emit(0, &blank, dims, t)?;
                    }
                }
                VideoSource::Video { path, meta } => {
                    let mut decoder = VideoDecoder::open(path, meta)?;
                    for idx in 0..total {
                        let t = schedule.fps.frame_time(idx);
                        let src_idx = meta.frame_index_for_output(idx, schedule.fps);
                        let frame_rgba = decoder.advance_to(src_idx)?;
                        emit(src_idx, frame_rgba, src_dims, t)?;
                    }
                    let _ = decoder;
                }
            }
            Ok(())
        })();

        drop(tx);
        let sink_res = writer_handle.join().map_err(|_| StylusError::Ffmpeg("writer panicked".into()))?;
        match (produce_res, sink_res) {
            (Ok(()), Ok(sink)) => sink.finish(),
            (Err(StylusError::Ffmpeg(msg)), Err(w_err)) if msg == "sink closed early" => Err(w_err),
            (Err(p_err), _) => Err(p_err),
            (Ok(()), Err(w_err)) => Err(w_err),
        }
    });

    stream_res?;
    Ok(RenderStats {
        width: dst.w,
        height: dst.h,
        fps: schedule.fps,
        frames: frames_written,
        unique_renders,
        duration: schedule.encoded_duration.get(),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn render_video_stream(
    source: VideoSource<'_>, out_path: &Path, schedule: &OutputSchedule,
    pointer_track: Option<&PointerTrack>, camera_track: &CameraTrack, cursor_scale: PosF64,
    cursors: &CursorSprites, audio: Option<&AudioMuxSpec>,
) -> Result<RenderSummary, StylusError> {
    if let VideoSource::Video { path, .. } = source && paths_refer_to_same_file(path, out_path) {
        return Err(StylusError::Cli("output path must differ from input video path".into()));
    }
    let audio_strategy = audio.map_or_else(|| "none".into(), |a| a.strategy.clone());
    let selected_video_stream = match source {
        VideoSource::Video { meta, .. } => Some(meta.stream_index),
        _ => None,
    };
    let sink = FfmpegSink::spawn(out_path, schedule, audio)?;
    let stats = render_to_sink(source, sink, schedule, pointer_track, camera_track, cursor_scale, cursors)?;
    Ok(RenderSummary {
        stats,
        out: out_path.to_path_buf(),
        audio_strategy,
        selected_video_stream,
        schedule: *schedule,
        policy: None,
        warnings_count: 0,
    })
}
