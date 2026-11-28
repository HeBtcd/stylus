use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use tiny_skia::Pixmap;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("stylus_e2e_{label}_{pid}_{id}"));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn write_file(&self, name: &str, contents: &str) -> PathBuf {
        let p = self.file(name);
        fs::write(&p, contents).unwrap();
        p
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn stylus_bin() -> &'static str {
    env!("CARGO_BIN_EXE_stylus")
}

fn run_stylus(args: &[&str], stdin_data: Option<&str>) -> Output {
    let mut cmd = Command::new(stylus_bin());
    cmd.args(args);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin_data {
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn run_stylus_ok(args: &[&str], stdin_data: Option<&str>) -> String {
    let out = run_stylus(args, stdin_data);
    assert_eq!(
        out.status.code(),
        Some(0),
        "expected exit 0 for {:?}, got {:?}, stderr: {}",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn parse_jsonl(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

fn ffprobe_json(path: &Path) -> Value {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-count_frames",
            "-show_entries",
            "stream=codec_name,width,height,nb_frames,nb_read_frames,duration,r_frame_rate,avg_frame_rate",
            "-show_entries",
            "format=format_name,duration",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffprobe failed on {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn create_solid_mp4(
    path: &Path,
    width: u32,
    height: u32,
    fps: u32,
    duration_s: f64,
    hex_color: &str,
) {
    let source = format!("color=c={hex_color}:s={width}x{height}:r={fps}:d={duration_s:.3}");
    let out = Command::new("ffmpeg")
        .args([
            "-y", "-v", "error", "-f", "lavfi", "-i", &source, "-c:v", "libx264", "-pix_fmt",
            "yuv420p",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg fixture creation failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn parse_duration_field(v: &Value) -> f64 {
    match v {
        Value::String(s) => s.parse::<f64>().unwrap(),
        Value::Number(n) => n.as_f64().unwrap(),
        other => panic!("unexpected duration value: {other:?}"),
    }
}

fn pixel_rgba(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * pixmap.width() + x) * 4) as usize;
    let d = pixmap.data();
    [d[idx], d[idx + 1], d[idx + 2], d[idx + 3]]
}

#[test]
fn validate_jsonl_and_json_array_normalized_exit_0() {
    let dir = TestDir::new("validate_formats");
    let jsonl = concat!(
        "{\"t\":0.0,\"x\":0.1,\"y\":0.2,\"kind\":\"move\",\"cursor\":\"arrow\"}\n",
        "\n",
        "{\"t\":0.4,\"x\":0.3,\"y\":0.4,\"kind\":\"click\",\"cursor\":\"hand\",\"target_box\":{\"x\":0.25,\"y\":0.35,\"w\":0.1,\"h\":0.1}}\n",
        "{\"t\":0.8,\"x\":0.5,\"y\":0.5,\"kind\":\"right_click\",\"cursor\":\"text\"}\n",
        "{\"t\":1.2,\"x\":0.6,\"y\":0.6,\"kind\":\"double_click\",\"cursor\":\"crosshair\"}\n",
        "{\"t\":1.6,\"x\":0.7,\"y\":0.7,\"kind\":\"drag_start\"}\n",
        "{\"t\":1.8,\"x\":0.8,\"y\":0.7,\"kind\":\"drag_move\"}\n",
        "{\"t\":2.0,\"x\":0.9,\"y\":0.7,\"kind\":\"drag_end\"}\n",
        "{\"t\":2.2,\"x\":0.9,\"y\":0.7,\"kind\":\"scroll\",\"dx\":0.0,\"dy\":-120.0,\"cursor\":\"hidden\"}\n"
    );
    let jsonl_path = dir.write_file("events.jsonl", jsonl);
    let out = run_stylus(&["validate", jsonl_path.to_str().unwrap()], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());

    let array = r#"[
        {"t": 0.9, "x": 0.8, "y": 0.9, "kind": "up"},
        {"t": 0.1, "x": 0.0, "y": 1.0, "kind": "down"}
    ]"#;
    let array_path = dir.write_file("events.json", array);
    let out_arr = run_stylus(&["validate", array_path.to_str().unwrap()], None);
    assert_eq!(out_arr.status.code(), Some(0));

    let empty_path = dir.write_file("empty.jsonl", "   \n\n");
    let out_empty = run_stylus(&["validate", empty_path.to_str().unwrap()], None);
    assert_eq!(out_empty.status.code(), Some(0));
}

#[test]
fn validate_stdin_dash_exit_0_and_1() {
    let valid = "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n";
    let ok = run_stylus(&["validate", "-"], Some(valid));
    assert_eq!(ok.status.code(), Some(0));

    let out_of_range = "[{\"t\":0.0,\"x\":1.2,\"y\":0.5,\"kind\":\"click\"}]";
    let bad = run_stylus(&["validate", "-"], Some(out_of_range));
    assert_eq!(bad.status.code(), Some(1));
    assert!(!bad.stderr.is_empty());
}

#[test]
fn validate_pixels_coords_and_dimensions() {
    let dir = TestDir::new("validate_pixels");
    let events = concat!(
        "{\"t\":0.0,\"x\":0.0,\"y\":0.0,\"kind\":\"move\"}\n",
        "{\"t\":0.5,\"x\":1920.0,\"y\":1080.0,\"kind\":\"click\",\"target_box\":{\"x\":1800.0,\"y\":1000.0,\"w\":120.0,\"h\":80.0}}\n"
    );
    let p = dir.write_file("px.jsonl", events);
    let p_str = p.to_str().unwrap();

    let ok = run_stylus(
        &[
            "validate", p_str, "--coords", "pixels", "--width", "1920", "--height", "1080",
        ],
        None,
    );
    assert_eq!(ok.status.code(), Some(0));

    let missing_dims = run_stylus(&["validate", p_str, "--coords", "pixels"], None);
    assert_eq!(missing_dims.status.code(), Some(1));

    let single_dim = run_stylus(
        &["validate", p_str, "--coords", "pixels", "--width", "1920"],
        None,
    );
    assert_eq!(single_dim.status.code(), Some(1));

    let zero_dim = run_stylus(
        &[
            "validate", p_str, "--coords", "pixels", "--width", "0", "--height", "1080",
        ],
        None,
    );
    assert_eq!(zero_dim.status.code(), Some(1));

    let overflow_px = dir.write_file(
        "px_bad.jsonl",
        "{\"t\":0.0,\"x\":1921.0,\"y\":500.0,\"kind\":\"click\"}\n",
    );
    let over = run_stylus(
        &[
            "validate",
            overflow_px.to_str().unwrap(),
            "--coords",
            "pixels",
            "--width",
            "1920",
            "--height",
            "1080",
        ],
        None,
    );
    assert_eq!(over.status.code(), Some(1));
}

#[test]
fn validate_semantic_errors_exit_1() {
    let dir = TestDir::new("validate_semantic");
    for (name, payload) in [
        (
            "neg_t.jsonl",
            "{\"t\":-0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
        ),
        (
            "neg_x.jsonl",
            "{\"t\":0.0,\"x\":-0.01,\"y\":0.5,\"kind\":\"click\"}\n",
        ),
        (
            "hi_y.jsonl",
            "{\"t\":0.0,\"x\":0.5,\"y\":1.01,\"kind\":\"click\"}\n",
        ),
        (
            "bad_box.jsonl",
            "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\",\"target_box\":{\"x\":0.1,\"y\":0.1,\"w\":0.0,\"h\":0.2}}\n",
        ),
    ] {
        let p = dir.write_file(name, payload);
        let out = run_stylus(&["validate", p.to_str().unwrap()], None);
        assert_eq!(out.status.code(), Some(1), "case {name} did not exit 1");
    }
}

#[test]
fn validate_strict_unknown_fields_and_errors_exit_2() {
    let dir = TestDir::new("validate_exit2");

    let unknown_ev_field = dir.write_file(
        "unknown_ev.jsonl",
        "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\",\"extra\":true}\n",
    );
    let r1 = run_stylus(&["validate", unknown_ev_field.to_str().unwrap()], None);
    assert_eq!(r1.status.code(), Some(2));

    let unknown_box_field = dir.write_file(
        "unknown_box.jsonl",
        "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"click\",\"target_box\":{\"x\":0.1,\"y\":0.1,\"w\":0.2,\"h\":0.2,\"margin\":5}}\n",
    );
    let r2 = run_stylus(&["validate", unknown_box_field.to_str().unwrap()], None);
    assert_eq!(r2.status.code(), Some(2));

    let unknown_kind = dir.write_file(
        "unknown_kind.jsonl",
        "{\"t\":0.0,\"x\":0.5,\"y\":0.5,\"kind\":\"triple_click\"}\n",
    );
    let r3 = run_stylus(&["validate", unknown_kind.to_str().unwrap()], None);
    assert_eq!(r3.status.code(), Some(2));

    let bad_json = dir.write_file("malformed.json", "[{\"t\": 0.0,");
    let r4 = run_stylus(&["validate", bad_json.to_str().unwrap()], None);
    assert_eq!(r4.status.code(), Some(2));

    let missing_file = dir.file("does_not_exist.jsonl");
    let r5 = run_stylus(&["validate", missing_file.to_str().unwrap()], None);
    assert_eq!(r5.status.code(), Some(2));

    let r6 = run_stylus(&["validate", "--unknown-flag", "-"], Some(""));
    assert_eq!(r6.status.code(), Some(2));

    let r7 = run_stylus(
        &["trace", "-", "--duration", "0.5", "--config", "-"],
        Some("{}"),
    );
    assert_eq!(r7.status.code(), Some(2));
}

#[test]
fn trace_discrete_move_synthesis_vs_no_synthesize() {
    let dir = TestDir::new("trace_synth");
    let events = concat!(
        "{\"t\":0.0,\"x\":0.1,\"y\":0.2,\"kind\":\"move\"}\n",
        "{\"t\":1.0,\"x\":0.8,\"y\":0.7,\"kind\":\"click\"}\n"
    );
    let p = dir.write_file("events.jsonl", events);
    let p_str = p.to_str().unwrap();

    let synth_stdout = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "1.2",
            "--fps",
            "50",
            "--no-auto-zoom",
        ],
        None,
    );
    let synth_rows = parse_jsonl(&synth_stdout);
    assert_eq!(synth_rows.len(), 61);

    let mid_synth = &synth_rows[30]["pointer"];
    let sx = mid_synth["x"].as_f64().unwrap();
    let sy = mid_synth["y"].as_f64().unwrap();
    let svx = mid_synth["vx"].as_f64().unwrap();
    let svy = mid_synth["vy"].as_f64().unwrap();
    let srot = mid_synth["rotation"].as_f64().unwrap();
    assert!(sx > 0.25 && sx < 0.75, "expected mid-flight x, got {sx}");
    assert!(sy > 0.30 && sy < 0.65, "expected mid-flight y, got {sy}");
    assert!(svx.hypot(svy) > 0.2, "expected non-trivial speed");
    assert!(srot.abs() > 1e-4, "expected non-zero motion tilt");

    let dx = 0.7_f64;
    let dy = 0.5_f64;
    let chord_len = dx.hypot(dy);
    let perp_dist = ((sx - 0.1) * dy - (sy - 0.2) * dx).abs() / chord_len;
    assert!(
        perp_dist > 0.01,
        "expected arced trajectory off chord, got {perp_dist}"
    );

    let nosynth_stdout = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "1.2",
            "--fps",
            "50",
            "--no-auto-zoom",
            "--no-synthesize",
            "--no-zero-phase",
        ],
        None,
    );
    let nosynth_rows = parse_jsonl(&nosynth_stdout);
    let mid_nosynth = &nosynth_rows[30]["pointer"];
    let nx = mid_nosynth["x"].as_f64().unwrap();
    let ny = mid_nosynth["y"].as_f64().unwrap();
    assert!(
        (nx - 0.1).abs() < 1e-6,
        "expected stationary x before anchor window, got {nx}"
    );
    assert!(
        (ny - 0.2).abs() < 1e-6,
        "expected stationary y before anchor window, got {ny}"
    );
}

#[test]
fn trace_exact_click_anchoring_and_ripple() {
    let dir = TestDir::new("trace_anchor");
    let events = concat!(
        "{\"t\":0.0,\"x\":0.1,\"y\":0.1,\"kind\":\"move\"}\n",
        "{\"t\":0.5,\"x\":0.75,\"y\":0.25,\"kind\":\"click\"}\n",
        "{\"t\":1.05,\"x\":0.3,\"y\":0.8,\"kind\":\"double_click\"}\n",
        "{\"t\":1.5,\"x\":0.6,\"y\":0.4,\"kind\":\"right_click\"}\n"
    );
    let p = dir.write_file("clicks.jsonl", events);
    let p_str = p.to_str().unwrap();

    let stdout = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "2.0",
            "--fps",
            "100",
            "--no-auto-zoom",
        ],
        None,
    );
    let rows = parse_jsonl(&stdout);
    assert_eq!(rows.len(), 201);

    let at_50 = &rows[50]["pointer"];
    assert!((at_50["x"].as_f64().unwrap() - 0.75).abs() < 1e-9);
    assert!((at_50["y"].as_f64().unwrap() - 0.25).abs() < 1e-9);
    assert!(at_50["click_progress"].as_f64().unwrap() <= 1e-6);
    assert_eq!(at_50["double_click"].as_bool(), Some(false));

    let at_105 = &rows[105]["pointer"];
    assert!((at_105["x"].as_f64().unwrap() - 0.3).abs() < 1e-9);
    assert!((at_105["y"].as_f64().unwrap() - 0.8).abs() < 1e-9);
    assert_eq!(at_105["double_click"].as_bool(), Some(true));

    let at_120 = &rows[120]["pointer"];
    let prog = at_120["click_progress"].as_f64().unwrap();
    assert!(
        prog > 0.2 && prog < 0.6,
        "unexpected ripple progress {prog}"
    );
    assert_eq!(at_120["double_click"].as_bool(), Some(true));

    let at_150 = &rows[150]["pointer"];
    assert!((at_150["x"].as_f64().unwrap() - 0.6).abs() < 1e-9);
    assert!((at_150["y"].as_f64().unwrap() - 0.4).abs() < 1e-9);
    assert_eq!(at_150["double_click"].as_bool(), Some(false));

    let at_end = &rows[200]["pointer"];
    assert!(at_end["click_progress"].is_null());

    let no_ripple_out = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "2.0",
            "--fps",
            "100",
            "--no-auto-zoom",
            "--no-ripple",
        ],
        None,
    );
    for row in parse_jsonl(&no_ripple_out) {
        assert!(row["pointer"]["click_progress"].is_null());
    }
}

