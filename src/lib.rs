pub mod camera;
pub mod check;
pub mod media;
pub mod model;
pub mod pointer;
pub mod render;
pub mod video;

pub use camera::{CameraFrame, CameraTrack, place_viewport};
pub use check::{
    Diagnostic, DiagnosticCode, EventAudit, EventStatus, PreflightReport, PreflightSummary,
    analyze_timeline,
};
pub use media::{
    AudioMode, AudioMuxSpec, AudioStreamInfo, VideoDecoder, VideoMetadata, VerifyReport,
    extract_video_frames_by_indices, paths_refer_to_same_file, plan_audio_mux, probe_video,
    verify_video, write_bytes_atomic,
};
pub use model::{
    CameraKeyframe, CameraParams, CameraSource, CoordSpace, CursorSpec, DEFAULT_COLS,
    DEFAULT_CURSOR_SCALE, DEFAULT_FPS, DEFAULT_FPS_STR, DEFAULT_STEP_DURATION_SEC,
    DEFAULT_TILE_WIDTH, DEFAULT_ZOOM_SCALE, FrameRate, MAX_DIM, MAX_FPS, MAX_FRAMES,
    MIN_TILE_WIDTH, ManifestIssue, ManifestIssueKind, NonNeg, OutputSchedule, PointerEvent,
    PointerKind, PointerParams, PosF64, ResolvedPolicy, StylusError, TargetBox, TimedFrame, Unit,
    UnitPoint, ValidDims, Viewport, Zoom, derive_camera_keyframes, parse_camera_keyframes,
    parse_cursor_registry, parse_frame_manifest, parse_pointer_events, validate_event_cursors,
};
pub use pointer::{ActiveImpact, ImpactVisualKey, PointerFrame, PointerTrack, PointerVisualKey};
pub use render::{
    CursorSprite, CursorSprites, blank_canvas, compose_frame_grid, composite_frame,
    composite_frame_into, crop_and_scale_into, crop_and_scale_rgba, overlay_pointer_into,
    rgba_to_yuv420p_into,
};
pub use video::{
    FrameSink, MemorySink, RenderStats, RenderSummary, VideoSource, collect_frame_sequence,
    collect_timed_frames, load_png_rgba, render_to_sink, render_video_stream, timed_frame_index_at,
};
