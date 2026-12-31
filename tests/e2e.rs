use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use stylus::{
    CameraKeyframe, CameraParams, CameraTrack, CursorSprites, FrameRate, MAX_FPS, MAX_FRAMES,
    MemorySink, NonNeg, OutputSchedule, PointerEvent, PointerKind, PointerParams, PointerTrack,
    PosF64, StylusError, Unit, UnitPoint, ValidDims, VideoSource, Zoom, composite_frame_into,
    crop_and_scale_rgba, parse_cursor_registry, parse_frame_manifest, place_viewport,
    render_to_sink, rgba_to_yuv420p_into,
};
use tiny_skia::Pixmap;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TestDir { path: PathBuf }

impl TestDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("stylus_v2_{label}_{}_{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
    fn file(&self, name: &str) -> PathBuf { self.path.join(name) }
    fn write_file(&self, name: &str, contents: &str) -> PathBuf {
        let p = self.file(name);
        if let Some(parent) = p.parent() { fs::create_dir_all(parent).unwrap(); }
        fs::write(&p, contents).unwrap();
        p
    }
}

impl Drop for TestDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.path); }
}

fn stylus_bin() -> &'static str { env!("CARGO_BIN_EXE_stylus") }

fn run_stylus(args: &[&str], stdin_data: Option<&str>) -> Output {
    let mut cmd = Command::new(stylus_bin());
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin_data {
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn run_ok(args: &[&str], stdin_data: Option<&str>) -> String {
    let out = run_stylus(args, stdin_data);
    assert!(out.status.success(), "cmd {:?} failed ({:?}): {}", args, out.status.code(), String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn run_ffmpeg(args: &[&str]) {
    let out = Command::new("ffmpeg").args(args).output().unwrap();
    assert!(out.status.success(), "ffmpeg {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
}

fn parse_jsonl(text: &str) -> Vec<Value> {
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn write_solid_png(path: &Path, w: u32, h: u32, r: u8, g: u8, b: u8) {
    let mut pm = Pixmap::new(w, h).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    pm.save_png(path).unwrap();
}

fn decode_rgb_frames(path: &Path, w: u32, h: u32) -> Vec<Vec<u8>> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
        .output().unwrap();
    assert!(out.status.success(), "decode failed: {}", String::from_utf8_lossy(&out.stderr));
    let frame_len = w as usize * h as usize * 3;
    assert_eq!(out.stdout.len() % frame_len, 0);
    out.stdout.chunks_exact(frame_len).map(|c| c.to_vec()).collect()
}

fn region_mean_rgb(frame: &[u8], w: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> [f64; 3] {
    let (mut sr, mut sg, mut sb, mut n) = (0.0, 0.0, 0.0, 0.0);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y as usize * w as usize + x as usize) * 3;
            sr += frame[i] as f64;
            sg += frame[i + 1] as f64;
            sb += frame[i + 2] as f64;
            n += 1.0;
        }
    }
    [sr / n, sg / n, sb / n]
}

fn count_blue_pixels_rgb(frame: &[u8], w: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut n = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y as usize * w as usize + x as usize) * 3;
            let (r, b) = (frame[i] as i32, frame[i + 2] as i32);
            if b > 100 && b > r + 40 { n += 1; }
        }
    }
    n
}

fn count_ring_color(pm: &Pixmap, cx: i32, cy: i32, is_red: bool) -> usize {
    let mut n = 0usize;
    for dy in -42..=42 {
        for dx in -42..=42 {
            let d2 = dx * dx + dy * dy;
            if !(8 * 8..=42 * 42).contains(&d2) { continue; }
            let (x, y) = (cx + dx, cy + dy);
            if x < 0 || y < 0 || x >= pm.width() as i32 || y >= pm.height() as i32 { continue; }
            let p = pm.pixel(x as u32, y as u32).unwrap();
            if is_red {
                if p.red() > p.green().saturating_add(45) && p.red() > p.blue().saturating_add(45) && p.red() > 80 { n += 1; }
            } else if p.blue() > p.red().saturating_add(40) && p.blue() > 80 {
                n += 1;
            }
        }
    }
    n
}

fn mk_ev(source_index: usize, t: f64, x: f64, y: f64, kind: PointerKind) -> PointerEvent {
    PointerEvent {
        source_index,
        source_line: Some(source_index + 1),
        t: NonNeg::try_new(t).unwrap(),
        pos: UnitPoint::try_new(x, y).unwrap(),
        kind,
        target_box: None,
        drag_origin: None,
        cursor: None,
        visible: None,
    }
}

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0
    }
    fn f64(&mut self) -> f64 { (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64) }
    fn range(&mut self, lo: f64, hi: f64) -> f64 { lo + (hi - lo) * self.f64() }
}