#[test]
fn trace_zero_phase_vs_causal_mode() {
    let dir = TestDir::new("trace_phase");
    let events = concat!(
        "{\"t\":0.0,\"x\":0.1,\"y\":0.5,\"kind\":\"move\"}\n",
        "{\"t\":0.5,\"x\":0.9,\"y\":0.5,\"kind\":\"move\"}\n",
        "{\"t\":1.0,\"x\":0.9,\"y\":0.5,\"kind\":\"move\"}\n"
    );
    let p = dir.write_file("step.jsonl", events);
    let p_str = p.to_str().unwrap();

    let zp_out = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "1.0",
            "--fps",
            "100",
            "--no-auto-zoom",
            "--no-synthesize",
        ],
        None,
    );
    let causal_out = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "1.0",
            "--fps",
            "100",
            "--no-auto-zoom",
            "--no-synthesize",
            "--no-zero-phase",
        ],
        None,
    );

    let zp_rows = parse_jsonl(&zp_out);
    let causal_rows = parse_jsonl(&causal_out);

    let zp_before = zp_rows[45]["pointer"]["x"].as_f64().unwrap();
    let causal_before = causal_rows[45]["pointer"]["x"].as_f64().unwrap();
    assert!(
        (causal_before - 0.1).abs() < 1e-9,
        "causal mode must not anticipate before t=0.5, got {causal_before}"
    );
    assert!(
        zp_before > 0.12,
        "zero-phase mode should anticipate step before t=0.5, got {zp_before}"
    );

    let zp_at_step = zp_rows[50]["pointer"]["x"].as_f64().unwrap();
    let causal_at_step = causal_rows[50]["pointer"]["x"].as_f64().unwrap();
    assert!(
        zp_at_step > causal_at_step + 0.2,
        "zero-phase at t=0.5 ({zp_at_step}) should lead causal ({causal_at_step})"
    );
}

