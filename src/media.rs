use crate::model::{DEFAULT_FPS, EPS, FrameRate, MAX_FRAMES, NonNeg, StylusError, ValidDims};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

const MAX_STDERR_BYTES: usize = 64 * 1024;
const MAX_PACKETS_LIMIT: usize = MAX_FRAMES * 8;
const ROTATION_TOL_DEG: f64 = 0.01;
const FULL_TURN_DEG: f64 = 360.0;
const VFR_ABS_TOL_SEC: f64 = 0.002;
const VFR_REL_TOL: f64 = 0.02;
const AUDIO_SYNC_EPS_SEC: f64 = 0.001;
const AAC_FRAME_SAMPLES: f64 = 1024.0;
const AAC_REF_RATE_HZ: f64 = 44_100.0;
const AUDIO_TRIM_TOL_SEC: f64 = 1.5 * AAC_FRAME_SAMPLES / AAC_REF_RATE_HZ;
const AAC_BITRATE_ARG: &str = "192k";
const PTS_EPS_SEC: f64 = 1e-6;
const CFR_JITTER_EPS_SEC: f64 = 1e-4;
const CFR_TB_PERIOD_RATIO: f64 = 0.25;

static ATOMIC_TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioMode { Auto, Mute }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    pub stream_index: usize,
    pub codec_name: String,
    pub start_pts_sec: f64,
    pub duration_sec: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoMetadata {
    pub stream_index: usize,
    pub codec_name: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Option<FrameRate>,
    pub is_verified_cfr: bool,
    pub is_vfr: bool,
    pub first_pts_sec: f64,
    pub rel_pts_sec: Vec<f64>,
    pub format_start_time_sec: Option<f64>,
    pub format_duration_sec: Option<f64>,
    pub effective_duration_sec: f64,
    pub audio: Option<AudioStreamInfo>,
    pub warnings: Vec<String>,
}

impl VideoMetadata {
    pub fn dims(&self) -> ValidDims {
        ValidDims::try_new(self.width, self.height).unwrap()
    }

    pub fn frame_index_for_output(&self, out_idx: usize, out_fps: FrameRate) -> usize {
        if self.rel_pts_sec.is_empty() { return 0; }
        if self.is_verified_cfr && let Some(src_fps) = self.frame_rate {
            let num = out_idx as u128 * out_fps.den as u128 * src_fps.num as u128;
            let den = out_fps.num as u128 * src_fps.den as u128;
            return ((num / den) as usize).min(self.rel_pts_sec.len() - 1);
        }
        self.frame_index_at(out_fps.frame_time(out_idx))
    }

    fn frame_index_at(&self, t: NonNeg) -> usize {
        if self.rel_pts_sec.is_empty() { return 0; }
        self.rel_pts_sec.partition_point(|&p| p <= t.get() + PTS_EPS_SEC).saturating_sub(1)
    }
}

#[derive(Debug, Clone)]
pub struct AudioMuxSpec {
    pub input_path: PathBuf,
    pub stream_index: usize,
    pub strategy: String,
    pub copy_codec: bool,
    pub seek_sec: Option<f64>,
    pub read_duration_sec: Option<f64>,
    pub trimmed_tail: bool,
}

