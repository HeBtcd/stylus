use crate::camera::CameraTrack;
use crate::model::MotionConfig;
use crate::render::{blank_canvas, composite_frame};
use crate::track::PointerTrack;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RenderSummary {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub frames: usize,
    pub duration: f64,
    pub out: PathBuf,
}

pub enum VideoSource<'a> {
    Video(&'a Path),
    Frames {
        paths: &'a [PathBuf],
        step_duration: f64,
    },
    Blank {
        width: u32,
        height: u32,
        duration: f64,
    },
}

pub fn collect_frame_sequence(dir: &Path) -> Result<(Vec<PathBuf>, u32, u32)> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("read frames dir {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .collect();
    paths.sort();
    let first = paths
        .first()
        .with_context(|| format!("no PNG frames found in {}", dir.display()))?;
    let pm = tiny_skia::Pixmap::load_png(first)
        .with_context(|| format!("decode PNG frame {}", first.display()))?;
    Ok((paths, pm.width(), pm.height()))
}

pub fn load_png_rgba(path: &Path, expected_w: u32, expected_h: u32) -> Result<Vec<u8>> {
    let pm = tiny_skia::Pixmap::load_png(path)
        .with_context(|| format!("decode PNG frame {}", path.display()))?;
    if pm.width() != expected_w || pm.height() != expected_h {
        bail!(
            "frame {} has dimensions {}x{}, expected {}x{}",
            path.display(),
            pm.width(),
            pm.height(),
            expected_w,
            expected_h
        );
    }
    Ok(pm.take())
}

fn parse_rate(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some((num_s, den_s)) = trimmed.split_once('/') {
        let num = num_s.parse::<f64>().ok()?;
        let den = den_s.parse::<f64>().ok()?;
        if den > 0.0 && num.is_finite() && den.is_finite() && num > 0.0 {
            return Some(num / den);
        }
        None
    } else {
        let v = trimmed.parse::<f64>().ok()?;
        if v.is_finite() && v > 0.0 {
            Some(v)
        } else {
            None
        }
    }
}

pub fn probe_video(path: &Path) -> Result<VideoInfo> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,r_frame_rate,avg_frame_rate,duration",
            "-show_entries",
            "format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .with_context(|| format!("run ffprobe on {}", path.display()))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("ffprobe failed on {}: {}", path.display(), err.trim());
    }

    let doc: Value = serde_json::from_slice(&output.stdout).context("parse ffprobe JSON")?;
    let stream = doc
        .get("streams")
        .and_then(Value::as_array)
        .and_then(|s| s.first())
        .context("ffprobe returned no video stream")?;

    let width = stream
        .get("width")
        .and_then(Value::as_u64)
        .filter(|&w| w > 0)
        .context("missing video width")? as u32;
    let height = stream
        .get("height")
        .and_then(Value::as_u64)
        .filter(|&h| h > 0)
        .context("missing video height")? as u32;

    let fps = stream
        .get("avg_frame_rate")
        .and_then(Value::as_str)
        .and_then(parse_rate)
        .or_else(|| {
            stream
                .get("r_frame_rate")
                .and_then(Value::as_str)
                .and_then(parse_rate)
        })
        .unwrap_or(60.0);

    let parse_dur = |v: Option<&Value>| -> Option<f64> {
        match v {
            Some(Value::String(s)) => s.parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0),
            Some(Value::Number(n)) => n.as_f64().filter(|d| d.is_finite() && *d >= 0.0),
            _ => None,
        }
    };

    let duration = parse_dur(stream.get("duration"))
        .or_else(|| parse_dur(doc.get("format").and_then(|f| f.get("duration"))))
        .unwrap_or(0.0);

    Ok(VideoInfo {
        width,
        height,
        fps,
        duration,
    })
}

pub fn extract_video_frame(path: &Path, at: f64, info: &VideoInfo) -> Result<Vec<u8>> {
    let expected = info.width as usize * info.height as usize * 4;
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &format!("{at:.6}"), "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ])
        .output()
        .with_context(|| format!("extract frame from {}", path.display()))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        bail!("ffmpeg frame extraction failed: {}", err.trim());
    }
    if output.stdout.len() < expected {
        bail!(
            "extracted frame truncated: expected {} bytes, got {}",
            expected,
            output.stdout.len()
        );
    }
    Ok(output.stdout[..expected].to_vec())
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> Result<bool> {
    let mut offset = 0;
    while offset < buf.len() {
        match reader.read(&mut buf[offset..]) {
            Ok(0) => {
                if offset == 0 {
                    return Ok(false);
                }
                bail!("unexpected EOF mid-frame ({offset}/{} bytes)", buf.len());
            }
            Ok(n) => offset += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e).context("read decoded video frame"),
        }
    }
    Ok(true)
}

fn spawn_encoder(
    out_path: &Path,
    dst_w: u32,
    dst_h: u32,
    fps: f64,
    audio_source: Option<&Path>,
) -> Result<std::process::Child> {
    let is_webm = out_path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"));

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-v",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{dst_w}x{dst_h}"),
        "-r",
        &format!("{fps:.6}"),
        "-i",
        "pipe:0",
    ]);

    if let Some(src) = audio_source {
        cmd.arg("-i").arg(src);
        cmd.args(["-map", "0:v:0", "-map", "1:a?", "-shortest"]);
    }

    if is_webm {
        cmd.args([
            "-c:v",
            "libvpx-vp9",
            "-crf",
            "24",
            "-b:v",
            "0",
            "-pix_fmt",
            "yuv420p",
        ]);
        if audio_source.is_some() {
            cmd.args(["-c:a", "libopus"]);
        }
    } else {
        cmd.args([
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "18",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ]);
        if audio_source.is_some() {
            cmd.args(["-c:a", "aac"]);
        }
    }

    cmd.arg(out_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    cmd.spawn()
        .with_context(|| format!("spawn ffmpeg encoder for {}", out_path.display()))
}