#[test]
fn trace_auto_zoom_clustering_and_viewport_clamping() {
    let dir = TestDir::new("trace_zoom");
    let events = concat!(
        "{\"t\":0.5,\"x\":0.02,\"y\":0.03,\"kind\":\"click\"}\n",
        "{\"t\":1.0,\"x\":0.04,\"y\":0.05,\"kind\":\"click\"}\n",
        "{\"t\":2.0,\"x\":0.98,\"y\":0.97,\"kind\":\"click\"}\n",
        "{\"t\":6.0,\"x\":0.50,\"y\":0.50,\"kind\":\"click\"}\n"
    );
    let p = dir.write_file("zoom.jsonl", events);
    let p_str = p.to_str().unwrap();

    let zoomed_out = run_stylus_ok(&["trace", p_str, "--duration", "8.0", "--fps", "20"], None);
    let rows = parse_jsonl(&zoomed_out);
    assert_eq!(rows.len(), 161);

    for row in &rows {
        let cam = &row["camera"];
        let zoom = cam["zoom"].as_f64().unwrap();
        let fx = cam["focus_x"].as_f64().unwrap();
        let fy = cam["focus_y"].as_f64().unwrap();
        let cx = cam["crop_x"].as_f64().unwrap();
        let cy = cam["crop_y"].as_f64().unwrap();
        let cw = cam["crop_w"].as_f64().unwrap();
        let ch = cam["crop_h"].as_f64().unwrap();

        assert!(zoom >= 1.0);
        assert!((0.0..=1.0).contains(&fx));
        assert!((0.0..=1.0).contains(&fy));
        assert!(cx >= 0.0 && cy >= 0.0);
        assert!(cw > 0.0 && ch > 0.0);
        assert!(cx + cw <= 1.0 + 1e-9);
        assert!(cy + ch <= 1.0 + 1e-9);
    }

    let c1 = &rows[20]["camera"];
    assert!(c1["zoom"].as_f64().unwrap() > 1.5);
    assert!(c1["crop_x"].as_f64().unwrap() < 1e-6);
    assert!(c1["crop_y"].as_f64().unwrap() < 1e-6);

    let c2 = &rows[48]["camera"];
    assert!(c2["zoom"].as_f64().unwrap() > 1.5);
    assert!(c2["focus_x"].as_f64().unwrap() > 0.7);
    assert!(c2["crop_x"].as_f64().unwrap() + c2["crop_w"].as_f64().unwrap() >= 1.0 - 1e-6);
    assert!(c2["crop_y"].as_f64().unwrap() + c2["crop_h"].as_f64().unwrap() >= 1.0 - 1e-6);

    let between = &rows[90]["camera"];
    assert!(between["zoom"].as_f64().unwrap() < 1.15);

    let c3 = &rows[126]["camera"];
    assert!(c3["zoom"].as_f64().unwrap() > 1.5);
    assert!((c3["focus_x"].as_f64().unwrap() - 0.5).abs() < 0.08);
    assert!((c3["focus_y"].as_f64().unwrap() - 0.5).abs() < 0.08);

    let no_zoom_out = run_stylus_ok(
        &[
            "trace",
            p_str,
            "--duration",
            "8.0",
            "--fps",
            "20",
            "--no-auto-zoom",
        ],
        None,
    );
    for row in parse_jsonl(&no_zoom_out) {
        let cam = &row["camera"];
        assert!((cam["zoom"].as_f64().unwrap() - 1.0).abs() < 1e-12);
        assert!((cam["crop_x"].as_f64().unwrap()).abs() < 1e-12);
        assert!((cam["crop_y"].as_f64().unwrap()).abs() < 1e-12);
        assert!((cam["crop_w"].as_f64().unwrap() - 1.0).abs() < 1e-12);
        assert!((cam["crop_h"].as_f64().unwrap() - 1.0).abs() < 1e-12);
    }
}