pub fn plan_audio_mux(path: &Path, meta: &VideoMetadata, mode: AudioMode, encoded_duration: NonNeg) -> (Option<AudioMuxSpec>, String) {
    if mode == AudioMode::Mute { return (None, "muted".into()); }
    let Some(audio) = &meta.audio else { return (None, "none".into()); };
    let enc_dur = encoded_duration.get();
    let rel_start = audio.start_pts_sec - meta.first_pts_sec;
    if rel_start >= enc_dur - AUDIO_SYNC_EPS_SEC {
        return (None, "trimmed_out".into());
    }
    let fmt_start = meta.format_start_time_sec.unwrap_or_else(|| meta.first_pts_sec.min(audio.start_pts_sec));
    let seek_raw = (meta.first_pts_sec - fmt_start).max(0.0);
    let seek_sec = (seek_raw > AUDIO_SYNC_EPS_SEC).then_some(seek_raw);
    let read_dur = (enc_dur - rel_start.max(0.0)).max(0.0);
    let audio_exceeds_video = match audio.duration_sec {
        Some(adur) => (rel_start + adur) > enc_dur + AUDIO_TRIM_TOL_SEC,
        None => meta.format_duration_sec
            .map(|fd| fmt_start + fd - meta.first_pts_sec)
            .is_none_or(|end_rel| end_rel > enc_dur + AUDIO_TRIM_TOL_SEC),
    };
    let video_trimmed = enc_dur + VFR_ABS_TOL_SEC < meta.effective_duration_sec;
    let copy_ok = seek_sec.is_none() && !video_trimmed && !audio_exceeds_video && audio.codec_name == "aac";
    if copy_ok {
        return (
            Some(AudioMuxSpec {
                input_path: path.to_path_buf(),
                stream_index: audio.stream_index,
                strategy: "copy".into(),
                copy_codec: true,
                seek_sec: None,
                read_duration_sec: Some(read_dur),
                trimmed_tail: false,
            }),
            "copy".into(),
        );
    }
    (
        Some(AudioMuxSpec {
            input_path: path.to_path_buf(),
            stream_index: audio.stream_index,
            strategy: "transcode_aac".into(),
            copy_codec: false,
            seek_sec,
            read_duration_sec: Some(read_dur),
            trimmed_tail: audio_exceeds_video || video_trimmed,
        }),
        "transcode_aac".into(),
    )
}

pub fn audio_bitrate_arg() -> &'static str { AAC_BITRATE_ARG }

pub(crate) fn spawn_stderr_drain(stderr: impl Read + Send + 'static) -> (Arc<Mutex<Vec<u8>>>, JoinHandle<()>) {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let buf_clone = Arc::clone(&buf);
    let handle = std::thread::spawn(move || {
        let mut reader = stderr;
        let mut chunk = [0u8; 4096];
        while let Ok(n) = reader.read(&mut chunk) {
            if n == 0 { break; }
            let mut guard = buf_clone.lock().unwrap();
            let remain = MAX_STDERR_BYTES.saturating_sub(guard.len());
            if remain > 0 {
                guard.extend_from_slice(&chunk[..n.min(remain)]);
            }
        }
    });
    (buf, handle)
}

pub(crate) fn finish_stderr(buf: &Arc<Mutex<Vec<u8>>>, handle: JoinHandle<()>) -> String {
    let _ = handle.join();
    let guard = buf.lock().unwrap();
    String::from_utf8_lossy(&guard).trim().into()
}

fn parse_optional_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::String(s)) => s.parse::<f64>().ok().filter(|x| x.is_finite()),
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        _ => None,
    }
}

fn parse_rotation(stream: &Value) -> f64 {
    if let Some(rot) = stream.get("tags").and_then(|t| t.get("rotate")).and_then(|v| {
        v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64())
    }) {
        return rot;
    }
    if let Some(list) = stream.get("side_data_list").and_then(Value::as_array) {
        for item in list {
            if let Some(rot) = item.get("rotation").and_then(Value::as_f64) {
                return rot;
            }
        }
    }
    0.0
}

fn is_non_zero_rotation(deg: f64) -> bool {
    let m = deg.abs() % FULL_TURN_DEG;
    m > ROTATION_TOL_DEG && (FULL_TURN_DEG - m) > ROTATION_TOL_DEG
}

fn is_non_square_sar(sar: Option<&str>) -> bool {
    match sar.map(str::trim) {
        None | Some("") | Some("N/A") | Some("0:1") | Some("1:1") => false,
        Some(_) => true,
    }
}

fn parse_stream_fps(raw: Option<&str>) -> Option<FrameRate> {
    let s = raw?.trim();
    if s.is_empty() || s == "0/0" || s == "N/A" { return None; }
    FrameRate::parse(s).ok()
}

fn parse_time_base(raw: Option<&str>) -> Option<(u32, u32)> {
    let s = raw?.trim();
    let (ns, ds) = s.split_once('/')?;
    let (n, d) = (ns.trim().parse::<u32>().ok()?, ds.trim().parse::<u32>().ok()?);
    (n > 0 && d > 0).then_some((n, d))
}

struct PacketInfo {
    pts_sec: f64,
    dur_sec: Option<f64>,
}

