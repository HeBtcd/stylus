use crate::camera::CameraTrack;
use crate::model::{MAX_FPS, MAX_FRAMES, NonNeg, PosF64, StylusError, TimedFrame, ValidDims};
use crate::pointer::{PointerTrack, PointerVisualKey};
use crate::render::{blank_canvas, composite_frame_into, rgba_to_yuv420p_into};
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, mpsc};

const PIPE_BUFFER_BYTES: usize = 1 << 20;
const PIPE_QUEUE_DEPTH: usize = 2;
const POOL_SIZE: usize = 4;
const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderStats {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub frames: usize,
    pub unique_renders: usize,
    pub duration: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderSummary {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub frames: usize,
    pub unique_renders: usize,
    pub duration: f64,
    pub out: PathBuf,
}

pub enum VideoSource<'a> {
    TimedFrames { frames: &'a [TimedFrame] },
    Blank { dims: ValidDims, duration: NonNeg },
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

struct FfmpegSink {
    child: Child,
    writer: BufWriter<ChildStdin>,
}

impl FfmpegSink {
    fn spawn(out_path: &Path, dst: ValidDims, fps: PosF64) -> Result<Self, StylusError> {
        if let Some(parent) = out_path.parent() && !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
        let mut child = Command::new("ffmpeg")
            .args([
                "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "yuv420p",
                "-s", &format!("{}x{}", dst.w, dst.h), "-r", &format!("{:.6}", fps.get()), "-i", "pipe:0",
                "-c:v", "libx264", "-preset", "ultrafast", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
            ])
            .arg(out_path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped())
            .spawn().map_err(|e| StylusError::Ffmpeg(e.to_string()))?;
        let stdin = child.stdin.take().ok_or_else(|| StylusError::Ffmpeg("missing stdin".into()))?;
        Ok(Self { child, writer: BufWriter::with_capacity(PIPE_BUFFER_BYTES, stdin) })
    }
}

impl FrameSink for FfmpegSink {
    fn write_yuv420p(&mut self, frame: &[u8]) -> Result<(), StylusError> {
        self.writer.write_all(frame).map_err(StylusError::Io)
    }

    fn finish(mut self) -> Result<(), StylusError> {
        self.writer.flush().map_err(StylusError::Io)?;
        drop(self.writer);
        let out = self.child.wait_with_output().map_err(StylusError::Io)?;
        if !out.status.success() {
            return Err(StylusError::Ffmpeg(String::from_utf8_lossy(&out.stderr).trim().into()));
        }
        Ok(())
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
    frames.partition_point(|f| f.t.get() <= t.get()).saturating_sub(1)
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

fn check_quota(fps: PosF64, duration: NonNeg) -> Result<usize, StylusError> {
    if fps.get() > MAX_FPS {
        return Err(StylusError::Quota(format!("fps {} > {MAX_FPS}", fps.get())));
    }
    let raw = (duration.get() * fps.get()).round();
    if !raw.is_finite() || raw > MAX_FRAMES as f64 {
        return Err(StylusError::Quota(format!("frames {raw} > {MAX_FRAMES}")));
    }
    Ok(raw.max(1.0) as usize)
}

#[allow(clippy::too_many_arguments)]
pub fn render_to_sink<S: FrameSink>(
    source: VideoSource<'_>, mut sink: S, fps: PosF64,
    pointer_track: Option<&PointerTrack>, camera_track: &CameraTrack, cursor_scale: PosF64,
    src_dims: ValidDims, duration: NonNeg,
) -> Result<RenderStats, StylusError> {
    let total = check_quota(fps, duration)?;
    let dst = src_dims.even_for_video();
    let yuv_bytes = dst.yuv420p_bytes();
    let mut frames_written = 0usize;
    let mut unique_renders = 0usize;

    let stream_res: Result<(), StylusError> = std::thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel::<Arc<Vec<u8>>>(PIPE_QUEUE_DEPTH);
        let (ret_tx, ret_rx) = mpsc::sync_channel::<Vec<u8>>(POOL_SIZE);
        let mut pool: Vec<Vec<u8>> = (0..POOL_SIZE).map(|_| vec![0u8; yuv_bytes]).collect();

        let writer_handle = scope.spawn(move || -> Result<(), StylusError> {
            for arc_buf in rx {
                sink.write_yuv420p(&arc_buf)?;
                if let Ok(vec) = Arc::try_unwrap(arc_buf) { let _ = ret_tx.try_send(vec); }
            }
            sink.finish()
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
                    composite_frame_into(src_rgba, sd, dst, pf.as_ref(), vp, cursor_scale, &mut rgba_scratch);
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
                        let t = NonNeg::try_new(idx as f64 / fps.get()).unwrap_or(NonNeg::ZERO);
                        let fidx = timed_frame_index_at(frames, t).min(frames.len() - 1);
                        if cached.as_ref().is_none_or(|(ci, _)| *ci != fidx) {
                            cached = Some((fidx, load_png_rgba(&frames[fidx].path, src_dims)?));
                        }
                        emit(fidx, &cached.as_ref().unwrap().1, src_dims, t)?;
                    }
                }
                VideoSource::Blank { dims, duration: _ } => {
                    let blank = blank_canvas(dims);
                    for idx in 0..total {
                        let t = NonNeg::try_new(idx as f64 / fps.get()).unwrap_or(NonNeg::ZERO);
                        emit(0, &blank, dims, t)?;
                    }
                }
            }
            Ok(())
        })();

        drop(tx);
        let write_res = writer_handle.join().map_err(|_| StylusError::Ffmpeg("writer panicked".into()))?;
        produce_res?;
        write_res
    });

    stream_res?;
    Ok(RenderStats {
        width: dst.w,
        height: dst.h,
        fps: fps.get(),
        frames: frames_written,
        unique_renders,
        duration: frames_written as f64 / fps.get(),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn render_video_stream(
    source: VideoSource<'_>, out_path: &Path, fps: PosF64,
    pointer_track: Option<&PointerTrack>, camera_track: &CameraTrack, cursor_scale: PosF64,
    src_dims: ValidDims, duration: NonNeg,
) -> Result<RenderSummary, StylusError> {
    check_quota(fps, duration)?;
    let sink = FfmpegSink::spawn(out_path, src_dims.even_for_video(), fps)?;
    let stats = render_to_sink(source, sink, fps, pointer_track, camera_track, cursor_scale, src_dims, duration)?;
    Ok(RenderSummary {
        width: stats.width,
        height: stats.height,
        fps: stats.fps,
        frames: stats.frames,
        unique_renders: stats.unique_renders,
        duration: stats.duration,
        out: out_path.to_path_buf(),
    })
}
