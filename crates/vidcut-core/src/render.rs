mod audio;
mod clip;
mod expand;
mod follow;
mod pace;
mod plan;
mod shown;
mod video;
mod video_plan;

pub use audio::{
    AudioPiece, BusMix, Curve, Dip, DipGrid, DuckSource, Ducking, Fade, Heard, Keyed, PanLaw,
    SidechainMix, Strip, StripSend, Submix, bus_order, edges_gain,
};
pub use clip::{
    ClipExport, SpanPiece, TapeEntry, active_span, camera_tape, clip_frame, clip_tape,
    composition_alone, composition_size, compound_tape, crossing_span, flatten_clip,
    flatten_clip_with, generator_tape, graded_frame, lens_source, media_clip_frame, media_frame,
    media_frame_at, node_input, node_output, own_picture, places_sound, sound_alone, span_pieces,
    tape, timeline_tape,
};
pub use expand::NESTED;
pub(crate) use expand::{inside, stretches};
pub use follow::{
    attach_follows, follow_for, resolve_follow, resolve_grade_follows, window_follow_matrix,
};
pub(crate) use pace::shown_between;
pub use pace::{FRAME_SLACK, Pace, grid_slack, per_frame, shown_frame, source_frame};
pub use plan::{
    LaneTrack, RenderPlan, auto_colors, flatten, flatten_lanes, flatten_lanes_in_colors,
    flatten_led, flatten_video, flatten_video_in_colors, output_colors, patch_video,
    tag_text_clip_colors, timeline_colors, video_span,
};
pub use shown::Shown;
pub use video::{
    BLACK, CacheFrames, FileClock, Generated, Image, MatteFile, Move, Moving, Numbered, Over,
    Placed, Ramp, Run, Shape, Shift, ShownTitle, Smooth, VideoPiece, WHOLE, Way, image_of,
    mattes_of, retime_at, retime_of, upscale_of,
};

#[cfg(test)]
mod tests;