fn read_video_packets(path: &Path, stream_index: usize) -> Result<Vec<PacketInfo>, StylusError> {
    let mut child = Command::new("ffprobe")
        .args([
            "-v", "error", "-select_streams", &format!("{stream_index}"),
            "-show_entries", "packet=pts_time,duration_time", "-of", "csv=p=0",
        ])
        .arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| StylusError::Ffmpeg(e.to_string()))?;

    let stdout = child.stdout.take().ok_or_else(|| StylusError::Ffmpeg("ffprobe missing stdout".into()))?;
    let stderr = child.stderr.take().ok_or_else(|| StylusError::Ffmpeg("ffprobe missing stderr".into()))?;
    let (err_buf, err_handle) = spawn_stderr_drain(stderr);

    let mut packets = Vec::new();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut read_err: Option<StylusError> = None;

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() { continue; }
                let mut parts = trimmed.split(',');
                let pts_s = parts.next().unwrap_or("").trim();
                let Ok(pts_sec) = pts_s.parse::<f64>() else {
                    read_err = Some(StylusError::Validation(vec![format!("missing or invalid packet PTS `{pts_s}`")]));
                    break;
                };
                if !pts_sec.is_finite() {
                    read_err = Some(StylusError::Validation(vec!["non-finite packet PTS".into()]));
                    break;
                }
                let dur_sec = parts.next().map(str::trim).filter(|s| !s.is_empty() && *s != "N/A")
                    .and_then(|s| s.parse::<f64>().ok()).filter(|d| d.is_finite() && *d > 0.0);
                packets.push(PacketInfo { pts_sec, dur_sec });
                if packets.len() > MAX_PACKETS_LIMIT {
                    read_err = Some(StylusError::Quota(format!("video packet count exceeds {MAX_PACKETS_LIMIT}")));
                    break;
                }
            }
            Err(e) => {
                read_err = Some(StylusError::Io(e));
                break;
            }
        }
    }

    drop(reader);
    if read_err.is_some() { let _ = child.kill(); }
    let status = child.wait().map_err(StylusError::Io)?;
    let err_msg = finish_stderr(&err_buf, err_handle);
    if let Some(err) = read_err { return Err(err); }
    if !status.success() {
        return Err(StylusError::Ffmpeg(if err_msg.is_empty() { "ffprobe packet scan failed".into() } else { err_msg }));
    }
    if packets.is_empty() {
        return Err(StylusError::Validation(vec!["video stream contains zero decodable packets".into()]));
    }
    packets.sort_by(|a, b| a.pts_sec.total_cmp(&b.pts_sec));
    Ok(packets)
}

fn verify_cfr_candidate(rel_pts_sec: &[f64], time_base: Option<(u32, u32)>, cand_fps: FrameRate) -> bool {
    if rel_pts_sec.len() <= 1 { return true; }
    let Some((tb_num, tb_den)) = time_base else { return false; };
    let tb_step = tb_num as f64 / tb_den as f64;
    let period = 1.0 / cand_fps.as_f64();
    if tb_step >= period * CFR_TB_PERIOD_RATIO { return false; }
    let tol = tb_step.max(CFR_JITTER_EPS_SEC);
    rel_pts_sec.iter().enumerate().all(|(k, &pts)| (pts - k as f64 * period).abs() <= tol)
}

