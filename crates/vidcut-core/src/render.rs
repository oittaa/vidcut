mod audio;
mod clip;
pub mod ducking;
mod expand;
mod follow;
mod plan;
mod quiet;
mod share;
mod shown;
mod sounds;
mod video;
mod video_plan;

pub use crate::composition::composition_size;
pub use crate::duck::{Dip, DipGrid};
pub use crate::fades::Curve;
pub use crate::model::upscale_of;
pub use crate::nesting::{NESTED, Run};
pub use crate::pace::{
    FRAME_SLACK, FileClock, Pace, grid_slack, per_frame, retime_at, retime_of, shown_frame,
    source_frame,
};
pub use crate::tape::{SpanPiece, TapeEntry, active_span, crossing_span, span_pieces};
pub(crate) use audio::levelled_tracks;
pub use audio::{
    AudioPiece, BusMix, Ducking, Fade, Heard, Keyed, PanLaw, SoundFile, SoundMix, SoundSource,
    Strip, StripSend, edges_gain, heard_audio, sound_of_clip,
};
pub(crate) use clip::sound_of_media;
pub use clip::{
    ClipExport, camera_tape, clip_frame, clip_tape, composition_alone, flatten_clip,
    flatten_clip_with, generator_tape, graded_frame, lens_source, media_clip_frame, media_frame,
    media_frame_at, node_input, node_output, own_picture, places_sound, sound_alone, tape,
};
pub use follow::{
    attach_follows, follow_for, resolve_follow, resolve_grade_follows, window_follow_matrix,
};
pub(crate) use plan::with_prepared;
pub use plan::{
    LaneTrack, RenderPlan, auto_colors, flatten, flatten_lanes, flatten_lanes_in_colors,
    flatten_led, flatten_video, flatten_video_in_colors, output_colors, patch_video,
    tag_text_clip_colors, timeline_colors, video_span,
};
pub use quiet::quiet_parts;
pub use share::{picture_share, shown_metas};
pub use shown::Shown;
pub use sounds::{FileSound, MixParts};
pub use video::{
    BLACK, CacheFrames, Generated, Image, MatteFile, Move, Moving, Numbered, Over, Placed, Ramp,
    Shape, Shift, ShownTitle, Smooth, VideoPiece, WHOLE, Way, image_of, mattes_of,
};

#[cfg(test)]
mod tests;
