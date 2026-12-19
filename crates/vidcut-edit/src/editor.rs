mod calc;
pub(crate) mod color;
mod diff;
mod edit;
pub(crate) mod edit_cmd;
pub(crate) mod export;
pub mod import;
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

#[doc(hidden)]
pub use calc::{Ask, CalcCtx, Missing};
pub use calc::{
    CopyStill, EditEffects, EditOutcome, EditOutput, EditSettings, ExportStillImage, FileWrite,
    GeneratedProxy, ImportStillEffect, KnownFileTranscripts, KnownHeardSpeech, KnownTranscript,
    KnownValues, KnownVoiceSignatures, Need, NeedKey, PresentKey, ProbedMedia, RemoveTranscript,
    RenderStillEffect, UsedTranscript, WriteStillSidecar, present_key,
};

pub use diff::moved_to;
pub use edit::{outcome, outcome_step, preview, preview_step};
#[doc(hidden)]
pub use import::open_otio_calc;
pub use import::project_from_otio_step;
#[doc(hidden)]
pub use looks::TrackLook;
pub use looks::{
    Models, ReframeLook, auto_color_looks, close_up_looks, find_subject, lens_looks, models_after,
    models_used, qualifier_pick_looks, reframe_looks, smart_switch_looks, stabilize_looks,
    still_looks, subject_looks, window_track_looks,
};
pub use masks::{
    MaskNeed, TrackNeed, mask_looks, mask_remakes, mask_retrack_looks, mask_track_looks, masked,
    masks_made_only, masks_refreshed, prepared_for_plan, track_looks,
};
#[doc(hidden)]
pub use query::query;
pub use resolve::{
    compound_context, mark_duration, media_context, patch_duck, rate, resolve_any_clip,
    resolve_bus_or_track, resolve_clip, resolve_cue, resolve_strip, resolve_subtitle_index,
    resolve_subtitle_track, resolve_track, resolve_track_or_vca, resolve_track_there,
    source_context, timeline_context,
};
#[doc(hidden)]
pub use speech::sound_plan;
pub use state::Editor;
#[doc(hidden)]
pub use vidcut_commands::history::Labels;
#[cfg(any(debug_assertions, test))]
pub(crate) use vidcut_commands::history::to_json;
pub use vidcut_commands::history::{
    Added, Chain, EXTERNAL, Entries, Entry, EntryCache, HISTORY_CAP, HISTORY_ENTRIES_BYTES,
    History, HistoryMeta, HistoryStore, Moved,
};
pub(crate) use vidcut_commands::history::{Delta, changed, climb, climb_with_pg, over, shift};
#[cfg(test)]
pub(crate) use vidcut_commands::history::{moved_only, project_change, undo_step};

#[cfg(test)]
mod tests;