pub fn probe_video(path: &Path) -> Result<VideoMetadata, StylusError> {
    if !path.is_file() {
        return Err(StylusError::Validation(vec![format!("video input not found: {}", path.display())]));
    }
    let output = Command::new("ffprobe")
        .args([
            "-v", "error",
            "-show_entries", "format=start_time,duration:stream=index,codec_type,codec_name,width,height,time_base,r_frame_rate,avg_frame_rate,sample_aspect_ratio,start_time,duration,nb_frames,side_data_list:stream_tags=rotate:stream_side_data=rotation",
            "-of", "json",
        ])
        .arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .output().map_err(|e| StylusError::Ffmpeg(e.to_string()))?;
    if !output.status.success() {
        return Err(StylusError::Ffmpeg(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    let doc: Value = serde_json::from_slice(&output.stdout).map_err(|e| StylusError::Parse(e.to_string()))?;
    let streams = doc.get("streams").and_then(Value::as_array)
        .ok_or_else(|| StylusError::Validation(vec!["ffprobe returned no streams".into()]))?;
    let fmt = doc.get("format");
    let format_start_time_sec = fmt.and_then(|f| parse_optional_f64(f.get("start_time")));
    let format_duration_sec = fmt.and_then(|f| parse_optional_f64(f.get("duration")));

    let video_streams: Vec<&Value> = streams.iter().filter(|s| s.get("codec_type").and_then(Value::as_str) == Some("video")).collect();
    if video_streams.is_empty() {
        return Err(StylusError::Validation(vec!["input contains no video stream".into()]));
    }
    let vs = video_streams[0];
    let stream_index = vs.get("index").and_then(Value::as_u64)
        .ok_or_else(|| StylusError::Validation(vec!["missing video stream index".into()]))? as usize;
    let mut warnings = Vec::new();
    if video_streams.len() > 1 {
        warnings.push(format!("input has {} video streams; selected stream index {stream_index}", video_streams.len()));
    }
    let width = vs.get("width").and_then(Value::as_u64).ok_or_else(|| StylusError::Validation(vec!["missing video width".into()]))? as u32;
    let height = vs.get("height").and_then(Value::as_u64).ok_or_else(|| StylusError::Validation(vec!["missing video height".into()]))? as u32;
    ValidDims::try_new(width, height)?;
    let time_base = parse_time_base(vs.get("time_base").and_then(Value::as_str));

    let rot = parse_rotation(vs);
    if is_non_zero_rotation(rot) {
        return Err(StylusError::Validation(vec![format!("rotated video ({rot} deg) is not supported; re-encode without rotation metadata")]));
    }
    let sar = vs.get("sample_aspect_ratio").and_then(Value::as_str);
    if is_non_square_sar(sar) {
        return Err(StylusError::Validation(vec![format!("non-square pixel aspect ratio ({}) is not supported", sar.unwrap_or(""))]));
    }

    let codec_name = vs.get("codec_name").and_then(Value::as_str).unwrap_or("unknown").to_string();
    let packets = read_video_packets(path, stream_index)?;
    let first_pts_sec = packets[0].pts_sec;
    let rel_pts_sec: Vec<f64> = packets.iter().map(|p| (p.pts_sec - first_pts_sec).max(0.0)).collect();

    let mut deltas: Vec<f64> = rel_pts_sec.windows(2).map(|w| w[1] - w[0]).filter(|&d| d > EPS).collect();
    deltas.sort_by(|a, b| a.total_cmp(b));
    let med_dt = (!deltas.is_empty()).then(|| deltas[deltas.len() / 2]);

    let r_fps = parse_stream_fps(vs.get("r_frame_rate").and_then(Value::as_str));
    let avg_fps = parse_stream_fps(vs.get("avg_frame_rate").and_then(Value::as_str));
    let est_fps = med_dt.and_then(|dt| FrameRate::from_f64(1.0 / dt).ok());
    let mut verified_fps = None;
    for cand in [r_fps, avg_fps, est_fps].into_iter().flatten() {
        if verify_cfr_candidate(&rel_pts_sec, time_base, cand) {
            verified_fps = Some(cand);
            break;
        }
    }

    let (is_verified_cfr, is_vfr, frame_rate, effective_duration_sec) = if let Some(cfr) = verified_fps {
        (true, false, Some(cfr), rel_pts_sec.len() as f64 / cfr.as_f64())
    } else {
        let delta_var = match med_dt {
            Some(med) if deltas.len() >= 2 => {
                let max_dev = deltas.iter().map(|d| (d - med).abs()).fold(0.0_f64, f64::max);
                max_dev > VFR_ABS_TOL_SEC && (max_dev / med) > VFR_REL_TOL
            }
            _ => false,
        };
        let last_frame_dur = packets.last().and_then(|p| p.dur_sec).or(med_dt).unwrap_or(1.0 / DEFAULT_FPS);
        (false, delta_var || rel_pts_sec.len() >= 2, None, rel_pts_sec.last().copied().unwrap_or(0.0) + last_frame_dur)
    };

    let audio = streams.iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"))
        .map(|a| AudioStreamInfo {
            stream_index: a.get("index").and_then(Value::as_u64).unwrap_or(1) as usize,
            codec_name: a.get("codec_name").and_then(Value::as_str).unwrap_or("unknown").into(),
            start_pts_sec: parse_optional_f64(a.get("start_time")).unwrap_or(0.0),
            duration_sec: parse_optional_f64(a.get("duration")),
        });

    Ok(VideoMetadata {
        stream_index,
        codec_name,
        width,
        height,
        frame_rate,
        is_verified_cfr,
        is_vfr,
        first_pts_sec,
        rel_pts_sec,
        format_start_time_sec,
        format_duration_sec,
        effective_duration_sec,
        audio,
        warnings,
    })
}

pub struct VideoDecoder {
    child: Child,
    stdout: Option<ChildStdout>,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    stderr_handle: Option<JoinHandle<()>>,
    frame_buf: Vec<u8>,
    current_idx: Option<usize>,
    finished: bool,
}

impl VideoDecoder {
    pub fn open(path: &Path, meta: &VideoMetadata) -> Result<Self, StylusError> {
        let mut child = Command::new("ffmpeg")
            .args([
                "-v", "error", "-i",
            ])
            .arg(path)
            .args([
                "-map", &format!("0:{}", meta.stream_index),
                "-fps_mode", "passthrough",
                "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e| StylusError::Ffmpeg(e.to_string()))?;
        let stdout = child.stdout.take().ok_or_else(|| StylusError::Ffmpeg("decoder missing stdout".into()))?;
        let stderr = child.stderr.take().ok_or_else(|| StylusError::Ffmpeg("decoder missing stderr".into()))?;
        let (stderr_buf, stderr_handle) = spawn_stderr_drain(stderr);
        Ok(Self {
            child,
            stdout: Some(stdout),
            stderr_buf,
            stderr_handle: Some(stderr_handle),
            frame_buf: vec![0u8; meta.dims().rgba_bytes()],
            current_idx: None,
            finished: false,
        })
    }

    pub fn advance_to(&mut self, target_idx: usize) -> Result<&[u8], StylusError> {
        if self.current_idx == Some(target_idx) {
            return Ok(&self.frame_buf);
        }
        if let Some(cur) = self.current_idx && target_idx < cur {
            return Err(StylusError::Ffmpeg(format!("non-monotonic decoder seek from {cur} to {target_idx}")));
        }
        let next_start = self.current_idx.map_or(0, |c| c + 1);
        let stdout = self.stdout.as_mut().ok_or_else(|| StylusError::Ffmpeg("decoder stdout closed".into()))?;
        for idx in next_start..=target_idx {
            let mut off = 0usize;
            while off < self.frame_buf.len() {
                match stdout.read(&mut self.frame_buf[off..]) {
                    Ok(0) => {
                        let detail = String::from_utf8_lossy(&self.stderr_buf.lock().unwrap()).trim().to_string();
                        let msg = if detail.is_empty() {
                            format!("unexpected EOF while decoding frame {idx} ({off}/{})", self.frame_buf.len())
                        } else {
                            format!("unexpected EOF while decoding frame {idx} ({off}/{}): {detail}", self.frame_buf.len())
                        };
                        return Err(StylusError::Ffmpeg(msg));
                    }
                    Ok(n) => off += n,
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e) => return Err(StylusError::Io(e)),
                }
            }
            self.current_idx = Some(idx);
        }
        Ok(&self.frame_buf)
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.stdout.take();
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.finished = true;
        }
        if let Some(h) = self.stderr_handle.take() {
            let _ = h.join();
        }
    }
}

pub fn extract_video_frames_by_indices(path: &Path, meta: &VideoMetadata, src_indices: &[usize]) -> Result<Vec<(usize, Vec<u8>)>, StylusError> {
    let mut indices = src_indices.to_vec();
    indices.sort_unstable();
    indices.dedup();
    let mut decoder = VideoDecoder::open(path, meta)?;
    let mut out = Vec::with_capacity(indices.len());
    for idx in indices {
        let data = decoder.advance_to(idx)?.to_vec();
        out.push((idx, data));
    }
    let _ = decoder;
    Ok(out)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerifyReport {
    pub path: String,
    pub codec_name: String,
    pub pix_fmt: String,
    pub width: u32,
    pub height: u32,
    pub r_frame_rate: String,
    pub avg_frame_rate: String,
    pub container_nb_frames: Option<u64>,
    pub decoded_frames: u64,
    pub duration_sec: Option<f64>,
    pub start_time_sec: Option<f64>,
    pub has_audio: bool,
    pub audio_codec: Option<String>,
    pub audio_start_time_sec: Option<f64>,
    pub audio_duration_sec: Option<f64>,
}

pub fn verify_video(path: &Path) -> Result<VerifyReport, StylusError> {
    if !path.is_file() {
        return Err(StylusError::Validation(vec![format!("video not found: {}", path.display())]));
    }
    let output = Command::new("ffprobe")
        .args([
            "-v", "error", "-count_packets", "-count_frames",
            "-show_entries", "format=duration:stream=index,codec_type,codec_name,pix_fmt,width,height,r_frame_rate,avg_frame_rate,nb_frames,nb_read_frames,start_time,duration",
            "-of", "json",
        ])
        .arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .output().map_err(|e| StylusError::Ffmpeg(e.to_string()))?;
    if !output.status.success() {
        return Err(StylusError::Ffmpeg(String::from_utf8_lossy(&output.stderr).trim().into()));
    }
    let doc: Value = serde_json::from_slice(&output.stdout).map_err(|e| StylusError::Parse(e.to_string()))?;
    let streams = doc.get("streams").and_then(Value::as_array)
        .ok_or_else(|| StylusError::Validation(vec!["no streams in video".into()]))?;
    let vs = streams.iter().find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video"))
        .ok_or_else(|| StylusError::Validation(vec!["no video stream found".into()]))?;
    let aus = streams.iter().find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"));

    let parse_u64 = |v: Option<&Value>| match v {
        Some(Value::String(s)) => s.parse::<u64>().ok(),
        Some(Value::Number(n)) => n.as_u64(),
        _ => None,
    };
    let decoded_frames = parse_u64(vs.get("nb_read_frames"))
        .ok_or_else(|| StylusError::Validation(vec!["ffprobe failed to count decoded video frames".into()]))?;

    Ok(VerifyReport {
        path: path.display().to_string(),
        codec_name: vs.get("codec_name").and_then(Value::as_str).unwrap_or("unknown").into(),
        pix_fmt: vs.get("pix_fmt").and_then(Value::as_str).unwrap_or("unknown").into(),
        width: vs.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
        height: vs.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
        r_frame_rate: vs.get("r_frame_rate").and_then(Value::as_str).unwrap_or("").into(),
        avg_frame_rate: vs.get("avg_frame_rate").and_then(Value::as_str).unwrap_or("").into(),
        container_nb_frames: parse_u64(vs.get("nb_frames")),
        decoded_frames,
        duration_sec: parse_optional_f64(vs.get("duration")).or_else(|| parse_optional_f64(doc.get("format").and_then(|f| f.get("duration")))),
        start_time_sec: parse_optional_f64(vs.get("start_time")),
        has_audio: aus.is_some(),
        audio_codec: aus.and_then(|a| a.get("codec_name")).and_then(Value::as_str).map(String::from),
        audio_start_time_sec: aus.and_then(|a| parse_optional_f64(a.get("start_time"))),
        audio_duration_sec: aus.and_then(|a| parse_optional_f64(a.get("duration"))),
    })
}

fn lexical_abs(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| path.to_path_buf(), |cwd| cwd.join(path))
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => { out.pop(); }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_canonical_with_tail(path: &Path) -> PathBuf {
    let abs = lexical_abs(path);
    if let Ok(canon) = std::fs::canonicalize(&abs) {
        return canon;
    }
    let mut tail = Vec::new();
    let mut cur = abs.as_path();
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        if let Ok(mut canon) = std::fs::canonicalize(parent) {
            for seg in tail.into_iter().rev() {
                canon.push(seg);
            }
            return canon;
        }
        cur = parent;
    }
    abs
}

pub fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| -> String {
        let s = resolve_canonical_with_tail(p).to_string_lossy().to_string();
        let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            s
        };
        let sep = stripped.replace('/', "\\");
        if cfg!(windows) { sep.to_ascii_lowercase() } else { sep }
    };
    norm(a) == norm(b)
}

pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), StylusError> {
    if let Some(parent) = path.parent() && !parent.as_os_str().is_empty() {
        std::fs::create_dir_all(parent)?;
    }
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("tmp");
    let seq = ATOMIC_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".stylus_tmp_{}_{seq}.{ext}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StylusError::Io(e));
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StylusError::Io(e));
    }
    Ok(())
}