#[test]
fn trace_idle_hide_and_loop_return() {
    let dir = TestDir::new("trace_idle_loop");

    let idle_events = concat!(
        "{\"t\":0.0,\"x\":0.2,\"y\":0.2,\"kind\":\"move\"}\n",
        "{\"t\":3.0,\"x\":0.8,\"y\":0.8,\"kind\":\"click\"}\n"
    );
    let idle_p = dir.write_file("idle.jsonl", idle_events);
    let idle_out = run_stylus_ok(
        &[
            "trace",
            idle_p.to_str().unwrap(),
            "--duration",
            "3.5",
            "--fps",
            "20",
            "--idle-hide",
            "0.5",
            "--no-auto-zoom",
        ],
        None,
    );
    let idle_rows = parse_jsonl(&idle_out);
    assert!((idle_rows[4]["pointer"]["alpha"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    let fade_out_alpha = idle_rows[11]["pointer"]["alpha"].as_f64().unwrap();
    assert!(
        fade_out_alpha > 0.0 && fade_out_alpha < 1.0,
        "expected partial fade-out alpha at t=0.55, got {fade_out_alpha}"
    );
    assert!((idle_rows[24]["pointer"]["alpha"].as_f64().unwrap()).abs() < 1e-9);
    let reveal_alpha = idle_rows[43]["pointer"]["alpha"].as_f64().unwrap();
    assert!(
        reveal_alpha > 0.0 && reveal_alpha < 1.0,
        "expected partial reveal alpha before synthesized move, got {reveal_alpha}"
    );
    assert!((idle_rows[60]["pointer"]["alpha"].as_f64().unwrap() - 1.0).abs() < 1e-9);

    let loop_events = concat!(
        "{\"t\":0.0,\"x\":0.15,\"y\":0.25,\"kind\":\"move\"}\n",
        "{\"t\":0.8,\"x\":0.85,\"y\":0.75,\"kind\":\"click\"}\n"
    );
    let loop_p = dir.write_file("loop.jsonl", loop_events);
    let loop_out = run_stylus_ok(
        &[
            "trace",
            loop_p.to_str().unwrap(),
            "--duration",
            "2.0",
            "--fps",
            "20",
            "--loop-return",
            "0.5",
            "--no-auto-zoom",
        ],
        None,
    );
    let loop_rows = parse_jsonl(&loop_out);
    let mid = &loop_rows[22]["pointer"];
    assert!((mid["x"].as_f64().unwrap() - 0.85).abs() < 0.05);
    assert!((mid["y"].as_f64().unwrap() - 0.75).abs() < 0.05);

    let end = &loop_rows[40]["pointer"];
    assert!((end["x"].as_f64().unwrap() - 0.15).abs() < 0.05);
    assert!((end["y"].as_f64().unwrap() - 0.25).abs() < 0.05);

    let no_loop_out = run_stylus_ok(
        &[
            "trace",
            loop_p.to_str().unwrap(),
            "--duration",
            "2.0",
            "--fps",
            "20",
            "--no-auto-zoom",
        ],
        None,
    );
    let no_loop_end = &parse_jsonl(&no_loop_out)[40]["pointer"];
    assert!((no_loop_end["x"].as_f64().unwrap() - 0.85).abs() < 0.05);
    assert!((no_loop_end["y"].as_f64().unwrap() - 0.75).abs() < 0.05);
}

#[test]
fn trace_config_file_and_cli_overrides() {
    let dir = TestDir::new("trace_config");
    let events = concat!(
        "{\"t\":0.0,\"x\":0.1,\"y\":0.2,\"kind\":\"move\"}\n",
        "{\"t\":1.0,\"x\":0.8,\"y\":0.7,\"kind\":\"click\"}\n"
    );
    let ev_p = dir.write_file("events.jsonl", events);
    let cfg_json = r#"{
        "motion": {
            "ripple_enabled": false,
            "idle_hide_after": 0.4,
            "cursor_scale": 1.75
        },
        "camera": {
            "auto_zoom": true,
            "zoom_scale": 2.5
        }
    }"#;
    let cfg_p = dir.write_file("cfg.json", cfg_json);

    let out_cfg = run_stylus_ok(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "2.0",
            "--fps",
            "20",
            "--config",
            cfg_p.to_str().unwrap(),
        ],
        None,
    );
    let rows_cfg = parse_jsonl(&out_cfg);
    let max_zoom = rows_cfg
        .iter()
        .map(|r| r["camera"]["zoom"].as_f64().unwrap())
        .fold(0.0_f64, f64::max);
    assert!(
        max_zoom > 2.2,
        "expected config zoom_scale 2.5, got max {max_zoom}"
    );
    for row in &rows_cfg {
        assert!(row["pointer"]["click_progress"].is_null());
    }
    assert!(rows_cfg[38]["pointer"]["alpha"].as_f64().unwrap() < 0.05);

    let out_override = run_stylus_ok(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "2.0",
            "--fps",
            "20",
            "--config",
            cfg_p.to_str().unwrap(),
            "--zoom-scale",
            "1.4",
            "--no-synthesize",
            "--no-zero-phase",
        ],
        None,
    );
    let rows_override = parse_jsonl(&out_override);
    let max_zoom_override = rows_override
        .iter()
        .map(|r| r["camera"]["zoom"].as_f64().unwrap())
        .fold(0.0_f64, f64::max);
    assert!(
        max_zoom_override > 1.25 && max_zoom_override < 1.55,
        "expected CLI --zoom-scale 1.4 override, got max {max_zoom_override}"
    );
    let pre_anchor = rows_override[12]["pointer"]["x"].as_f64().unwrap();
    assert!((pre_anchor - 0.1).abs() < 1e-6);

    let out_no_zoom = run_stylus_ok(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "2.0",
            "--fps",
            "20",
            "--config",
            cfg_p.to_str().unwrap(),
            "--no-auto-zoom",
        ],
        None,
    );
    for row in parse_jsonl(&out_no_zoom) {
        assert!((row["camera"]["zoom"].as_f64().unwrap() - 1.0).abs() < 1e-12);
    }

    let bad_cfg_unknown = dir.write_file("bad_unknown.json", r#"{"motion":{"unknown":1}}"#);
    let r_unk = run_stylus(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "1.0",
            "--config",
            bad_cfg_unknown.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(r_unk.status.code(), Some(2));

    let bad_cfg_val = dir.write_file("bad_val.json", r#"{"camera":{"zoom_scale":0.5}}"#);
    let r_val = run_stylus(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "1.0",
            "--config",
            bad_cfg_val.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(r_val.status.code(), Some(2));

    let bad_cam_unk = dir.write_file("bad_cam_unk.json", r#"{"camera":{"bogus":1}}"#);
    let r_cam = run_stylus(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "1.0",
            "--config",
            bad_cam_unk.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(r_cam.status.code(), Some(2));

    let bad_dyn_unk = dir.write_file(
        "bad_dyn_unk.json",
        r#"{"motion":{"move_dynamics":{"frequency":4.0,"damping":1.0,"response":1.0,"extra":1}}}"#,
    );
    let r_dyn = run_stylus(
        &[
            "trace",
            ev_p.to_str().unwrap(),
            "--duration",
            "1.0",
            "--config",
            bad_dyn_unk.to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(r_dyn.status.code(), Some(2));
}

#[test]
fn frame_blank_renders_png_cursor_and_ripple_pixels() {
    let dir = TestDir::new("frame_blank");
    let ev_p = dir.write_file(
        "click.jsonl",
        "{\"t\":0.5,\"x\":288.0,\"y\":216.0,\"kind\":\"click\"}\n",
    );
    let out_ripple = dir.file("nested/with_ripple.png");
    let out_no_ripple = dir.file("nested/no_ripple.png");

    let summary_raw = run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--blank",
            "640x480",
            "--coords",
            "pixels",
            "--at",
            "0.6",
            "--no-auto-zoom",
            "--out",
            out_ripple.to_str().unwrap(),
        ],
        None,
    );
    let summary: Value = serde_json::from_str(&summary_raw).unwrap();
    assert_eq!(summary["width"], 640);
    assert_eq!(summary["height"], 480);
    assert!((summary["t"].as_f64().unwrap() - 0.6).abs() < 1e-9);
    assert!(summary["pointer"]["click_progress"].as_f64().is_some());

    run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--blank",
            "640x480",
            "--coords",
            "pixels",
            "--at",
            "0.6",
            "--no-auto-zoom",
            "--no-ripple",
            "--out",
            out_no_ripple.to_str().unwrap(),
        ],
        None,
    );

    let pm_ripple = Pixmap::decode_png(&fs::read(&out_ripple).unwrap()).unwrap();
    let pm_no_ripple = Pixmap::decode_png(&fs::read(&out_no_ripple).unwrap()).unwrap();
    assert_eq!(pm_ripple.width(), 640);
    assert_eq!(pm_ripple.height(), 480);
    assert_eq!(pm_no_ripple.width(), 640);
    assert_eq!(pm_no_ripple.height(), 480);

    for y in 10..40 {
        for x in 10..40 {
            assert_eq!(pixel_rgba(&pm_ripple, x, y), [20, 24, 33, 255]);
            assert_eq!(pixel_rgba(&pm_no_ripple, x, y), [20, 24, 33, 255]);
        }
    }

    let mut cursor_changed_count = 0usize;
    let mut cursor_peak_white = 0u8;
    for y in 214..238 {
        for x in 286..304 {
            let px = pixel_rgba(&pm_no_ripple, x, y);
            assert_eq!(px[3], 255);
            if px != [20, 24, 33, 255] {
                cursor_changed_count += 1;
            }
            let min_rgb = px[0].min(px[1]).min(px[2]);
            cursor_peak_white = cursor_peak_white.max(min_rgb);
        }
    }
    assert!(
        cursor_changed_count > 30 && cursor_peak_white > 200,
        "expected visible cursor around hotspot, changed={cursor_changed_count}, peak={cursor_peak_white}"
    );

    let out_big_cursor = dir.file("nested/big_cursor.png");
    run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--blank",
            "640x480",
            "--coords",
            "pixels",
            "--at",
            "0.6",
            "--no-auto-zoom",
            "--no-ripple",
            "--cursor-scale",
            "2.0",
            "--out",
            out_big_cursor.to_str().unwrap(),
        ],
        None,
    );
    let pm_big = Pixmap::decode_png(&fs::read(&out_big_cursor).unwrap()).unwrap();
    let mut big_changed_count = 0usize;
    for y in 210..260 {
        for x in 284..320 {
            if pixel_rgba(&pm_big, x, y) != [20, 24, 33, 255] {
                big_changed_count += 1;
            }
        }
    }
    assert!(
        big_changed_count > cursor_changed_count * 2,
        "expected scaled cursor to cover more pixels: big={big_changed_count}, normal={cursor_changed_count}"
    );

    let mut ripple_blue_diff_count = 0usize;
    for y in 213..220 {
        for x in 271..281 {
            let p_rip = pixel_rgba(&pm_ripple, x, y);
            let p_norip = pixel_rgba(&pm_no_ripple, x, y);
            assert_eq!(p_norip, [20, 24, 33, 255]);
            if p_rip != p_norip && p_rip[2] > p_rip[0].saturating_add(20) {
                ripple_blue_diff_count += 1;
            }
        }
    }
    assert!(
        ripple_blue_diff_count > 4,
        "expected blue ripple ring pixels around hotspot, got {ripple_blue_diff_count}"
    );
}

#[test]
fn frame_in_video_extracts_and_composites() {
    let dir = TestDir::new("frame_video");
    let src_mp4 = dir.file("input.mp4");
    create_solid_mp4(&src_mp4, 320, 240, 24, 1.0, "#108040");

    let ev_p = dir.write_file(
        "click.jsonl",
        "{\"t\":0.4,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
    );
    let out_png = dir.file("extracted.png");

    let summary_raw = run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--in",
            src_mp4.to_str().unwrap(),
            "--at",
            "0.5",
            "--no-auto-zoom",
            "--out",
            out_png.to_str().unwrap(),
        ],
        None,
    );
    let summary: Value = serde_json::from_str(&summary_raw).unwrap();
    assert_eq!(summary["width"], 320);
    assert_eq!(summary["height"], 240);

    let pm = Pixmap::decode_png(&fs::read(&out_png).unwrap()).unwrap();
    assert_eq!(pm.width(), 320);
    assert_eq!(pm.height(), 240);

    let [bg_r, bg_g, bg_b, bg_a] = pixel_rgba(&pm, 12, 12);
    assert_eq!(bg_a, 255);
    assert!(
        bg_g > bg_r.saturating_add(40) && bg_g > bg_b.saturating_add(20),
        "expected green background in untouched region, got [{bg_r}, {bg_g}, {bg_b}]"
    );

    let mut cursor_altered_px = 0usize;
    let mut peak_white = 0u8;
    for y in 118..142 {
        for x in 158..176 {
            let [r, g, b, _] = pixel_rgba(&pm, x, y);
            if (r > 90 && b > 100) || g < 60 {
                cursor_altered_px += 1;
            }
            peak_white = peak_white.max(r.min(g).min(b));
        }
    }
    assert!(
        cursor_altered_px > 20 && peak_white > 190,
        "expected composited cursor pixels on extracted video frame, altered={cursor_altered_px}, peak={peak_white}"
    );
}

