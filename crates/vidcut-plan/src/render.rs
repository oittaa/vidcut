mod audio;
mod clip;
mod clock;
pub mod ducking;
mod expand;
mod follow;
mod near;
mod plan;
mod quiet;
mod share;
mod shown;
mod sounds;
pub mod spec;
mod stretch;
mod video;
mod video_plan;

pub use audio::{
    AudioPiece, BusMix, Ducking, Fade, Heard, Keyed, PanLaw, SoundFile, SoundMix, SoundSource,
    Strip, StripSend, edges_gain, levelled_tracks, sound_of_clip,
};
pub use clip::{
    ClipExport, camera_tape, clip_frame, clip_tape, composition_alone, flatten_clip,
    flatten_clip_with, generator_tape, graded_frame, lens_source, media_clip_frame, media_frame,
    media_frame_at, node_input, node_output, own_picture, places_sound, sound_alone,
    sound_of_media, tape, with_only,
};
pub use clock::Clock;
pub use follow::{attach_follows, follow_for, resolve_grade_follows, window_follow_matrix};
pub use plan::{
    LaneTrack, RenderPlan, Sound, auto_colors, flatten, flatten_lanes, flatten_led, flatten_sound,
    flatten_video, flatten_video_in_colors, framed, media_origin, output_colors,
    tag_text_clip_colors, timeline_colors, unpictured_colors, video_span, with_prepared,
};
pub use quiet::quiet_parts;
pub use share::{picture_share, shown_metas};
pub use shown::Shown;
pub use sounds::MixParts;
pub use stretch::{Stretch, block_of, stretch};
pub use vidcut_project::composition::composition_size;
pub use vidcut_project::duck::{Dip, DipGrid};
pub use vidcut_project::fades::Curve;
pub use vidcut_project::model::upscale_of;
pub use vidcut_project::nesting::{NESTED, Run};
pub use vidcut_project::pace::{
    ClipPlay, FileClock, Pace, TIME_EPS, at_rate, per_frame, retime_at, retime_of, split_source_pos,
};
pub use vidcut_project::tape::{SpanPiece, TapeEntry, active_span, crossing_span, span_pieces};
pub use video::{
    BLACK, Generated, Image, Move, Moving, Over, Placed, Ramp, Shape, Shift, ShownTitle, Smooth,
    VideoPiece, WHOLE, image_of, mattes_of,
};
pub(crate) use video::{CacheFrames, MatteFile};
