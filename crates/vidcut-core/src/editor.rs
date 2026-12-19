mod calc;
pub(crate) mod color;
mod delta;
mod diff;
mod edit;
pub(crate) mod edit_cmd;
mod env;
pub(crate) mod export;
mod import;
mod looks;
mod masks;
mod media;
pub(crate) mod media_cmd;
pub(crate) mod picture;
pub(crate) mod project;
mod query;
mod resolve;
pub(crate) mod sound;
mod speech;
mod state;
pub(crate) mod subtitles;
pub(crate) mod timeline;
pub(crate) mod window;

pub(super) use calc::{Ask, CalcCtx, Missing};
pub use calc::{
    CopyStill, EditEffects, EditOutcome, EditOutput, EditSettings, ExportStillImage, FileWrite,
    ImportStillEffect, KnownFileTranscripts, KnownHeardSpeech, KnownTranscript, KnownValues,
    KnownVoiceSignatures, Need, NeedKey, PgPending, PresentKey, RemoveTranscript,
    RenderStillEffect, UsedTranscript, WriteStillSidecar, present_key,
};

pub(crate) use diff::climb;
pub use diff::{Chain, moved_to};
pub use edit::{outcome, outcome_step, preview, preview_step};
pub use env::{Env, GeneratedProxy, ProbedMedia};
#[cfg(test)]
pub(crate) use import::open_otio_calc;
pub use import::project_from_otio_step;
pub(crate) use looks::TrackLook;
pub use looks::{
    Models, ReframeLook, auto_color_looks, close_up_looks, find_subject, lens_looks, models_after,
    models_used, qualifier_pick_looks, reframe_looks, smart_switch_looks, stabilize_looks,
    still_looks, subject_looks, window_track_looks,
};
pub use masks::{
    MaskNeed, TrackNeed, mask_looks, mask_remakes, mask_retrack_looks, mask_track_looks, masked,
    masks_made_only, masks_refreshed, prepared_for_plan, track_looks,
};
pub(crate) use query::query;
pub use resolve::{
    compound_context, mark_duration, media_context, patch_duck, rate, resolve_any_clip,
    resolve_bus_or_track, resolve_clip, resolve_cue, resolve_strip, resolve_subtitle_index,
    resolve_subtitle_track, resolve_track, resolve_track_or_vca, resolve_track_there,
    source_context, timeline_context,
};
pub(crate) use speech::sound_plan;
pub use state::{Editor, Entry, History, Moved};
pub(crate) use state::{Entries, HISTORY_CAP, HISTORY_ENTRIES_BYTES, Labels};

#[cfg(test)]
pub(crate) use state::EXTERNAL;

#[cfg(test)]
mod tests;