#[test]
fn render_blank_mp4_verified_with_ffprobe() {
    let dir = TestDir::new("render_blank");
    let ev_p = dir.write_file(
        "events.jsonl",
        concat!(
            "{\"t\":0.0,\"x\":0.2,\"y\":0.2,\"kind\":\"move\"}\n",
            "{\"t\":0.5,\"x\":0.7,\"y\":0.6,\"kind\":\"click\"}\n"
        ),
    );
    let out_mp4 = dir.file("out/blank.mp4");

    let summary_raw = run_stylus_ok(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--blank",
            "320x240",
            "--duration",
            "1.0",
            "--fps",
            "20",
            "--out",
            out_mp4.to_str().unwrap(),
        ],
        None,
    );
    let summary: Value = serde_json::from_str(&summary_raw).unwrap();
    assert_eq!(summary["width"], 320);
    assert_eq!(summary["height"], 240);
    assert_eq!(summary["frames"], 20);
    assert!((summary["fps"].as_f64().unwrap() - 20.0).abs() < 1e-6);
    assert!((summary["duration"].as_f64().unwrap() - 1.0).abs() < 1e-6);

    let probe = ffprobe_json(&out_mp4);
    let stream = &probe["streams"][0];
    assert_eq!(stream["codec_name"], "h264");
    assert_eq!(stream["width"], 320);
    assert_eq!(stream["height"], 240);
    assert_eq!(stream["nb_read_frames"].as_str(), Some("20"));
    assert_eq!(stream["nb_frames"].as_str(), Some("20"));
    let dur = parse_duration_field(&probe["format"]["duration"]);
    assert!((dur - 1.0).abs() < 0.1, "unexpected probed duration {dur}");
}

