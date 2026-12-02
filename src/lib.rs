pub mod camera;
pub use dynamics;
pub mod model;
pub mod render;
pub mod synthesize;
pub mod track;
pub mod video;

pub use camera::{CameraFrame, CameraTrack, place_viewport};
pub use dynamics::{DynamicsDef, DynamicsPrecision, DynamicsState, kick, step, try_stop};
pub use model::{
    CameraConfig, CoordSpace, CursorShape, MotionConfig, PointerEvent, PointerKind, StylusConfig,
    TargetBox, normalize_and_validate_events, parse_events, validate_config,
};
pub use render::{blank_canvas, compose_frame_grid, composite_frame, crop_and_scale_rgba};
pub use synthesize::synthesize_discrete_moves;
pub use track::{PointerFrame, PointerTrack};
pub use video::{
    RenderSummary, VideoInfo, VideoSource, collect_frame_sequence, extract_video_frame,
    load_png_rgba, probe_video, render_video_stream,
};
