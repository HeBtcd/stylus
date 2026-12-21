use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use stylus::{
    CameraKeyframe, CameraParams, CameraTrack, MAX_FPS, MAX_FRAMES, MemorySink,
    NonNeg, PointerEvent, PointerKind, PointerParams, PointerTrack, PosF64, StylusError, Unit,
    UnitPoint, ValidDims, VideoSource, Zoom, crop_and_scale_rgba, place_viewport, render_to_sink,
    rgba_to_yuv420p_into,
};
use tiny_skia::Pixmap;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TestDir { path: PathBuf }

impl TestDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("stylus_st_{label}_{}_{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
    fn file(&self, name: &str) -> PathBuf { self.path.join(name) }
    fn write_file(&self, name: &str, contents: &str) -> PathBuf {
        let p = self.file(name);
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

fn parse_jsonl(text: &str) -> Vec<Value> {
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn write_solid_png(path: &PathBuf, w: u32, h: u32, r: u8, g: u8, b: u8) {
    let mut pm = Pixmap::new(w, h).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    pm.save_png(path).unwrap();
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
fn validate_ir_bounds_legacy_rejection_and_exit_codes() {
    let dir = TestDir::new("validate");
    let ev = dir.write_file("ev.jsonl", concat!(
        "{\"t\":0.1,\"x\":0.2,\"y\":0.3,\"kind\":\"move\"}\n",
        "{\"t\":0.6,\"x\":0.8,\"y\":0.7,\"kind\":\"click\"}\n",
        "{\"t\":0.9,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"drag_origin\":[0.2,0.3]}\n",
    ));
    let cam = dir.write_file("cam.jsonl", "{\"t\":0.2,\"x\":0.5,\"y\":0.5,\"zoom\":2.0,\"hold\":0.4}\n");
    assert_eq!(run_stylus(&["validate", "--events", ev.to_str().unwrap()], None).status.code(), Some(0));
    assert_eq!(run_stylus(&["validate", "--camera", cam.to_str().unwrap()], None).status.code(), Some(0));
    assert_eq!(run_stylus(&["validate", "--events", ev.to_str().unwrap(), "--camera", cam.to_str().unwrap()], None).status.code(), Some(0));
    assert_eq!(run_stylus(&["validate"], None).status.code(), Some(2));

    let arr = dir.write_file("arr.json", r#"[{"t":0,"x":100,"y":200,"kind":"click","target_box":{"x":80,"y":180,"w":40,"h":40},"drag_origin":[50,100]}]"#);
    assert_eq!(run_stylus(&["validate", "--events", arr.to_str().unwrap(), "--coords", "pixels", "--width", "640", "--height", "480"], None).status.code(), Some(0));
    assert_eq!(run_stylus(&["validate", "--events", arr.to_str().unwrap(), "--coords", "pixels", "--width", "640"], None).status.code(), Some(1));

    let oob_drag = dir.write_file("oob_drag.jsonl", "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"move\",\"drag_origin\":[1.2,0.5]}\n");
    assert_eq!(run_stylus(&["validate", "--events", oob_drag.to_str().unwrap()], None).status.code(), Some(1));

    for bad in [
        "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"drag_start\"}\n",
        "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"right_click\"}\n",
        "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"scroll\"}\n",
        "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"click\",\"cursor\":\"arrow\"}\n",
    ] {
        assert_eq!(run_stylus(&["validate", "--events", "-"], Some(bad)).status.code(), Some(2));
    }

    assert_eq!(run_stylus(&["validate", "--events", "-", "--camera", "-"], Some("")).status.code(), Some(2));
    assert_eq!(run_stylus(&["render", "--events", ev.to_str().unwrap(), "--blank", "50000x50000", "--duration", "0.5", "--out", dir.file("huge.mp4").to_str().unwrap()], None).status.code(), Some(2));
    assert_eq!(run_stylus(&["frame", "--events", ev.to_str().unwrap(), "--blank", "1x1", "--at", "0.1", "--out", dir.file("tiny.png").to_str().unwrap()], None).status.code(), Some(2));
    assert_eq!(run_stylus(&["render", "--blank", "320x240", "--duration", "1.0", "--fps", "999", "--out", dir.file("fps.mp4").to_str().unwrap()], None).status.code(), Some(2));
}

#[test]
fn decoupled_pointer_only_camera_only_media_only_and_composed() {
    let dir = TestDir::new("decoupled");
    let ev = dir.write_file("ev.jsonl", concat!(
        "{\"t\":0.1,\"x\":0.1,\"y\":0.2,\"kind\":\"move\"}\n",
        "{\"t\":0.8,\"x\":0.7,\"y\":0.6,\"kind\":\"click\",\"target_box\":{\"x\":0.68,\"y\":0.58,\"w\":0.04,\"h\":0.04}}\n",
        "{\"t\":1.2,\"x\":0.3,\"y\":0.4,\"kind\":\"move\",\"drag_origin\":[0.3,0.4]}\n",
        "{\"t\":1.6,\"x\":0.8,\"y\":0.5,\"kind\":\"move\"}\n",
        "{\"t\":2.2,\"x\":0.85,\"y\":0.82,\"kind\":\"refused\"}\n",
    ));
    let cam = dir.write_file("cam.jsonl", "{\"t\":0.2,\"x\":0.25,\"y\":0.75,\"zoom\":3.0,\"hold\":0.4}\n");

    let ptr_only = parse_jsonl(&run_ok(&["trace", "--events", ev.to_str().unwrap(), "--no-auto-zoom", "--duration", "2.6", "--fps", "20"], None));
    assert!(ptr_only.iter().all(|r| r["camera"]["zoom"].as_f64() == Some(1.0)));
    assert!((ptr_only[16]["pointer"]["x"].as_f64().unwrap() - 0.7).abs() < 1e-9);
    assert_eq!(ptr_only[28]["pointer"]["dragging"].as_bool(), Some(true));
    assert_eq!(ptr_only[46]["pointer"]["refused"].as_bool(), Some(true));

    let cam_only = parse_jsonl(&run_ok(&["trace", "--camera", cam.to_str().unwrap(), "--duration", "2.6", "--fps", "20"], None));
    assert!(cam_only.iter().all(|r| r["pointer"].is_null()));
    assert!((cam_only[4]["camera"]["zoom"].as_f64().unwrap() - 3.0).abs() < 1e-6);
    assert_eq!(cam_only[44]["camera"]["zoom"].as_f64(), Some(1.0));

    let both = parse_jsonl(&run_ok(&["trace", "--events", ev.to_str().unwrap(), "--camera", cam.to_str().unwrap(), "--duration", "2.6", "--fps", "20"], None));
    assert!((both[4]["camera"]["zoom"].as_f64().unwrap() - 3.0).abs() < 1e-6);
    assert!(both[44]["camera"]["zoom"].as_f64().unwrap() > 1.5);

    let media_only = parse_jsonl(&run_ok(&["trace", "--duration", "0.5", "--fps", "10"], None));
    assert!(media_only.iter().all(|r| r["pointer"].is_null() && r["camera"]["zoom"].as_f64() == Some(1.0)));

    let png = dir.file("cam_only.png");
    run_ok(&["frame", "--camera", cam.to_str().unwrap(), "--blank", "320x240", "--at", "0.2", "--out", png.to_str().unwrap()], None);
    assert!(png.exists());
}

#[test]
fn memory_sink_reuse_and_quotas_without_ffmpeg() {
    let dims = ValidDims::try_new(64, 48).unwrap();
    let fps = PosF64::try_new(30.0).unwrap();
    let dur = NonNeg::try_new(1.0).unwrap();
    let cam = CameraTrack::build(&[], dur, CameraParams::default());
    let sink = MemorySink::default();
    let stats = render_to_sink(VideoSource::Blank { dims, duration: dur }, sink, fps, None, &cam, PosF64::ONE, dims, dur).unwrap();
    assert_eq!(stats.frames, 30);
    assert_eq!(stats.unique_renders, 1);

    let evs = vec![PointerEvent {
        t: NonNeg::try_new(0.2).unwrap(),
        pos: UnitPoint::try_new(0.5, 0.5).unwrap(),
        kind: PointerKind::Click,
        target_box: None,
        drag_origin: None,
    }];
    let pt = PointerTrack::build(&evs, dur, true, PointerParams::default());
    let stats2 = render_to_sink(VideoSource::Blank { dims, duration: dur }, MemorySink::default(), fps, Some(&pt), &cam, PosF64::ONE, dims, dur).unwrap();
    assert_eq!(stats2.frames, 30);
    assert!(stats2.unique_renders < stats2.frames && stats2.unique_renders > 1);

    let too_long = NonNeg::try_new(MAX_FRAMES as f64 / fps.get() + 1.0).unwrap();
    let err = render_to_sink(VideoSource::Blank { dims, duration: too_long }, MemorySink::default(), fps, None, &cam, PosF64::ONE, dims, too_long).unwrap_err();
    assert!(matches!(err, StylusError::Quota(_)));

    let too_fast = PosF64::try_new(MAX_FPS + 1.0).unwrap();
    let err2 = render_to_sink(VideoSource::Blank { dims, duration: dur }, MemorySink::default(), too_fast, None, &cam, PosF64::ONE, dims, dur).unwrap_err();
    assert!(matches!(err2, StylusError::Quota(_)));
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

        for _ in 0..n {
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
            events.push(PointerEvent { t, pos, kind, target_box: None, drag_origin: None });
            let z = rng.range(1.0, 4.0);
            max_z = max_z.max(z);
            kfs.push(CameraKeyframe { t, focus: pos, zoom: Zoom::try_new(z).unwrap(), hold: NonNeg::try_new(rng.range(0.0, 2.0)).unwrap() });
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

    for &(gap_a, gap_b, d_a, d_b) in &[(0.119, 0.121, 0.4, 0.4), (0.499, 0.501, 0.02, 0.02), (0.4, 0.4, 0.0049, 0.0051)] {
        let mk = |gap: f64, d: f64| {
            let evs = vec![
                PointerEvent { t: NonNeg::try_new(0.1).unwrap(), pos: UnitPoint::try_new(0.2, 0.3).unwrap(), kind: PointerKind::Move, target_box: None, drag_origin: None },
                PointerEvent { t: NonNeg::try_new(0.1 + gap).unwrap(), pos: UnitPoint::try_new(0.2 + d, 0.3).unwrap(), kind: PointerKind::Move, target_box: None, drag_origin: None },
            ];
            PointerTrack::build(&evs, NonNeg::try_new(1.0).unwrap(), true, p_params)
        };
        let (p1, p2) = (mk(gap_a, d_a), mk(gap_b, d_b));
        for step in 0..=200 {
            let t = NonNeg::try_new(step as f64 / 200.0).unwrap();
            let (f1, f2) = (p1.evaluate(t).unwrap(), p2.evaluate(t).unwrap());
            assert!((f1.x - f2.x).abs() < 0.03);
        }
    }

    let mk_cam = |gap: f64| {
        let kfs = vec![
            CameraKeyframe { t: NonNeg::try_new(0.5).unwrap(), focus: UnitPoint::try_new(0.2, 0.2).unwrap(), zoom: Zoom::try_new(2.2).unwrap(), hold: NonNeg::try_new(1.2).unwrap() },
            CameraKeyframe { t: NonNeg::try_new(0.5 + gap).unwrap(), focus: UnitPoint::try_new(0.8, 0.8).unwrap(), zoom: Zoom::try_new(2.2).unwrap(), hold: NonNeg::try_new(1.2).unwrap() },
        ];
        CameraTrack::build(&kfs, NonNeg::try_new(5.0).unwrap(), c_params)
    };
    let (c1, c2) = (mk_cam(2.599), mk_cam(2.601));
    for step in 0..=500 {
        let t = NonNeg::try_new(step as f64 / 100.0).unwrap();
        let (f1, f2) = (c1.evaluate(t), c2.evaluate(t));
        assert!((f1.zoom - f2.zoom).abs() < 0.015);
        assert!((f1.crop_x - f2.crop_x).abs() < 0.015);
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
}

#[test]
fn frame_render_ffmpeg_swar_yuv_and_determinism() {
    let dir = TestDir::new("e2e");
    let frames_dir = dir.file("frames");
    fs::create_dir_all(&frames_dir).unwrap();
    write_solid_png(&frames_dir.join("000.png"), 320, 240, 24, 30, 42);
    write_solid_png(&frames_dir.join("001.png"), 320, 240, 36, 48, 66);

    let manifest = dir.write_file("manifest.jsonl", "{\"t\":0.0,\"path\":\"frames/000.png\"}\n{\"t\":0.9,\"path\":\"frames/001.png\"}\n");
    let ev = dir.write_file("ev.jsonl", concat!(
        "{\"t\":0.2,\"x\":120,\"y\":100,\"kind\":\"click\"}\n",
        "{\"t\":0.8,\"x\":100,\"y\":120,\"kind\":\"move\",\"drag_origin\":[100,120]}\n",
        "{\"t\":1.1,\"x\":220,\"y\":120,\"kind\":\"move\"}\n",
        "{\"t\":1.6,\"x\":240,\"y\":160,\"kind\":\"refused\"}\n",
    ));

    let grid_png = dir.file("grid.png");
    let meta: Value = serde_json::from_str(&run_ok(&[
        "frame", "--events", ev.to_str().unwrap(), "--frame-manifest", manifest.to_str().unwrap(),
        "--coords", "pixels", "--at", "0.25,1.0,1.65", "--cols", "2", "--out", grid_png.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(meta["tile_width"].as_u64(), Some(480));
    assert_eq!(meta["cols"].as_u64(), Some(2));
    assert_eq!(meta["rows"].as_u64(), Some(2));

    let ref_png = dir.file("refused.png");
    run_ok(&[
        "frame", "--events", ev.to_str().unwrap(), "--frames", frames_dir.to_str().unwrap(), "--step-duration", "1.0",
        "--coords", "pixels", "--no-auto-zoom", "--at", "1.65", "--out", ref_png.to_str().unwrap(),
    ], None);
    let pm = Pixmap::decode_png(&fs::read(&ref_png).unwrap()).unwrap();
    let (mut red_px, mut dark_cursor_px) = (0usize, 0usize);
    for y in 140..190 {
        for x in 220..265 {
            let p = pm.pixel(x, y).unwrap();
            if p.red() > p.green().saturating_add(60) && p.red() > p.blue().saturating_add(60) { red_px += 1; }
            if p.red() < 30 && p.green() < 30 && p.blue() < 35 { dark_cursor_px += 1; }
        }
    }
    assert!(red_px > 12 && dark_cursor_px > 12);

    let mp4 = dir.file("out.mp4");
    let summary: Value = serde_json::from_str(&run_ok(&[
        "render", "--events", ev.to_str().unwrap(), "--blank", "321x241", "--duration", "1.0", "--fps", "30",
        "--coords", "pixels", "--out", mp4.to_str().unwrap(),
    ], None)).unwrap();
    assert_eq!(summary["width"].as_u64(), Some(322));
    assert_eq!(summary["height"].as_u64(), Some(242));
    assert_eq!(summary["frames"].as_u64(), Some(30));

    let probe = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,pix_fmt,width,height,nb_frames", "-of", "json", mp4.to_str().unwrap()])
        .output().unwrap();
    assert!(probe.status.success());
    let s = &serde_json::from_slice::<Value>(&probe.stdout).unwrap()["streams"][0];
    assert_eq!(s["codec_name"].as_str(), Some("h264"));
    assert_eq!(s["pix_fmt"].as_str(), Some("yuv420p"));
    assert_eq!(s["width"].as_u64(), Some(322));
    assert_eq!(s["nb_frames"].as_str(), Some("30"));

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

    let det_a = run_ok(&["trace", "--events", ev.to_str().unwrap(), "--coords", "pixels", "--width", "320", "--height", "240", "--duration", "1.0", "--fps", "30"], None);
    let det_b = run_ok(&["trace", "--events", ev.to_str().unwrap(), "--coords", "pixels", "--width", "320", "--height", "240", "--duration", "1.0", "--fps", "30"], None);
    assert_eq!(det_a, det_b);
}