#[test]
fn render_in_mp4_roundtrip_and_webm_output() {
    let dir = TestDir::new("render_roundtrip");
    let src_mp4 = dir.file("src.mp4");
    create_solid_mp4(&src_mp4, 320, 240, 24, 0.5, "#108040");

    let ev_p = dir.write_file(
        "events.jsonl",
        "{\"t\":0.2,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
    );
    let out_mp4 = dir.file("composited.mp4");

    let mp4_raw = run_stylus_ok(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--in",
            src_mp4.to_str().unwrap(),
            "--no-auto-zoom",
            "--out",
            out_mp4.to_str().unwrap(),
        ],
        None,
    );
    let mp4_summary: Value = serde_json::from_str(&mp4_raw).unwrap();
    assert_eq!(mp4_summary["width"], 320);
    assert_eq!(mp4_summary["height"], 240);
    assert_eq!(mp4_summary["frames"], 12);

    let mp4_probe = ffprobe_json(&out_mp4);
    let mp4_stream = &mp4_probe["streams"][0];
    assert_eq!(mp4_stream["codec_name"], "h264");
    assert_eq!(mp4_stream["width"], 320);
    assert_eq!(mp4_stream["height"], 240);
    assert_eq!(mp4_stream["nb_read_frames"].as_str(), Some("12"));
    let mp4_dur = parse_duration_field(&mp4_probe["format"]["duration"]);
    assert!(
        (mp4_dur - 0.5).abs() < 0.1,
        "unexpected mp4 duration {mp4_dur}"
    );

    let empty_ev = dir.write_file("empty.jsonl", "");
    let check_png = dir.file("roundtrip_frame.png");
    run_stylus_ok(
        &[
            "frame",
            empty_ev.to_str().unwrap(),
            "--in",
            out_mp4.to_str().unwrap(),
            "--at",
            "0.25",
            "--out",
            check_png.to_str().unwrap(),
        ],
        None,
    );
    let pm = Pixmap::decode_png(&fs::read(&check_png).unwrap()).unwrap();
    let [bg_r, bg_g, bg_b, _] = pixel_rgba(&pm, 12, 12);
    assert!(bg_g > bg_r.saturating_add(40) && bg_g > bg_b.saturating_add(20));
    let mut cursor_altered_px = 0usize;
    let mut peak_white = 0u8;
    for y in 118..142 {
        for x in 158..176 {
            let [r, g, b, _] = pixel_rgba(&pm, x, y);
            if (r > 90 && b > 100) || g < 60 {
                cursor_altered_px += 1;
            }
            peak_white = peak_white.max(r.min(g).min(b));
        }
    }
    assert!(
        cursor_altered_px > 20 && peak_white > 180,
        "expected rendered cursor inside composited mp4 frame, altered={cursor_altered_px}, peak={peak_white}"
    );

    let out_webm = dir.file("composited.webm");
    let webm_raw = run_stylus_ok(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--blank",
            "320x240",
            "--duration",
            "0.5",
            "--fps",
            "20",
            "--out",
            out_webm.to_str().unwrap(),
        ],
        None,
    );
    let webm_summary: Value = serde_json::from_str(&webm_raw).unwrap();
    assert_eq!(webm_summary["width"], 320);
    assert_eq!(webm_summary["height"], 240);
    assert_eq!(webm_summary["frames"], 10);

    let webm_probe = ffprobe_json(&out_webm);
    let webm_stream = &webm_probe["streams"][0];
    assert_eq!(webm_stream["codec_name"], "vp9");
    assert_eq!(webm_stream["width"], 320);
    assert_eq!(webm_stream["height"], 240);
    assert_eq!(webm_stream["nb_read_frames"].as_str(), Some("10"));
    let webm_dur = parse_duration_field(&webm_probe["format"]["duration"]);
    assert!(
        (webm_dur - 0.5).abs() < 0.1,
        "unexpected webm duration {webm_dur}"
    );

    let out_in_webm = dir.file("in_roundtrip.webm");
    let in_webm_raw = run_stylus_ok(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--in",
            src_mp4.to_str().unwrap(),
            "--fps",
            "16",
            "--out",
            out_in_webm.to_str().unwrap(),
        ],
        None,
    );
    let in_webm_summary: Value = serde_json::from_str(&in_webm_raw).unwrap();
    assert_eq!(in_webm_summary["width"], 320);
    assert_eq!(in_webm_summary["height"], 240);
    assert_eq!(in_webm_summary["frames"], 8);

    let in_webm_probe = ffprobe_json(&out_in_webm);
    let in_webm_stream = &in_webm_probe["streams"][0];
    assert_eq!(in_webm_stream["codec_name"], "vp9");
    assert_eq!(in_webm_stream["width"], 320);
    assert_eq!(in_webm_stream["height"], 240);
    assert_eq!(in_webm_stream["nb_read_frames"].as_str(), Some("8"));

    let missing_dur = run_stylus(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--blank",
            "320x240",
            "--out",
            dir.file("fail.mp4").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(missing_dur.status.code(), Some(2));

    let missing_src = run_stylus(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--out",
            dir.file("fail2.mp4").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(missing_src.status.code(), Some(2));

    let conflict_src = run_stylus(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--in",
            src_mp4.to_str().unwrap(),
            "--blank",
            "320x240",
            "--duration",
            "0.5",
            "--out",
            dir.file("fail3.mp4").to_str().unwrap(),
        ],
        None,
    );
    assert_eq!(conflict_src.status.code(), Some(2));
}