#[test]
fn counterexample_a_click_stays_at_origin_overlaps_and_cache_parity() {
    let dir = TestDir::new("ce_a");
    let ev = dir.write_file("ev.jsonl", concat!(
        "{\"t\":0.0,\"x\":0.2,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":0.2,\"x\":0.8,\"y\":0.5,\"kind\":\"move\"}\n",
        "{\"t\":0.25,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
    ));

    let png_020 = dir.file("f020.png");
    let meta: Value = serde_json::from_str(&run_ok(&[
        "frame", "--events", ev.to_str().unwrap(), "--blank", "640x480",
        "--duration", "1.0", "--fps", "20", "--at-frame", "4", "--out", png_020.to_str().unwrap(),
    ], None)).unwrap();
    assert!((meta["pointer"]["x"].as_f64().unwrap() - 0.8).abs() < 1e-6);
    assert_eq!(meta["pointer"]["active_impacts"].as_array().unwrap().len(), 1);
    assert!((meta["pointer"]["active_impacts"][0]["x"].as_f64().unwrap() - 0.2).abs() < 1e-6);

    let pm020 = Pixmap::decode_png(&fs::read(&png_020).unwrap()).unwrap();
    assert!(count_ring_color(&pm020, 128, 240, false) > 15);
    assert_eq!(count_ring_color(&pm020, 512, 240, false), 0);

    let png_030 = dir.file("f030.png");
    run_ok(&[
        "frame", "--events", ev.to_str().unwrap(), "--blank", "640x480",
        "--duration", "1.0", "--fps", "20", "--at-frame", "6", "--out", png_030.to_str().unwrap(),
    ], None);
    let pm030 = Pixmap::decode_png(&fs::read(&png_030).unwrap()).unwrap();
    assert!(count_ring_color(&pm030, 128, 240, false) > 10);
    assert!(count_ring_color(&pm030, 320, 240, false) > 10);

    let png_045 = dir.file("f045.png");
    run_ok(&[
        "frame", "--events", ev.to_str().unwrap(), "--blank", "640x480",
        "--duration", "1.0", "--fps", "20", "--at-frame", "9", "--out", png_045.to_str().unwrap(),
    ], None);
    let pm045 = Pixmap::decode_png(&fs::read(&png_045).unwrap()).unwrap();
    assert_eq!(count_ring_color(&pm045, 128, 240, false), 0);
    assert!(count_ring_color(&pm045, 320, 240, false) > 10);

    let sim_ev = dir.write_file("sim.jsonl", concat!(
        "{\"t\":0.1,\"x\":0.2,\"y\":0.3,\"kind\":\"click\"}\n",
        "{\"t\":0.1,\"x\":0.8,\"y\":0.7,\"kind\":\"refused\"}\n",
    ));
    let sim_png = dir.file("sim.png");
    let sim_meta: Value = serde_json::from_str(&run_ok(&[
        "frame", "--events", sim_ev.to_str().unwrap(), "--blank", "640x480",
        "--duration", "1.0", "--fps", "10", "--at-frame", "2", "--out", sim_png.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(sim_meta["pointer"]["active_impacts"].as_array().unwrap().len(), 2);
    let pm_sim = Pixmap::decode_png(&fs::read(&sim_png).unwrap()).unwrap();
    assert!(count_ring_color(&pm_sim, 128, 144, false) > 10);
    assert!(count_ring_color(&pm_sim, 512, 336, true) > 10);

    let clip_cam = dir.write_file("clip_cam.jsonl", "{\"t\":0.0,\"x\":0.9,\"y\":0.9,\"zoom\":2.0,\"hold\":1.0}\n");
    let clip_ev = dir.write_file("clip_ev.jsonl", "{\"t\":0.0,\"x\":0.1,\"y\":0.1,\"kind\":\"click\"}\n");
    let clip_png = dir.file("clip.png");
    run_ok(&[
        "frame", "--events", clip_ev.to_str().unwrap(), "--camera", clip_cam.to_str().unwrap(),
        "--blank", "320x240", "--duration", "1.0", "--fps", "10", "--at-frame", "1", "--out", clip_png.to_str().unwrap(),
    ], None);
    let pm_clip = Pixmap::decode_png(&fs::read(&clip_png).unwrap()).unwrap();
    assert_eq!(count_ring_color(&pm_clip, 20, 20, false), 0);

    let zero_rip = PointerTrack::build(
        &[mk_ev(0, 0.0, 0.5, 0.5, PointerKind::Click)],
        NonNeg::try_new(1.0).unwrap(), false,
        PointerParams { ripple_sec: 0.0, ..PointerParams::default() },
    );
    assert!(zero_rip.evaluate(NonNeg::ZERO).unwrap().active_impacts.is_empty());

    let dims = ValidDims::try_new(128, 96).unwrap();
    let sched = OutputSchedule::build(NonNeg::try_new(0.6).unwrap(), FrameRate::try_new(10, 1).unwrap(), dims).unwrap();
    let events = vec![
        mk_ev(0, 0.0, 0.2, 0.5, PointerKind::Click),
        mk_ev(1, 0.2, 0.8, 0.5, PointerKind::DoubleClick),
    ];
    let pt = PointerTrack::build(&events, sched.requested_duration, false, PointerParams::default());
    let ct = CameraTrack::build(&[], sched.requested_duration, CameraParams::default());
    let mut sink = MemorySink::default();
    let cursors = CursorSprites::default();
    let stats = render_to_sink(VideoSource::Blank { dims }, &mut sink, &sched, Some(&pt), &ct, PosF64::ONE, &cursors).unwrap();
    let mut rgba_direct = Vec::new();
    let mut yuv_direct = Vec::new();
    let blank = stylus::blank_canvas(dims);
    let last_t = sched.fps.frame_time(stats.frames - 1);
    let pf_last = pt.evaluate(last_t);
    let cf_last = ct.evaluate(last_t);
    composite_frame_into(&blank, dims, dims, pf_last.as_ref(), cf_last.viewport(), PosF64::ONE, &cursors, &mut rgba_direct);
    rgba_to_yuv420p_into(&rgba_direct, dims, &mut yuv_direct);
    assert_eq!(sink.last_frame, yuv_direct);
}

#[test]
fn counterexample_b_explicit_camera_authority_and_conflicts() {
    let dir = TestDir::new("ce_b");
    let ev = dir.write_file("ev.jsonl", "{\"t\":1.0,\"x\":0.8,\"y\":0.8,\"kind\":\"click\"}\n{\"t\":1.2,\"x\":0.2,\"y\":0.2,\"kind\":\"click\"}\n");
    let cam = dir.write_file("cam.jsonl", "{\"t\":1.0,\"x\":0.5,\"y\":0.5,\"zoom\":1.0}\n");
    let rows = parse_jsonl(&run_ok(&[
        "trace", "--events", ev.to_str().unwrap(), "--camera", cam.to_str().unwrap(),
        "--duration", "2.0", "--fps", "20",
    ], None));
    assert!(rows.iter().all(|r| (r["camera"]["zoom"].as_f64().unwrap() - 1.0).abs() < 1e-6));

    let empty_cam = dir.write_file("empty.jsonl", "");
    let empty_rows = parse_jsonl(&run_ok(&[
        "trace", "--events", ev.to_str().unwrap(), "--camera", empty_cam.to_str().unwrap(),
        "--duration", "2.0", "--fps", "20",
    ], None));
    assert!(empty_rows.iter().all(|r| r["camera"]["zoom"].as_f64() == Some(1.0)));

    assert_eq!(run_stylus(&[
        "trace", "--events", ev.to_str().unwrap(), "--camera", cam.to_str().unwrap(),
        "--auto-zoom", "--duration", "2.0",
    ], None).status.code(), Some(2));

    let zoom_cam = dir.write_file("zoom.jsonl", "{\"t\":1.0,\"x\":0.5,\"y\":0.5,\"zoom\":2.5,\"hold\":0.5}\n");
    let explicit_zoom = parse_jsonl(&run_ok(&[
        "trace", "--events", ev.to_str().unwrap(), "--camera", zoom_cam.to_str().unwrap(),
        "--duration", "2.0", "--fps", "20",
    ], None));
    assert!((explicit_zoom[20]["camera"]["zoom"].as_f64().unwrap() - 2.5).abs() < 1e-6);

    let auto_rows = parse_jsonl(&run_ok(&[
        "trace", "--events", ev.to_str().unwrap(), "--auto-zoom", "--duration", "2.0", "--fps", "20",
    ], None));
    assert!(auto_rows[20]["camera"]["zoom"].as_f64().unwrap() > 1.5);
}

#[test]
fn counterexample_c_schedule_boundaries_fractional_fps_and_manifest() {
    let dir = TestDir::new("ce_c");
    let ev = dir.write_file("ev.jsonl", concat!(
        "{\"t\":0.0,\"x\":0.2,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":0.9833333333333333,\"x\":0.3,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":0.999,\"x\":0.4,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":1.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":1.01,\"x\":0.6,\"y\":0.5,\"kind\":\"click\"}\n",
    ));

    let trace_out = parse_jsonl(&run_ok(&[
        "trace", "--events", ev.to_str().unwrap(), "--duration", "1.0", "--fps", "60",
    ], None));
    assert_eq!(trace_out.len(), 60);
    assert!((trace_out[59]["t"].as_f64().unwrap() - 59.0 / 60.0).abs() < 1e-9);

    let png59 = dir.file("f59.png");
    run_ok(&[
        "frame", "--events", ev.to_str().unwrap(), "--blank", "320x240",
        "--duration", "1.0", "--fps", "60", "--at-frame", "59", "--out", png59.to_str().unwrap(),
    ], None);
    assert!(png59.exists());
    assert_eq!(run_stylus(&[
        "frame", "--events", ev.to_str().unwrap(), "--blank", "320x240",
        "--duration", "1.0", "--fps", "60", "--at-frame", "60", "--out", dir.file("f60.png").to_str().unwrap(),
    ], None).status.code(), Some(1));

    let chk_out = run_stylus(&[
        "check", "--events", ev.to_str().unwrap(), "--blank", "320x240",
        "--duration", "1.0", "--fps", "60", "--strict",
    ], None);
    assert_eq!(chk_out.status.code(), Some(1));
    let rep: Value = serde_json::from_slice(&chk_out.stdout).unwrap();
    assert_eq!(rep["schedule"]["frame_count"].as_u64(), Some(60));
    assert_eq!(rep["summary"]["total_events"].as_u64(), Some(5));
    assert_eq!(rep["summary"]["missed_impacts"].as_u64(), Some(3));
    assert_eq!(rep["events"][0]["first_output_frame"].as_u64(), Some(0));
    assert_eq!(rep["events"][1]["first_output_frame"].as_u64(), Some(59));
    assert!(rep["events"][2]["first_output_frame"].is_null());
    assert!(rep["events"][3]["first_output_frame"].is_null());
    assert!(rep["events"][4]["first_output_frame"].is_null());

    let dims = ValidDims::try_new(64, 48).unwrap();
    assert_eq!(OutputSchedule::build(NonNeg::try_new(0.005).unwrap(), FrameRate::parse("60").unwrap(), dims).unwrap().frame_count, 1);
    assert_eq!(OutputSchedule::build(NonNeg::try_new(1.05).unwrap(), FrameRate::parse("30").unwrap(), dims).unwrap().frame_count, 32);
    assert_eq!(FrameRate::parse("29.97").unwrap().ffmpeg_arg(), "2997/100");
    assert_eq!(FrameRate::parse("30000/1001").unwrap().ffmpeg_arg(), "30000/1001");
    assert_eq!(OutputSchedule::build(NonNeg::try_new(600.0).unwrap(), FrameRate::parse("60").unwrap(), dims).unwrap().frame_count, MAX_FRAMES);
    assert!(matches!(OutputSchedule::build(NonNeg::try_new(600.1).unwrap(), FrameRate::parse("60").unwrap(), dims), Err(StylusError::Quota(_))));

    let low_fps_ev = dir.write_file("low.jsonl", "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n");
    let low_rep: Value = serde_json::from_str(&run_ok(&[
        "check", "--events", low_fps_ev.to_str().unwrap(), "--blank", "320x240",
        "--duration", "2.0", "--fps", "1",
    ], None)).unwrap();
    assert_eq!(low_rep["has_critical_warnings"].as_bool(), Some(true));
    assert_eq!(low_rep["events"][0]["status"].as_str(), Some("missed_by_sampling"));

    let tail_only_rep: Value = serde_json::from_str(&run_ok(&[
        "check", "--events", low_fps_ev.to_str().unwrap(), "--blank", "320x240",
        "--duration", "1.0", "--fps", "1",
    ], None)).unwrap();
    assert_eq!(tail_only_rep["has_critical_warnings"].as_bool(), Some(true));
    assert_eq!(tail_only_rep["events"][0]["status"].as_str(), Some("after_last_sample"));

    let (_, issues) = parse_frame_manifest(
        "{\"t\":0.5,\"path\":\"b.png\"}\n{\"t\":0.2,\"path\":\"a.png\"}\n{\"t\":0.5,\"path\":\"c.png\"}\n",
        None,
    ).unwrap();
    assert!(issues.iter().any(|i| i.kind == stylus::ManifestIssueKind::OutOfOrder));
    assert!(issues.iter().any(|i| i.kind == stylus::ManifestIssueKind::StartsAfterZero));
    assert!(issues.iter().any(|i| i.kind == stylus::ManifestIssueKind::DuplicateTimestamp));
}

#[test]
fn stage2_modes_strict_render_source_identity_and_verify() {
    let dir = TestDir::new("s2");
    let ev = dir.write_file("ev.jsonl", concat!(
        "{\"t\":0.8,\"x\":0.3,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":0.2,\"x\":0.1,\"y\":0.1,\"kind\":\"move\"}\n",
        "{\"t\":0.21,\"x\":0.15,\"y\":0.15,\"kind\":\"move\"}\n",
        "{\"t\":2.0,\"x\":0.9,\"y\":0.9,\"kind\":\"click\"}\n",
    ));
    let out_mp4 = dir.file("strict_blocked.mp4");
    let res = run_stylus(&[
        "render", "--events", ev.to_str().unwrap(), "--blank", "320x240",
        "--duration", "1.0", "--fps", "30", "--strict", "--out", out_mp4.to_str().unwrap(),
    ], None);
    assert_eq!(res.status.code(), Some(1));
    assert!(!out_mp4.exists());
    assert!(!res.stderr.is_empty());

    let replay_rows = parse_jsonl(&run_ok(&[
        "trace", "--events", ev.to_str().unwrap(), "--duration", "1.0", "--fps", "10",
    ], None));
    assert!(replay_rows[0]["pointer"].is_null());
    assert!(replay_rows[1]["pointer"].is_null());
    assert!(replay_rows[2]["pointer"].is_object());
    assert!(replay_rows.iter().all(|r| r["camera"]["zoom"].as_f64() == Some(1.0)));

    assert_eq!(run_stylus(&["check", "--events", ev.to_str().unwrap()], None).status.code(), Some(0));
    let empty_cam = dir.write_file("empty_cam.jsonl", "");
    assert_eq!(run_stylus(&["check", "--events", ev.to_str().unwrap(), "--camera", empty_cam.to_str().unwrap(), "--auto-zoom"], None).status.code(), Some(2));

    let valid_ev = dir.write_file("valid.jsonl", "{\"t\":0.1,\"x\":0.2,\"y\":0.3,\"kind\":\"click\"}\n");
    let good_mp4 = dir.file("good.mp4");
    let rep_json = dir.file("report.json");
    let ren: Value = serde_json::from_str(&run_ok(&[
        "render", "--events", valid_ev.to_str().unwrap(), "--blank", "321x241",
        "--duration", "1.0", "--fps", "30", "--report", rep_json.to_str().unwrap(), "--out", good_mp4.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(ren["width"].as_u64(), Some(322));
    assert_eq!(ren["height"].as_u64(), Some(242));
    assert_eq!(ren["frames"].as_u64(), Some(30));

    let ver: Value = serde_json::from_str(&run_ok(&["verify", good_mp4.to_str().unwrap()], None)).unwrap();
    assert_eq!(ver["codec_name"].as_str(), Some("h264"));
    assert_eq!(ver["pix_fmt"].as_str(), Some("yuv420p"));
    assert_eq!(ver["decoded_frames"].as_u64(), Some(30));
    assert_eq!(ver["width"].as_u64(), Some(322));
    assert_eq!(ver["height"].as_u64(), Some(242));
}

#[test]
fn stage3_video_continuous_vfr_audio_and_failure_paths() {
    let dir = TestDir::new("测试 路径");

    let changing_src = dir.file("changing.mp4");
    let fdir = dir.file("seq");
    fs::create_dir_all(&fdir).unwrap();
    for i in 0..12u32 {
        let mut pm = Pixmap::new(160, 120).unwrap();
        let col = if i < 4 { [220, 40, 40] } else if i < 8 { [40, 220, 40] } else { [40, 40, 220] };
        pm.fill(tiny_skia::Color::from_rgba8(col[0], col[1], col[2], 255));
        pm.save_png(fdir.join(format!("{i:03}.png"))).unwrap();
    }
    run_ffmpeg(&[
        "-y", "-v", "error", "-framerate", "10", "-i", &fdir.join("%03d.png").to_string_lossy(),
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "10", "-pix_fmt", "yuv420p",
        &changing_src.to_string_lossy(),
    ]);

    let fixed_ev = dir.write_file("fixed.jsonl", "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"move\"}\n");
    let changing_out = dir.file("changing_out.mp4");
    let ch_sum: Value = serde_json::from_str(&run_ok(&[
        "render", "--video", changing_src.to_str().unwrap(), "--events", fixed_ev.to_str().unwrap(),
        "--out", changing_out.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(ch_sum["policy"]["synthesize"].as_bool(), Some(false));
    assert_eq!(ch_sum["policy"]["auto_zoom"].as_bool(), Some(false));
    assert_eq!(ch_sum["frames"].as_u64(), Some(12));
    assert_eq!(ch_sum["unique_renders"].as_u64(), Some(12));
    let dec = decode_rgb_frames(&changing_out, 160, 120);
    assert_eq!(dec.len(), 12);
    let m0 = region_mean_rgb(&dec[1], 160, 10, 10, 40, 40);
    let m1 = region_mean_rgb(&dec[5], 160, 10, 10, 40, 40);
    let m2 = region_mean_rgb(&dec[9], 160, 10, 10, 40, 40);
    assert!(m0[0] > 180.0 && m0[1] < 80.0);
    assert!(m1[1] > 180.0 && m1[0] < 80.0);
    assert!(m2[2] > 180.0 && m2[1] < 80.0);

    let bot_ev = dir.write_file("bot.jsonl", "{\"t\":0.2,\"x\":0.5,\"y\":0.85,\"kind\":\"click\"}\n");
    let top_src = dir.file("top_fb.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=10:d=1.0",
        "-vf", "drawbox=x=20:y=0:w=120:h=24:color=#20e060:t=fill:enable='between(t,0.3,0.6)'",
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "10", "-pix_fmt", "yuv420p",
        &top_src.to_string_lossy(),
    ]);
    let top_out = dir.file("top_out.mp4");
    run_ok(&["render", "--video", top_src.to_str().unwrap(), "--events", bot_ev.to_str().unwrap(), "--out", top_out.to_str().unwrap()], None);
    let top_dec = decode_rgb_frames(&top_out, 160, 120);
    assert!(region_mean_rgb(&top_dec[2], 160, 40, 4, 120, 20)[1] < 60.0);
    assert!(region_mean_rgb(&top_dec[3], 160, 40, 4, 120, 20)[1] > 160.0);
    assert_eq!(count_blue_pixels_rgb(&top_dec[1], 160, 55, 80, 105, 119), 0);
    assert!(count_blue_pixels_rgb(&top_dec[3], 160, 55, 80, 105, 119) >= 10);

    let vfr_src = dir.file("vfr.mp4");
    let vfr_list = dir.write_file("vfr.txt", &format!(
        "file '{}'\nduration 0.1\nfile '{}'\nduration 0.5\nfile '{}'\nduration 0.2\nfile '{}'\n",
        fdir.join("000.png").to_string_lossy().replace('\\', "/"),
        fdir.join("004.png").to_string_lossy().replace('\\', "/"),
        fdir.join("008.png").to_string_lossy().replace('\\', "/"),
        fdir.join("008.png").to_string_lossy().replace('\\', "/"),
    ));
    run_ffmpeg(&[
        "-y", "-v", "error", "-f", "concat", "-safe", "0", "-i", &vfr_list.to_string_lossy(),
        "-fps_mode", "vfr", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "10", "-pix_fmt", "yuv420p",
        &vfr_src.to_string_lossy(),
    ]);
    let vfr_out = dir.file("vfr_out.mp4");
    run_ok(&["render", "--video", vfr_src.to_str().unwrap(), "--fps", "10", "--out", vfr_out.to_str().unwrap()], None);
    let vfr_dec = decode_rgb_frames(&vfr_out, 160, 120);
    assert!(region_mean_rgb(&vfr_dec[0], 160, 20, 20, 60, 60)[0] > 180.0);
    assert!(region_mean_rgb(&vfr_dec[2], 160, 20, 20, 60, 60)[1] > 180.0);
    assert!(region_mean_rgb(&vfr_dec[6], 160, 20, 20, 60, 60)[2] > 180.0);

    let nz_src = dir.file("nz.ts");
    run_ffmpeg(&[
        "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#3050a0:s=160x120:r=10:d=0.6",
        "-output_ts_offset", "0.5", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        &nz_src.to_string_lossy(),
    ]);
    let nz_out = dir.file("nz_out.mp4");
    let nz_sum: Value = serde_json::from_str(&run_ok(&["render", "--video", nz_src.to_str().unwrap(), "--out", nz_out.to_str().unwrap()], None)).unwrap();
    assert_eq!(nz_sum["frames"].as_u64(), Some(6));

    let aud_short = dir.file("aud_short.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=30:d=1.0",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=0.4",
        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-b:a", "128k", &aud_short.to_string_lossy(),
    ]);
    let aud_copy_out = dir.file("aud_copy.mp4");
    let ac_sum: Value = serde_json::from_str(&run_ok(&["render", "--video", aud_short.to_str().unwrap(), "--out", aud_copy_out.to_str().unwrap()], None)).unwrap();
    assert_eq!(ac_sum["audio_strategy"].as_str(), Some("copy"));
    assert_eq!(ac_sum["frames"].as_u64(), Some(30));

    let aud_muted = dir.file("aud_muted.mp4");
    let am_sum: Value = serde_json::from_str(&run_ok(&["render", "--video", aud_short.to_str().unwrap(), "--mute", "--out", aud_muted.to_str().unwrap()], None)).unwrap();
    assert_eq!(am_sum["audio_strategy"].as_str(), Some("muted"));
    let am_ver: Value = serde_json::from_str(&run_ok(&["verify", aud_muted.to_str().unwrap()], None)).unwrap();
    assert_eq!(am_ver["has_audio"].as_bool(), Some(false));

    let aud_delay = dir.file("aud_delay.mkv");
    run_ffmpeg(&[
        "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=20:d=1.0",
        "-f", "lavfi", "-i", "sine=frequency=880:duration=0.2",
        "-filter_complex", "[1:a]adelay=400:all=1[a]", "-map", "0:v", "-map", "[a]",
        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        "-c:a", "aac", &aud_delay.to_string_lossy(),
    ]);
    let aud_delay_out = dir.file("aud_delay_out.mp4");
    run_ok(&["render", "--video", aud_delay.to_str().unwrap(), "--out", aud_delay_out.to_str().unwrap()], None);
    let pcm = Command::new("ffmpeg")
        .args(["-v", "error", "-i", &aud_delay_out.to_string_lossy(), "-f", "s16le", "-ac", "1", "-ar", "8000", "pipe:1"])
        .output().unwrap();
    assert!(pcm.status.success());
    let samples: Vec<i16> = pcm.stdout.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    let first_loud = samples.iter().position(|&s| s.abs() > 1500).unwrap() as f64 / 8000.0;
    assert!((first_loud - 0.4).abs() < 0.08, "expected delayed pulse near 0.4s, got {first_loud}s");

    let rot_base = dir.file("rot_base.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error",
        "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=10:d=0.5",
        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        &rot_base.to_string_lossy(),
    ]);
    let rot_src = dir.file("rot.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error", "-display_rotation", "90",
        "-i", &rot_base.to_string_lossy(), "-c", "copy",
        &rot_src.to_string_lossy(),
    ]);
    assert_eq!(run_stylus(&["check", "--video", rot_src.to_str().unwrap()], None).status.code(), Some(1));

    let sar_src = dir.file("sar.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=10:d=0.5",
        "-vf", "setsar=4/3", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        &sar_src.to_string_lossy(),
    ]);
    assert_eq!(run_stylus(&["check", "--video", sar_src.to_str().unwrap()], None).status.code(), Some(1));

    assert_eq!(run_stylus(&["render", "--video", changing_src.to_str().unwrap(), "--out", changing_src.to_str().unwrap()], None).status.code(), Some(2));
    let corrupt = dir.write_file("corrupt.mp4", "not a video");
    let keep = dir.write_file("keep.mp4", "EXISTING");
    assert_ne!(run_stylus(&["render", "--video", corrupt.to_str().unwrap(), "--out", keep.to_str().unwrap()], None).status.code(), Some(0));
    assert_eq!(fs::read_to_string(&keep).unwrap(), "EXISTING");
    let leftover_tmp = fs::read_dir(&dir.path).unwrap().filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().starts_with(".stylus_tmp_"));
    assert!(!leftover_tmp);
}

#[test]
fn extra_acceptance_static_cache_state_sequence_frame_match_and_multistream() {
    let dir = TestDir::new("acc_extra");

    let static_png = dir.file("bg.png");
    write_solid_png(&static_png, 200, 120, 28, 30, 36);
    let manifest = dir.write_file("m.jsonl", &format!("{{\"t\":0.0,\"path\":\"{}\"}}\n", static_png.to_string_lossy().replace('\\', "/")));
    let multi_ev = dir.write_file("multi.jsonl", concat!(
        "{\"t\":0.1,\"x\":0.25,\"y\":0.5,\"kind\":\"click\"}\n",
        "{\"t\":0.3,\"x\":0.75,\"y\":0.5,\"kind\":\"click\"}\n",
    ));
    let multi_out = dir.file("multi_out.mp4");
    let multi_sum: Value = serde_json::from_str(&run_ok(&[
        "render", "--frame-manifest", manifest.to_str().unwrap(), "--events", multi_ev.to_str().unwrap(),
        "--duration", "1.5", "--fps", "20", "--out", multi_out.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(multi_sum["frames"].as_u64(), Some(30));
    assert!(multi_sum["unique_renders"].as_u64().unwrap() < 30, "static manifest should reuse cached frames");

    let fdir = dir.file("ab");
    fs::create_dir_all(&fdir).unwrap();
    let cols = [[200, 60, 60], [60, 180, 220], [220, 180, 40], [50, 210, 90]];
    for i in 0..8usize {
        write_solid_png(&fdir.join(format!("{i:03}.png")), 160, 120, cols[i / 2][0], cols[i / 2][1], cols[i / 2][2]);
    }
    let ab_src = dir.file("ab.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error", "-framerate", "4", "-i", &fdir.join("%03d.png").to_string_lossy(),
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "10", "-pix_fmt", "yuv420p",
        &ab_src.to_string_lossy(),
    ]);
    let ab_ev = dir.write_file("ab.jsonl", "{\"t\":1.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n");
    let ab_out = dir.file("ab_out.mp4");
    run_ok(&["render", "--video", ab_src.to_str().unwrap(), "--events", ab_ev.to_str().unwrap(), "--out", ab_out.to_str().unwrap()], None);
    let ab_dec = decode_rgb_frames(&ab_out, 160, 120);
    assert_eq!(ab_dec.len(), 8);
    let m_a = region_mean_rgb(&ab_dec[0], 160, 10, 10, 40, 40);
    let m_b = region_mean_rgb(&ab_dec[2], 160, 10, 10, 40, 40);
    let m_sub = region_mean_rgb(&ab_dec[4], 160, 10, 10, 40, 40);
    let m_ok = region_mean_rgb(&ab_dec[6], 160, 10, 10, 40, 40);
    assert!(m_a[0] > 160.0 && m_a[1] < 100.0);
    assert!(m_b[2] > 180.0 && m_b[1] > 140.0 && m_b[0] < 100.0);
    assert!(m_sub[0] > 180.0 && m_sub[1] > 140.0 && m_sub[2] < 90.0);
    assert!(m_ok[1] > 170.0 && m_ok[0] < 100.0);

    let grid_png = dir.file("grid.png");
    let grid_meta: Value = serde_json::from_str(&run_ok(&[
        "frame", "--video", ab_src.to_str().unwrap(), "--events", ab_ev.to_str().unwrap(),
        "--at-frame", "6", "--at-frame", "2", "--at-frame", "6",
        "--tile-width", "160", "--cols", "3", "--out", grid_png.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(grid_meta["frames"].as_array().unwrap().len(), 3);
    assert_eq!(grid_meta["frames"][0]["frame"].as_u64(), Some(6));
    assert_eq!(grid_meta["frames"][1]["frame"].as_u64(), Some(2));
    assert_eq!(grid_meta["frames"][2]["frame"].as_u64(), Some(6));
    let gpm = Pixmap::load_png(&grid_png).unwrap();
    let px = |x: u32, y: u32| gpm.pixel(x, y).unwrap();
    let (p0, p1, p2) = (px(20, 20), px(180, 20), px(340, 20));
    assert!(p0.green() > 170 && p0.red() < 100);
    assert!(p1.blue() > 180 && p1.green() > 140 && p1.red() < 100);
    assert_eq!((p0.red(), p0.green(), p0.blue()), (p2.red(), p2.green(), p2.blue()));

    let ms_src = dir.file("multi_stream.mkv");
    run_ffmpeg(&[
        "-y", "-v", "error",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=0.6",
        "-f", "lavfi", "-i", "color=c=#3080d0:s=160x120:r=10:d=0.6",
        "-map", "0:a", "-map", "1:v",
        "-c:a", "aac", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
        &ms_src.to_string_lossy(),
    ]);
    let ms_out = dir.file("ms_out.mp4");
    let ms_sum: Value = serde_json::from_str(&run_ok(&[
        "render", "--video", ms_src.to_str().unwrap(), "--out", ms_out.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(ms_sum["selected_video_stream"].as_u64(), Some(1));
    assert_eq!(ms_sum["frames"].as_u64(), Some(6));
}

fn measure_unified_audio_onset(path: &Path) -> f64 {
    let pcm = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-af", "aresample=async=1:first_pts=0", "-f", "s16le", "-ac", "1", "-ar", "8000", "pipe:1"])
        .output().unwrap();
    assert!(pcm.status.success(), "audio decode failed: {}", String::from_utf8_lossy(&pcm.stderr));
    let samples: Vec<i16> = pcm.stdout.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    samples.iter().position(|&s| s.abs() > 1500).expect("no loud audio sample found") as f64 / 8000.0
}

#[test]
fn correctness_review_p0_regressions() {
    let dir = TestDir::new("p0_reg");

    let gdir = dir.file("gray60");
    fs::create_dir_all(&gdir).unwrap();
    for i in 0..60u8 {
        let luma = 5 + 3 * i;
        write_solid_png(&gdir.join(format!("{i:03}.png")), 160, 120, luma, luma, luma);
    }
    let ffv1_30 = dir.file("ffv1_30.mkv");
    run_ffmpeg(&[
        "-y", "-v", "error", "-framerate", "30", "-i", &gdir.join("%03d.png").to_string_lossy(),
        "-c:v", "ffv1", &ffv1_30.to_string_lossy(),
    ]);
    let ffv1_out = dir.file("ffv1_out.mp4");
    let ffv1_sum: Value = serde_json::from_str(&run_ok(&[
        "render", "--video", ffv1_30.to_str().unwrap(), "--out", ffv1_out.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(ffv1_sum["frames"].as_u64(), Some(60));
    assert_eq!(ffv1_sum["unique_renders"].as_u64(), Some(60));
    assert_eq!(ffv1_sum["warnings_count"].as_u64(), Some(0));
    let dec60 = decode_rgb_frames(&ffv1_out, 160, 120);
    assert_eq!(dec60.len(), 60);
    let mut prev_luma = -1.0_f64;
    for (i, frame) in dec60.iter().enumerate() {
        let got = region_mean_rgb(frame, 160, 40, 30, 120, 90)[0];
        let exp = (5 + 3 * i) as f64;
        assert!((got - exp).abs() <= 6.0, "frame {i}: expected luma ~{exp}, got {got}");
        assert!(got > prev_luma + 0.5, "frame {i}: expected strictly increasing luma (got {got} after {prev_luma})");
        prev_luma = got;
    }
    let f2_png = dir.file("ffv1_f2.png");
    run_ok(&[
        "frame", "--video", ffv1_30.to_str().unwrap(), "--at-frame", "2", "--out", f2_png.to_str().unwrap(),
    ], None);
    let f2_pm = Pixmap::load_png(&f2_png).unwrap();
    let f2_luma = f2_pm.pixel(80, 60).unwrap().red() as f64;
    assert!((f2_luma - 11.0).abs() <= 2.0, "frame --at-frame 2 expected luma ~11, got {f2_luma}");

    let good_png = dir.file("good.png");
    write_solid_png(&good_png, 160, 120, 40, 120, 200);
    let bad_manifest = dir.write_file("bad_manifest.json", &format!(
        "[{{\"t\":0,\"path\":\"{}\"}},{{\"t\":0.5,\"path\":\"missing.png\"}}]\n",
        good_png.to_string_lossy().replace('\\', "/"),
    ));
    let keep_video = dir.write_file("keep_video.mp4", "KEEP_EXISTING_VIDEO_BYTES");
    let bad_res = run_stylus(&[
        "render", "--frame-manifest", bad_manifest.to_str().unwrap(),
        "--duration", "1.0", "--fps", "20", "--out", keep_video.to_str().unwrap(),
    ], None);
    assert_ne!(bad_res.status.code(), Some(0));
    assert_eq!(fs::read_to_string(&keep_video).unwrap(), "KEEP_EXISTING_VIDEO_BYTES");
    let leftover = fs::read_dir(&dir.path).unwrap().filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().starts_with(".stylus_tmp_"));
    assert!(!leftover, "temporary files leaked after mid-stream failure");

    let itsoff_aac = dir.file("itsoff_aac.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error",
        "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=30:d=1.0",
        "-itsoffset", "0.4", "-f", "lavfi", "-i", "sine=frequency=880:duration=0.3",
        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac",
        &itsoff_aac.to_string_lossy(),
    ]);
    let itsoff_aac_out = dir.file("itsoff_aac_out.mp4");
    run_ok(&["render", "--video", itsoff_aac.to_str().unwrap(), "--out", itsoff_aac_out.to_str().unwrap()], None);
    let aac_onset = measure_unified_audio_onset(&itsoff_aac_out);
    assert!((aac_onset - 0.4).abs() <= 0.03, "itsoffset AAC onset drift: expected ~0.4s, got {aac_onset}s");

    let itsoff_pcm = dir.file("itsoff_pcm.mkv");
    run_ffmpeg(&[
        "-y", "-v", "error",
        "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=30:d=1.0",
        "-itsoffset", "0.4", "-f", "lavfi", "-i", "sine=frequency=880:duration=0.3",
        "-c:v", "ffv1", "-c:a", "pcm_s16le",
        &itsoff_pcm.to_string_lossy(),
    ]);
    let itsoff_pcm_out = dir.file("itsoff_pcm_out.mp4");
    let mut pcm_child = Command::new(stylus_bin())
        .args(["render", "--video", itsoff_pcm.to_str().unwrap(), "--out", itsoff_pcm_out.to_str().unwrap()])
        .stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let pcm_status = loop {
        if let Some(st) = pcm_child.try_wait().unwrap() { break st; }
        if std::time::Instant::now() >= deadline {
            let _ = pcm_child.kill();
            let _ = pcm_child.wait();
            panic!("stylus hung rendering delayed PCM MKV");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(pcm_status.success(), "delayed PCM MKV render failed: {:?}", pcm_status.code());
    let pcm_ver: Value = serde_json::from_str(&run_ok(&["verify", itsoff_pcm_out.to_str().unwrap()], None)).unwrap();
    assert_eq!(pcm_ver["decoded_frames"].as_u64(), Some(30));
    assert!(pcm_ver["duration_sec"].as_f64().unwrap() <= 1.05);
    let pcm_onset = measure_unified_audio_onset(&itsoff_pcm_out);
    assert!((pcm_onset - 0.4).abs() <= 0.03, "itsoffset PCM MKV onset drift: expected ~0.4s, got {pcm_onset}s");

    let long_aud = dir.file("long_aud.mp4");
    run_ffmpeg(&[
        "-y", "-v", "error",
        "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=30:d=1.0",
        "-f", "lavfi", "-i", "sine=frequency=440:duration=3.0",
        "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac",
        &long_aud.to_string_lossy(),
    ]);
    let long_aud_out = dir.file("long_aud_out.mp4");
    let long_sum: Value = serde_json::from_str(&run_ok(&[
        "render", "--video", long_aud.to_str().unwrap(), "--out", long_aud_out.to_str().unwrap(),
    ], None)).unwrap();
    assert!(long_sum["warnings_count"].as_u64().unwrap() >= 1);
    assert_eq!(long_sum["audio_strategy"].as_str(), Some("transcode_aac"));
    let long_ver: Value = serde_json::from_str(&run_ok(&["verify", long_aud_out.to_str().unwrap()], None)).unwrap();
    assert_eq!(long_ver["decoded_frames"].as_u64(), Some(30));
    assert!(long_ver["duration_sec"].as_f64().unwrap() <= 1.05);
    assert!(long_ver["audio_duration_sec"].as_f64().unwrap() <= 1.05);

    let early_aud = dir.file("early_aud.mkv");
    run_ffmpeg(&[
        "-y", "-v", "error",
        "-itsoffset", "0.5", "-f", "lavfi", "-i", "color=c=#202020:s=160x120:r=30:d=1.0",
        "-f", "lavfi", "-i", "sine=frequency=880:duration=0.3",
        "-filter_complex", "[1:a]adelay=700:all=1[a]", "-map", "0:v", "-map", "[a]",
        "-c:v", "ffv1", "-c:a", "pcm_s16le",
        &early_aud.to_string_lossy(),
    ]);
    let early_out = dir.file("early_out.mp4");
    run_ok(&["render", "--video", early_aud.to_str().unwrap(), "--out", early_out.to_str().unwrap()], None);
    let early_onset = measure_unified_audio_onset(&early_out);
    assert!((early_onset - 0.2).abs() <= 0.04, "early audio onset drift: expected ~0.2s, got {early_onset}s");

    let bad_strict = dir.write_file("bad_strict.jsonl", "{\"t\":5.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n");
    let protected_out = dir.write_file("protected.mp4", "PROTECTED_MP4");
    assert_eq!(run_stylus(&[
        "render", "--video", itsoff_aac.to_str().unwrap(), "--events", bad_strict.to_str().unwrap(),
        "--report", protected_out.to_str().unwrap(), "--out", protected_out.to_str().unwrap(), "--strict",
    ], None).status.code(), Some(2));
    assert_eq!(fs::read_to_string(&protected_out).unwrap(), "PROTECTED_MP4");

    let ev_orig = "{\"t\":0.2,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n";
    let ev_file = dir.write_file("ev_keep.jsonl", ev_orig);
    assert_eq!(run_stylus(&[
        "render", "--video", itsoff_aac.to_str().unwrap(), "--events", ev_file.to_str().unwrap(),
        "--report", ev_file.to_str().unwrap(), "--out", dir.file("out2.mp4").to_str().unwrap(),
    ], None).status.code(), Some(2));
    assert_eq!(fs::read_to_string(&ev_file).unwrap(), ev_orig);

    let good_bytes = fs::read(&good_png).unwrap();
    let ok_manifest = dir.write_file("ok_manifest.json", &format!(
        "[{{\"t\":0,\"path\":\"{}\"}}]\n",
        good_png.to_string_lossy().replace('\\', "/"),
    ));
    assert_eq!(run_stylus(&[
        "render", "--frame-manifest", ok_manifest.to_str().unwrap(), "--duration", "0.5", "--fps", "10",
        "--report", good_png.to_str().unwrap(), "--out", dir.file("out3.mp4").to_str().unwrap(),
    ], None).status.code(), Some(2));
    assert_eq!(fs::read(&good_png).unwrap(), good_bytes);

    let in_bytes = fs::read(&itsoff_aac).unwrap();
    fs::create_dir_all(dir.file("sub")).unwrap();
    let aliased_in = dir.file("sub").join("..").join("itsoff_aac.mp4");
    assert_eq!(run_stylus(&[
        "frame", "--video", itsoff_aac.to_str().unwrap(), "--at-frame", "0", "--out", aliased_in.to_str().unwrap(),
    ], None).status.code(), Some(2));
    assert_eq!(fs::read(&itsoff_aac).unwrap(), in_bytes);
}

#[test]
fn memory_sink_reuse_and_quotas_without_ffmpeg() {
    let dims = ValidDims::try_new(64, 48).unwrap();
    let fps = FrameRate::parse("30").unwrap();
    let dur = NonNeg::try_new(1.0).unwrap();
    let sched = OutputSchedule::build(dur, fps, dims).unwrap();
    let cam = CameraTrack::build(&[], dur, CameraParams::default());
    let cursors = CursorSprites::default();
    let stats = render_to_sink(VideoSource::Blank { dims }, MemorySink::default(), &sched, None, &cam, PosF64::ONE, &cursors).unwrap();
    assert_eq!(stats.frames, 30);
    assert_eq!(stats.unique_renders, 1);

    let evs = vec![mk_ev(0, 0.2, 0.5, 0.5, PointerKind::Click)];
    let pt = PointerTrack::build(&evs, dur, true, PointerParams::default());
    let stats2 = render_to_sink(VideoSource::Blank { dims }, MemorySink::default(), &sched, Some(&pt), &cam, PosF64::ONE, &cursors).unwrap();
    assert_eq!(stats2.frames, 30);
    assert!(stats2.unique_renders < stats2.frames && stats2.unique_renders > 1);

    let too_long = NonNeg::try_new(MAX_FRAMES as f64 / fps.as_f64() + 1.0).unwrap();
    assert!(matches!(OutputSchedule::build(too_long, fps, dims), Err(StylusError::Quota(_))));
    assert!(matches!(FrameRate::from_f64(MAX_FPS + 1.0), Err(StylusError::Quota(_))));
}

#[test]
fn property_tests_convex_hull_zero_overshoot_and_lipschitz_continuity() {
    let mut rng = Rng(0x5711_5ca1_f00d_beef);
    let p_params = PointerParams::default();
    let c_params = CameraParams::default();

    for _ in 0..200 {
        let dur_v = rng.range(0.5, 6.0);
        let dur = NonNeg::try_new(dur_v).unwrap();
        let n = 1 + (rng.next_u64() as usize % 8);
        let mut events = Vec::with_capacity(n);
        let mut kfs = Vec::with_capacity(n);
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (1.0_f64, 0.0_f64, 1.0_f64, 0.0_f64);
        let mut max_z = 1.0_f64;

        for i in 0..n {
            let t = NonNeg::try_new(rng.range(0.0, dur_v)).unwrap();
            let (x, y) = (rng.f64(), rng.f64());
            min_x = min_x.min(x); max_x = max_x.max(x);
            min_y = min_y.min(y); max_y = max_y.max(y);
            let kind = match rng.next_u64() % 4 {
                0 => PointerKind::Move,
                1 => PointerKind::Click,
                2 => PointerKind::DoubleClick,
                _ => PointerKind::Refused,
            };
            let pos = UnitPoint::try_new(x, y).unwrap();
            events.push(PointerEvent { source_index: i, source_line: None, t, pos, kind, target_box: None, drag_origin: None, cursor: None, visible: None });
            let z = rng.range(1.0, 4.0);
            max_z = max_z.max(z);
            kfs.push(CameraKeyframe { source_index: i, source_line: None, t, focus: pos, zoom: Zoom::try_new(z).unwrap(), hold: NonNeg::try_new(rng.range(0.0, 2.0)).unwrap() });
        }
        events.sort_by(|a, b| a.t.get().total_cmp(&b.t.get()));

        let pt = PointerTrack::build(&events, dur, true, p_params);
        let ct = CameraTrack::build(&kfs, dur, c_params);
        for s in 0..=20 {
            let t = NonNeg::try_new(dur_v * s as f64 / 20.0).unwrap();
            let pf = pt.evaluate(t).unwrap();
            assert!(pf.x >= min_x - 1e-12 && pf.x <= max_x + 1e-12);
            assert!(pf.y >= min_y - 1e-12 && pf.y <= max_y + 1e-12);
            let cf = ct.evaluate(t);
            assert!(cf.zoom >= 1.0 && cf.zoom <= max_z + 1e-9);
            assert!(cf.crop_x >= -1e-12 && cf.crop_x + cf.crop_w <= 1.0 + 1e-12);
            assert!(cf.crop_y >= -1e-12 && cf.crop_y + cf.crop_h <= 1.0 + 1e-12);
        }
    }

    for &z in &[1.0, 1.0001, 1.25, 1.85, 3.5, 10.0] {
        let zoom = Zoom::try_new(z).unwrap();
        for &snap in &[0.0, 0.05, 0.25, 0.45, 0.9] {
            for fx_i in 0..=20 {
                for fy_i in 0..=20 {
                    let focus = UnitPoint::try_new(fx_i as f64 / 20.0, fy_i as f64 / 20.0).unwrap();
                    let vp = place_viewport(zoom, focus, snap);
                    assert!(vp.x.get() <= focus.x.get() + 1e-12 && focus.x.get() <= vp.x.get() + vp.w.get() + 1e-12);
                    assert!(vp.y.get() <= focus.y.get() + 1e-12 && focus.y.get() <= vp.y.get() + vp.h.get() + 1e-12);
                }
            }
        }
    }

    let (sd, dd) = (ValidDims::try_new(64, 48).unwrap(), ValidDims::try_new(48, 36).unwrap());
    let mut src = vec![0u8; sd.rgba_bytes()];
    for y in 0..sd.h {
        for x in 0..sd.w {
            let i = (y as usize * sd.w as usize + x as usize) * 4;
            src[i] = ((x * 3 + y * 5) % 256) as u8;
            src[i + 1] = ((x * 7 + y * 2) % 256) as u8;
            src[i + 2] = ((x * 11 + y * 13) % 256) as u8;
            src[i + 3] = 255;
        }
    }
    let vp = stylus::Viewport {
        x: Unit::try_new(0.13).unwrap(), y: Unit::try_new(0.27).unwrap(),
        w: Unit::try_new(0.41).unwrap(), h: Unit::try_new(0.53).unwrap(),
    };
    let got = crop_and_scale_rgba(&src, sd, vp, dd);
    for dy in 0..dd.h as usize {
        for dx in 0..dd.w as usize {
            let nx = 0.13 + ((dx as f64 + 0.5) / dd.w as f64) * 0.41;
            let ny = 0.27 + ((dy as f64 + 0.5) / dd.h as f64) * 0.53;
            let sx = (nx * sd.w as f64 - 0.5).clamp(0.0, (sd.w - 1) as f64);
            let sy = (ny * sd.h as f64 - 0.5).clamp(0.0, (sd.h - 1) as f64);
            let (x0, y0) = (sx.floor() as usize, sy.floor() as usize);
            let (x1, y1) = ((x0 + 1).min(sd.w as usize - 1), (y0 + 1).min(sd.h as usize - 1));
            let (fx, fy) = (sx - x0 as f64, sy - y0 as f64);
            let i = (dy * dd.w as usize + dx) * 4;
            for c in 0..3 {
                let p = [
                    src[(y0 * sd.w as usize + x0) * 4 + c],
                    src[(y0 * sd.w as usize + x1) * 4 + c],
                    src[(y1 * sd.w as usize + x0) * 4 + c],
                    src[(y1 * sd.w as usize + x1) * 4 + c],
                ];
                assert!(got[i + c] >= *p.iter().min().unwrap() && got[i + c] <= *p.iter().max().unwrap());
                let ref_v = ((p[0] as f64 * (1.0 - fx) + p[1] as f64 * fx) * (1.0 - fy)
                    + (p[2] as f64 * (1.0 - fx) + p[3] as f64 * fx) * fy).round().clamp(0.0, 255.0);
                assert!((got[i + c] as f64 - ref_v).abs() <= 2.0);
            }
            assert_eq!(got[i + 3], 255);
        }
    }

    let yuv_dims = ValidDims::try_new(4, 4).unwrap();
    let mut solid = vec![0u8; yuv_dims.rgba_bytes()];
    for px in solid.as_chunks_mut::<4>().0 { px.copy_from_slice(&[100, 150, 200, 255]); }
    let mut yuv = Vec::new();
    rgba_to_yuv420p_into(&solid, yuv_dims, &mut yuv);
    assert!(yuv[..16].iter().all(|&y| y == (((66 * 100 + 129 * 150 + 25 * 200 + 128) >> 8) + 16) as u8));
    assert!(yuv[16..20].iter().all(|&u| u == (((-38 * 100 - 74 * 150 + 112 * 200 + 128) >> 8) + 128) as u8));
    assert!(yuv[20..24].iter().all(|&v| v == (((112 * 100 - 94 * 150 - 18 * 200 + 128) >> 8) + 128) as u8));
}

#[test]
fn custom_cursor_sprites_switch_and_invalidate_cache() {
    let dir = TestDir::new("cursor_switch");
    let red_path = dir.file("red.png");
    let green_path = dir.file("green.png");
    write_solid_png(&red_path, 16, 16, 255, 0, 0);
    write_solid_png(&green_path, 16, 16, 0, 255, 0);
    let cursors_json = dir.write_file(
        "cursors.json",
        r#"{"red":{"path":"red.png","hotspot":[0.0,0.0]},"green":{"path":"green.png","hotspot":[1.0,1.0]}}"#,
    );
    let ev_path = dir.write_file(
        "ev.jsonl",
        "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"cursor\":\"red\"}\n\
         {\"t\":0.2,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"cursor\":\"green\"}\n",
    );
    let f0_path = dir.file("f0.png");
    let f2_path = dir.file("f2.png");
    run_ok(&[
        "frame", "--blank", "160x120", "--duration", "0.4", "--fps", "10",
        "--events", ev_path.to_str().unwrap(), "--cursors", cursors_json.to_str().unwrap(),
        "--at-frame", "0", "--out", f0_path.to_str().unwrap(),
    ], None);
    run_ok(&[
        "frame", "--blank", "160x120", "--duration", "0.4", "--fps", "10",
        "--events", ev_path.to_str().unwrap(), "--cursors", cursors_json.to_str().unwrap(),
        "--at-frame", "2", "--out", f2_path.to_str().unwrap(),
    ], None);
    let f0 = Pixmap::load_png(&f0_path).unwrap();
    let f2 = Pixmap::load_png(&f2_path).unwrap();
    let p_br_0 = f0.pixel(83, 63).unwrap();
    let p_tl_0 = f0.pixel(76, 56).unwrap();
    assert!(p_br_0.red() > 240 && p_br_0.green() < 15 && p_br_0.blue() < 15);
    assert!(p_tl_0.red() < 60 && p_tl_0.green() < 60);
    let p_br_2 = f2.pixel(83, 63).unwrap();
    let p_tl_2 = f2.pixel(76, 56).unwrap();
    assert!(p_tl_2.green() > 240 && p_tl_2.red() < 15 && p_tl_2.blue() < 15);
    assert!(p_br_2.red() < 60 && p_br_2.green() < 60);

    let reg = parse_cursor_registry(&fs::read_to_string(&cursors_json).unwrap(), Some(&dir.path)).unwrap();
    let sprites = CursorSprites::load(&reg).unwrap();
    let dims = ValidDims::try_new(160, 120).unwrap();
    let sched = OutputSchedule::build(NonNeg::try_new(0.4).unwrap(), FrameRate::try_new(10, 1).unwrap(), dims).unwrap();
    let mut e0 = mk_ev(0, 0.0, 0.5, 0.5, PointerKind::Move);
    e0.cursor = Some("red".into());
    let mut e1 = mk_ev(1, 0.2, 0.5, 0.5, PointerKind::Move);
    e1.cursor = Some("green".into());
    let pt = PointerTrack::build(&[e0, e1], sched.requested_duration, false, PointerParams::default());
    let ct = CameraTrack::build(&[], sched.requested_duration, CameraParams::default());
    let stats = render_to_sink(VideoSource::Blank { dims }, MemorySink::default(), &sched, Some(&pt), &ct, PosF64::ONE, &sprites).unwrap();
    assert_eq!(stats.frames, 4);
    assert_eq!(stats.unique_renders, 2);
}

#[test]
fn cursor_visibility_toggle_hides_and_restores_sprite() {
    let dir = TestDir::new("cursor_vis");
    write_solid_png(&dir.file("red.png"), 16, 16, 255, 0, 0);
    let cursors_json = dir.write_file(
        "cursors.json",
        r#"{"red":{"path":"red.png","hotspot":[0.5,0.5]}}"#,
    );
    let ev_path = dir.write_file(
        "ev.jsonl",
        "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"cursor\":\"red\",\"visible\":false}\n\
         {\"t\":0.2,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"visible\":true}\n",
    );
    let f0_path = dir.file("f0.png");
    let f2_path = dir.file("f2.png");
    let blank_path = dir.file("blank.png");
    run_ok(&[
        "frame", "--blank", "160x120", "--duration", "0.4", "--fps", "10",
        "--at-frame", "0", "--out", blank_path.to_str().unwrap(),
    ], None);
    run_ok(&[
        "frame", "--blank", "160x120", "--duration", "0.4", "--fps", "10",
        "--events", ev_path.to_str().unwrap(), "--cursors", cursors_json.to_str().unwrap(),
        "--at-frame", "0", "--out", f0_path.to_str().unwrap(),
    ], None);
    run_ok(&[
        "frame", "--blank", "160x120", "--duration", "0.4", "--fps", "10",
        "--events", ev_path.to_str().unwrap(), "--cursors", cursors_json.to_str().unwrap(),
        "--at-frame", "2", "--out", f2_path.to_str().unwrap(),
    ], None);
    let blank = Pixmap::load_png(&blank_path).unwrap();
    let f0 = Pixmap::load_png(&f0_path).unwrap();
    let f2 = Pixmap::load_png(&f2_path).unwrap();
    assert_eq!(f0.data(), blank.data());
    let p_mid = f2.pixel(80, 60).unwrap();
    assert!(p_mid.red() > 240 && p_mid.green() < 15 && p_mid.blue() < 15);

    let rows = parse_jsonl(&run_ok(&[
        "trace", "--events", ev_path.to_str().unwrap(), "--cursors", cursors_json.to_str().unwrap(),
        "--duration", "0.4", "--fps", "10",
    ], None));
    assert_eq!(rows[0]["pointer"]["visible"], Value::Bool(false));
    assert_eq!(rows[0]["pointer"]["cursor"], Value::String("red".into()));
    assert!(rows[2]["pointer"].get("visible").is_none());
    assert_eq!(rows[2]["pointer"]["cursor"], Value::String("red".into()));
}

#[test]
fn cursor_validation_errors_and_same_timestamp_switch() {
    let dir = TestDir::new("cursor_val");
    write_solid_png(&dir.file("red.png"), 8, 8, 255, 0, 0);
    write_solid_png(&dir.file("green.png"), 8, 8, 0, 255, 0);
    let ev_unknown = dir.write_file("ev_u.jsonl", "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"cursor\":\"hand\"}\n");
    let out_no_reg = run_stylus(&["check", "--events", ev_unknown.to_str().unwrap()], None);
    assert_eq!(out_no_reg.status.code(), Some(1));

    let reg = dir.write_file("cursors.json", r#"{"red":{"path":"red.png","hotspot":[0.0,0.0]},"green":{"path":"green.png","hotspot":[0.5,0.5]}}"#);
    let out_missing = run_stylus(&["check", "--events", ev_unknown.to_str().unwrap(), "--cursors", reg.to_str().unwrap()], None);
    assert_eq!(out_missing.status.code(), Some(1));

    let bad_reg = dir.write_file("bad.json", r#"{"red":{"path":"red.png","hotspot":[1.5,0.0]}}"#);
    let out_bad_hot = run_stylus(&["check", "--cursors", bad_reg.to_str().unwrap()], None);
    assert_eq!(out_bad_hot.status.code(), Some(1));

    let ev_same_t = dir.write_file(
        "ev_same.jsonl",
        "{\"t\":0.5,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"cursor\":\"red\"}\n\
         {\"t\":0.5,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"cursor\":\"green\"}\n",
    );
    let report: Value = serde_json::from_str(&run_ok(&[
        "check", "--blank", "160x120", "--duration", "1.0", "--fps", "10",
        "--events", ev_same_t.to_str().unwrap(), "--cursors", reg.to_str().unwrap(),
    ], None)).unwrap();
    assert!(!report["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "duplicate_event_at_same_time"));
}