#[allow(clippy::too_many_arguments)]
pub fn render_video_stream(
    source: VideoSource<'_>,
    out_path: &Path,
    fps_override: Option<f64>,
    pointer_track: &PointerTrack,
    camera_track: &CameraTrack,
    motion: &MotionConfig,
    src_w: u32,
    src_h: u32,
    src_fps: f64,
    duration: f64,
) -> Result<RenderSummary> {
    let fps = fps_override.unwrap_or(src_fps);
    let dst_w = (src_w & !1).max(2);
    let dst_h = (src_h & !1).max(2);

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent dir {}", parent.display()))?;
    }

    let audio_src = match source {
        VideoSource::Video(p) => Some(p),
        VideoSource::Frames { .. } | VideoSource::Blank { .. } => None,
    };

    let mut encoder = spawn_encoder(out_path, dst_w, dst_h, fps, audio_src)?;
    let mut enc_stdin = encoder.stdin.take().context("open ffmpeg encoder stdin")?;

    let mut frames_written = 0usize;

    let stream_res: Result<()> = (|| {
        match source {
            VideoSource::Video(in_path) => {
                let mut decoder = Command::new("ffmpeg")
                    .args(["-v", "error", "-i"])
                    .arg(in_path)
                    .args([
                        "-vf",
                        &format!("fps={fps:.6}"),
                        "-f",
                        "rawvideo",
                        "-pix_fmt",
                        "rgba",
                        "pipe:1",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .with_context(|| format!("spawn ffmpeg decoder for {}", in_path.display()))?;

                let mut dec_stdout = decoder
                    .stdout
                    .take()
                    .context("open ffmpeg decoder stdout")?;
                let mut frame_buf = vec![0u8; src_w as usize * src_h as usize * 4];

                let dec_loop_res: Result<()> = (|| {
                    while read_exact_or_eof(&mut dec_stdout, &mut frame_buf)? {
                        let t = frames_written as f64 / fps;
                        let pf = pointer_track.evaluate(t);
                        let cf = camera_track.evaluate(t);
                        let pixmap = composite_frame(
                            &frame_buf,
                            src_w,
                            src_h,
                            dst_w,
                            dst_h,
                            pf.as_ref(),
                            &cf,
                            motion,
                            fps,
                        );
                        enc_stdin
                            .write_all(pixmap.data())
                            .context("write composited frame to ffmpeg encoder")?;
                        frames_written += 1;
                    }
                    Ok(())
                })();

                drop(dec_stdout);
                let dec_out = decoder
                    .wait_with_output()
                    .context("wait for ffmpeg decoder")?;
                dec_loop_res?;
                if !dec_out.status.success() {
                    let err = String::from_utf8_lossy(&dec_out.stderr);
                    bail!("ffmpeg decoder failed: {}", err.trim());
                }
            }
            VideoSource::Frames {
                paths,
                step_duration,
            } => {
                let total = (duration * fps).round().max(1.0) as usize;
                let mut cached_idx: Option<usize> = None;
                let mut cached_buf: Vec<u8> = Vec::new();
                for idx in 0..total {
                    let t = idx as f64 / fps;
                    let frame_idx =
                        ((t / step_duration).floor().max(0.0) as usize).min(paths.len() - 1);
                    if cached_idx != Some(frame_idx) {
                        cached_buf = load_png_rgba(&paths[frame_idx], src_w, src_h)?;
                        cached_idx = Some(frame_idx);
                    }
                    let pf = pointer_track.evaluate(t);
                    let cf = camera_track.evaluate(t);
                    let pixmap = composite_frame(
                        &cached_buf,
                        src_w,
                        src_h,
                        dst_w,
                        dst_h,
                        pf.as_ref(),
                        &cf,
                        motion,
                        fps,
                    );
                    enc_stdin
                        .write_all(pixmap.data())
                        .context("write composited frame to ffmpeg encoder")?;
                    frames_written += 1;
                }
            }
            VideoSource::Blank {
                width,
                height,
                duration: blank_dur,
            } => {
                let blank = blank_canvas(width, height);
                let total = (blank_dur * fps).round().max(1.0) as usize;
                for idx in 0..total {
                    let t = idx as f64 / fps;
                    let pf = pointer_track.evaluate(t);
                    let cf = camera_track.evaluate(t);
                    let pixmap = composite_frame(
                        &blank,
                        width,
                        height,
                        dst_w,
                        dst_h,
                        pf.as_ref(),
                        &cf,
                        motion,
                        fps,
                    );
                    enc_stdin
                        .write_all(pixmap.data())
                        .context("write blank composited frame to ffmpeg encoder")?;
                    frames_written += 1;
                }
            }
        }
        Ok(())
    })();

    drop(enc_stdin);
    let enc_out = encoder
        .wait_with_output()
        .context("wait for ffmpeg encoder")?;
    stream_res?;
    if !enc_out.status.success() {
        let err = String::from_utf8_lossy(&enc_out.stderr);
        bail!("ffmpeg encoder failed: {}", err.trim());
    }

    let rendered_duration = if frames_written > 0 {
        frames_written as f64 / fps
    } else {
        duration
    };

    Ok(RenderSummary {
        width: dst_w,
        height: dst_h,
        fps,
        frames: frames_written,
        duration: rendered_duration,
        out: out_path.to_path_buf(),
    })
}