#[test]
fn trace_and_frame_cursor_shapes_blur_and_zero_duration() {
    let dir = TestDir::new("cursor_shapes");

    let empty_p = dir.write_file("empty.jsonl", "");
    let empty_trace = run_stylus_ok(
        &["trace", empty_p.to_str().unwrap(), "--duration", "0.0"],
        None,
    );
    let empty_rows = parse_jsonl(&empty_trace);
    assert_eq!(empty_rows.len(), 1);
    assert!((empty_rows[0]["t"].as_f64().unwrap()).abs() < 1e-12);
    assert!(empty_rows[0]["pointer"].is_null());
    assert!((empty_rows[0]["camera"]["zoom"].as_f64().unwrap() - 1.0).abs() < 1e-12);

    let hidden_ev = dir.write_file(
        "hidden.jsonl",
        "{\"t\":0.0,\"x\":288.0,\"y\":216.0,\"kind\":\"move\",\"cursor\":\"hidden\"}\n",
    );
    let hidden_trace = run_stylus_ok(
        &[
            "trace",
            hidden_ev.to_str().unwrap(),
            "--duration",
            "0.5",
            "--fps",
            "10",
            "--coords",
            "pixels",
            "--width",
            "640",
            "--height",
            "480",
        ],
        None,
    );
    for row in parse_jsonl(&hidden_trace) {
        assert_eq!(row["pointer"]["cursor"], "hidden");
        assert!((row["pointer"]["alpha"].as_f64().unwrap()).abs() < 1e-12);
    }

    let hidden_png = dir.file("hidden.png");
    run_stylus_ok(
        &[
            "frame",
            hidden_ev.to_str().unwrap(),
            "--blank",
            "640x480",
            "--coords",
            "pixels",
            "--at",
            "0.2",
            "--out",
            hidden_png.to_str().unwrap(),
        ],
        None,
    );
    let pm_hidden = Pixmap::decode_png(&fs::read(&hidden_png).unwrap()).unwrap();
    for y in 210..240 {
        for x in 280..310 {
            assert_eq!(pixel_rgba(&pm_hidden, x, y), [20, 24, 33, 255]);
        }
    }

    for shape in ["hand", "text", "crosshair"] {
        let shape_ev = dir.write_file(
            &format!("{shape}.jsonl"),
            &format!(
                "{{\"t\":0.0,\"x\":288.0,\"y\":216.0,\"kind\":\"move\",\"cursor\":\"{shape}\"}}\n"
            ),
        );
        let shape_png = dir.file(&format!("{shape}.png"));
        run_stylus_ok(
            &[
                "frame",
                shape_ev.to_str().unwrap(),
                "--blank",
                "640x480",
                "--coords",
                "pixels",
                "--at",
                "0.1",
                "--no-auto-zoom",
                "--out",
                shape_png.to_str().unwrap(),
            ],
            None,
        );
        let pm = Pixmap::decode_png(&fs::read(&shape_png).unwrap()).unwrap();
        let mut changed = 0usize;
        for y in 204..236 {
            for x in 276..304 {
                if pixel_rgba(&pm, x, y) != [20, 24, 33, 255] {
                    changed += 1;
                }
            }
        }
        assert!(
            changed > 15,
            "expected drawn pixels for cursor shape {shape}, got {changed}"
        );
    }

    let fast_ev = dir.write_file(
        "fast.jsonl",
        concat!(
            "{\"t\":0.0,\"x\":0.1,\"y\":0.5,\"kind\":\"move\"}\n",
            "{\"t\":0.5,\"x\":0.9,\"y\":0.5,\"kind\":\"click\"}\n"
        ),
    );
    let blur_png = dir.file("blur.png");
    let blur_summary_raw = run_stylus_ok(
        &[
            "frame",
            fast_ev.to_str().unwrap(),
            "--blank",
            "640x480",
            "--at",
            "0.25",
            "--fps",
            "30",
            "--blur-samples",
            "8",
            "--no-auto-zoom",
            "--out",
            blur_png.to_str().unwrap(),
        ],
        None,
    );
    let blur_summary: Value = serde_json::from_str(&blur_summary_raw).unwrap();
    assert_eq!(blur_summary["width"], 640);
    let pm_blur = Pixmap::decode_png(&fs::read(&blur_png).unwrap()).unwrap();
    assert_eq!(pm_blur.width(), 640);
    assert_eq!(pm_blur.height(), 480);

    let noblur_png = dir.file("noblur.png");
    run_stylus_ok(
        &[
            "frame",
            fast_ev.to_str().unwrap(),
            "--blank",
            "640x480",
            "--at",
            "0.25",
            "--fps",
            "30",
            "--blur-samples",
            "1",
            "--no-auto-zoom",
            "--out",
            noblur_png.to_str().unwrap(),
        ],
        None,
    );
    let pm_noblur = Pixmap::decode_png(&fs::read(&noblur_png).unwrap()).unwrap();
    assert_ne!(pm_blur.data(), pm_noblur.data());

    let bad_dur = run_stylus(
        &["trace", empty_p.to_str().unwrap(), "--duration", "-0.5"],
        None,
    );
    assert_eq!(bad_dur.status.code(), Some(2));
    let bad_fps = run_stylus(
        &[
            "trace",
            empty_p.to_str().unwrap(),
            "--duration",
            "1.0",
            "--fps",
            "0",
        ],
        None,
    );
    assert_eq!(bad_fps.status.code(), Some(2));
}

#[test]
fn frame_multi_at_blank_grid_renders_and_verifies_layout_and_pixels() {
    let dir = TestDir::new("frame_multi_blank");
    let ev_p = dir.write_file(
        "events.jsonl",
        concat!(
            "{\"t\":0.0,\"x\":0.2,\"y\":0.3,\"kind\":\"move\"}\n",
            "{\"t\":0.5,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
            "{\"t\":1.1,\"x\":0.8,\"y\":0.7,\"kind\":\"click\"}\n"
        ),
    );
    let out_png = dir.file("grid_blank.png");

    let summary_raw = run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--blank",
            "640x480",
            "--at",
            "0.0,0.4,0.5,0.62,1.2",
            "--cols",
            "3",
            "--tile-width",
            "160",
            "--no-auto-zoom",
            "--out",
            out_png.to_str().unwrap(),
        ],
        None,
    );
    let summary: Value = serde_json::from_str(&summary_raw).unwrap();
    let expected_cols = 3u32;
    let expected_rows = 2u32;
    let expected_tw = 160u32;
    let expected_th = 120u32;
    let expected_w = expected_cols * expected_tw + (expected_cols + 1) * 4;
    let expected_h = expected_rows * expected_th + (expected_rows + 1) * 4;

    assert_eq!(summary["cols"], expected_cols);
    assert_eq!(summary["rows"], expected_rows);
    assert_eq!(summary["tile_width"], expected_tw);
    assert_eq!(summary["tile_height"], expected_th);
    assert_eq!(summary["width"], expected_w);
    assert_eq!(summary["height"], expected_h);
    assert_eq!(summary["out"].as_str(), out_png.to_str());

    let frames = summary["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 5);
    let expected_ts = [0.0, 0.4, 0.5, 0.62, 1.2];
    for (i, &et) in expected_ts.iter().enumerate() {
        assert_eq!(frames[i]["index"], i);
        assert!((frames[i]["t"].as_f64().unwrap() - et).abs() < 1e-9);
        assert!(frames[i]["pointer"].is_object());
        assert!(frames[i]["camera"].is_object());
    }
    assert!(frames[3]["pointer"]["click_progress"].as_f64().is_some());

    let pm = Pixmap::decode_png(&fs::read(&out_png).unwrap()).unwrap();
    assert_eq!(pm.width(), expected_w);
    assert_eq!(pm.height(), expected_h);

    assert_eq!(pixel_rgba(&pm, 0, 0), [15, 19, 26, 255]);
    assert_eq!(pixel_rgba(&pm, 3, 3), [70, 82, 104, 255]);
    assert_eq!(pixel_rgba(&pm, 4 + expected_tw, 3), [70, 82, 104, 255]);

    let empty_tile_ox = 4 + 2 * (expected_tw + 4);
    let empty_tile_oy = 4 + (expected_th + 4);
    assert_eq!(
        pixel_rgba(&pm, empty_tile_ox + 10, empty_tile_oy + 10),
        [15, 19, 26, 255]
    );

    let tile3_ox = 4;
    let tile3_oy = 4 + (expected_th + 4);
    let mut non_bg_pixels = 0usize;
    let mut peak_white = 0u8;
    for ty in 0..expected_th {
        for tx in 0..expected_tw {
            let px = pixel_rgba(&pm, tile3_ox + tx, tile3_oy + ty);
            if px != [20, 24, 33, 255] && px != [34, 41, 54, 255] {
                non_bg_pixels += 1;
            }
            peak_white = peak_white.max(px[0].min(px[1]).min(px[2]));
        }
    }
    assert!(
        non_bg_pixels > 25 && peak_white > 160,
        "expected rendered cursor/ripple pixels in tile 3, non_bg={non_bg_pixels}, peak_white={peak_white}"
    );
}

#[test]
fn frame_multi_at_in_video_and_cols_clamping() {
    let dir = TestDir::new("frame_multi_video");
    let src_mp4 = dir.file("src.mp4");
    create_solid_mp4(&src_mp4, 320, 240, 24, 1.0, "#108040");

    let ev_p = dir.write_file(
        "clicks.jsonl",
        concat!(
            "{\"t\":0.1,\"x\":0.25,\"y\":0.25,\"kind\":\"move\"}\n",
            "{\"t\":0.5,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n"
        ),
    );
    let out_png = dir.file("video_grid.png");

    let summary_raw = run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--in",
            src_mp4.to_str().unwrap(),
            "--at",
            "0.2,0.55",
            "--tile-width",
            "160",
            "--no-auto-zoom",
            "--out",
            out_png.to_str().unwrap(),
        ],
        None,
    );
    let summary: Value = serde_json::from_str(&summary_raw).unwrap();
    assert_eq!(summary["cols"], 2);
    assert_eq!(summary["rows"], 1);
    assert_eq!(summary["tile_width"], 160);
    assert_eq!(summary["tile_height"], 120);
    assert_eq!(summary["width"], 2 * 160 + 3 * 4);
    assert_eq!(summary["height"], 120 + 2 * 4);

    let frames = summary["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["index"], 0);
    assert!((frames[0]["t"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    assert_eq!(frames[1]["index"], 1);
    assert!((frames[1]["t"].as_f64().unwrap() - 0.55).abs() < 1e-9);

    let pm = Pixmap::decode_png(&fs::read(&out_png).unwrap()).unwrap();
    assert_eq!(pm.width(), 332);
    assert_eq!(pm.height(), 128);

    assert_eq!(pixel_rgba(&pm, 0, 0), [15, 19, 26, 255]);
    assert_eq!(pixel_rgba(&pm, 3, 3), [70, 82, 104, 255]);

    let [bg_r, bg_g, bg_b, bg_a] = pixel_rgba(&pm, 4 + 8, 4 + 8);
    assert_eq!(bg_a, 255);
    assert!(
        bg_g > bg_r.saturating_add(40) && bg_g > bg_b.saturating_add(20),
        "expected green video background in tile 0 corner, got [{bg_r}, {bg_g}, {bg_b}]"
    );

    let tile1_ox = 4 + 160 + 4;
    let tile1_oy = 4;
    let mut cursor_or_ripple_px = 0usize;
    for ty in 40..90 {
        for tx in 60..110 {
            let [r, g, b, _] = pixel_rgba(&pm, tile1_ox + tx, tile1_oy + ty);
            if (r > 80 && b > 90) || g < 60 || b > g.saturating_add(15) {
                cursor_or_ripple_px += 1;
            }
        }
    }
    assert!(
        cursor_or_ripple_px > 10,
        "expected composited cursor/ripple pixels in video grid tile 1, got {cursor_or_ripple_px}"
    );
}

#[test]
fn frame_multi_at_validation_errors_exit_2() {
    let dir = TestDir::new("frame_multi_errors");
    let ev_p = dir.write_file(
        "events.jsonl",
        "{\"t\":0.1,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n",
    );
    let ev_str = ev_p.to_str().unwrap();
    let out_png = dir.file("err.png");
    let out_str = out_png.to_str().unwrap();

    let bad_cols = run_stylus(
        &[
            "frame", ev_str, "--blank", "320x240", "--at", "0.1,0.2", "--cols", "0", "--out",
            out_str,
        ],
        None,
    );
    assert_eq!(bad_cols.status.code(), Some(2));

    let bad_tile_width = run_stylus(
        &[
            "frame",
            ev_str,
            "--blank",
            "320x240",
            "--at",
            "0.1,0.2",
            "--tile-width",
            "8",
            "--out",
            out_str,
        ],
        None,
    );
    assert_eq!(bad_tile_width.status.code(), Some(2));

    let bad_neg_at = run_stylus(
        &[
            "frame", ev_str, "--blank", "320x240", "--at", "0.1,-0.2", "--out", out_str,
        ],
        None,
    );
    assert_eq!(bad_neg_at.status.code(), Some(2));

    let bad_nan_at = run_stylus(
        &[
            "frame", ev_str, "--blank", "320x240", "--at", "0.1,NaN", "--out", out_str,
        ],
        None,
    );
    assert_eq!(bad_nan_at.status.code(), Some(2));

    let bad_inf_at = run_stylus(
        &[
            "frame", ev_str, "--blank", "320x240", "--at", "0.1,inf", "--out", out_str,
        ],
        None,
    );
    assert_eq!(bad_inf_at.status.code(), Some(2));
}

#[test]
fn render_frames_sequence_and_frame_extraction() {
    let dir = TestDir::new("frames_seq");
    let frames_dir = dir.file("frames");
    fs::create_dir_all(&frames_dir).unwrap();

    let make_solid_png = |path: &Path, r: u8, g: u8, b: u8| {
        let mut pm = Pixmap::new(320, 240).unwrap();
        for px in pm.pixels_mut() {
            *px = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, 255).unwrap();
        }
        pm.save_png(path).unwrap();
    };
    make_solid_png(&frames_dir.join("000000.png"), 200, 30, 30);
    make_solid_png(&frames_dir.join("000001.png"), 30, 200, 30);

    let ev_p = dir.write_file(
        "pointer.jsonl",
        concat!(
            "{\"t\":0.0,\"x\":0.2,\"y\":0.2,\"kind\":\"move\"}\n",
            "{\"t\":0.5,\"x\":0.5,\"y\":0.5,\"kind\":\"click\"}\n"
        ),
    );

    let grid_png = dir.file("grid.png");
    let grid_raw = run_stylus_ok(
        &[
            "frame",
            ev_p.to_str().unwrap(),
            "--frames",
            frames_dir.to_str().unwrap(),
            "--step-duration",
            "0.5",
            "--at",
            "0.1,0.6",
            "--tile-width",
            "160",
            "--no-auto-zoom",
            "--out",
            grid_png.to_str().unwrap(),
        ],
        None,
    );
    let grid_summary: Value = serde_json::from_str(&grid_raw).unwrap();
    assert_eq!(grid_summary["frames"].as_array().unwrap().len(), 2);

    let pm_grid = Pixmap::decode_png(&fs::read(&grid_png).unwrap()).unwrap();
    let [r0, g0, b0, _] = pixel_rgba(&pm_grid, 4 + 8, 4 + 8);
    assert!(
        r0 > 150 && g0 < 60 && b0 < 60,
        "expected red tile 0, got [{r0},{g0},{b0}]"
    );
    let [r1, g1, b1, _] = pixel_rgba(&pm_grid, 4 + 160 + 4 + 8, 4 + 8);
    assert!(
        g1 > 150 && r1 < 60 && b1 < 60,
        "expected green tile 1, got [{r1},{g1},{b1}]"
    );

    let out_mp4 = dir.file("walk.mp4");
    let summary_raw = run_stylus_ok(
        &[
            "render",
            ev_p.to_str().unwrap(),
            "--frames",
            frames_dir.to_str().unwrap(),
            "--step-duration",
            "0.5",
            "--fps",
            "20",
            "--no-auto-zoom",
            "--out",
            out_mp4.to_str().unwrap(),
        ],
        None,
    );
    let summary: Value = serde_json::from_str(&summary_raw).unwrap();
    assert_eq!(summary["width"], 320);
    assert_eq!(summary["height"], 240);
    assert_eq!(summary["frames"], 20);
    assert!((summary["duration"].as_f64().unwrap() - 1.0).abs() < 1e-6);

    let probe = ffprobe_json(&out_mp4);
    assert_eq!(probe["streams"][0]["nb_read_frames"].as_str(), Some("20"));
}
