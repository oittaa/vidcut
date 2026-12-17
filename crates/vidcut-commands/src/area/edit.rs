use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use vidcut_project::model::MediaId;
use vidcut_project::model::{AudioTransition, ClipId, Ease, PictureTransition, TrackClip};
use vidcut_project::patch::given;
use vidcut_project::sound_sets::{
    AudioPluginSet, BatchCrossFade, BatchFade, CompressorSet, DialogueLevelerSet, EqualizerSet,
    FadeEnd, NoiseReductionSet, ReverbSet, SoundFadeSet,
};
use vidcut_project::speech::{Detect, SpokenWord};
use vidcut_project::time::{RangeSpec, Rational, TimeSpec};

use crate::OneOrMany;
use crate::area::{Area, push_clip_ref, push_clip_refs};
use crate::defaults::{
    insert_mode, min_speech, scene_threshold, silence_threshold, speech_threshold, yes,
};
use crate::types::{
    ClipAttribute, ClipPart, ClipRef, CueRef, KeyTiming, MoveMode, PasteKeyTiming, Resync,
    SourceParams, TrimEdge,
};
use vidcut_project::model::{Align, Edge, NormalizeMode};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "method", content = "params")]
#[allow(clippy::large_enum_variant)]
pub enum EditCommand {
    /// Open a compound clip into the timeline: pass `clip` (on the timeline)
    /// or `compound` (from the Media tab). A nested timeline (`clip`) opens
    /// its timeline, with no path.
    #[serde(rename = "compound.open")]
    CompoundOpen {
        #[serde(default)]
        clip: Option<ClipRef>,
        #[serde(default)]
        compound: Option<String>,
    },
    /// Write the open compound clip's edits back and close it. `to` picks the
    /// path level to return to (0 for the enclosing timeline). Default: one level.
    #[serde(rename = "compound.close")]
    CompoundClose {
        #[serde(default)]
        to: Option<usize>,
    },
    /// Change a compound clip's name or starting timecode. Pass `compound`
    /// (from the Media tab), `clip` (on the timeline), or neither for the
    /// open compound clip. A new name shows on each copy that has no name of
    /// its own (`clip.set` `name`).
    #[serde(rename = "compound.set")]
    CompoundSet {
        /// A copy on the timeline (by clip id, label, or `playhead`).
        #[serde(default)]
        clip: Option<ClipRef>,
        /// A compound clip in the Media tab (by id or name).
        #[serde(default)]
        compound: Option<String>,
        /// The new name. Two compound clips can have the same name.
        #[serde(default)]
        name: Option<String>,
        /// The new starting timecode (`HH:MM:SS:FF`, frames, or seconds).
        #[serde(default)]
        start_tc: Option<TimeSpec>,
    },
    /// Append (Shift+F12): after the last clip of the target track. Sound
    /// alone with no `track` goes at the end of the timeline, on the audio
    /// track after the last one with sound linked to V1 (A2 when there is
    /// none), made if needed. The sound of a picture does not write over a
    /// clip: with a clip at its first frame, it starts at the end of that
    /// clip, in sync, and stops at the next clip. The append fails and
    /// changes nothing when a clip starts inside a sound whose first frame
    /// is free, or when no frame of the sound is left. The timeline marks
    /// clear after the edit.
    #[serde(rename = "edit.append")]
    EditAppend {
        #[serde(flatten)]
        source: SourceParams,
        /// `true` keeps the timeline In and Out.
        #[serde(default)]
        keep_marks: bool,
        /// A picture goes after the last clip of the timeline, on any
        /// track, as Append at End on the Edit page.
        #[serde(default)]
        across: bool,
    },
    /// Smart Insert (F9): at the edit point nearest `playhead`. With timeline
    /// marks, at the timeline In, or backtimed to a lone Out; In and Out cut
    /// the clip to their length. The marks clear after the edit. Returns
    /// the frame where the clip went in as `at`.
    #[serde(rename = "edit.smart_insert")]
    EditSmartInsert {
        #[serde(flatten)]
        source: SourceParams,
        playhead: TimeSpec,
        /// `false` ignores the timeline In/Out and keeps them.
        #[serde(default = "yes")]
        use_marks: bool,
    },
    /// Insert at an exact frame, splitting a clip there.
    #[serde(rename = "edit.insert")]
    EditInsert {
        #[serde(flatten)]
        source: SourceParams,
        at: TimeSpec,
        /// Insert (F9): at the timeline In, or backtimed to a lone Out,
        /// instead of at `at`. In and Out cut the clip to their length. The
        /// marks clear after the edit.
        #[serde(default)]
        use_marks: bool,
        /// Past the end of V1, the clip goes in at `at`, and the gap before
        /// it stays, as on the Edit page. Without it, Ripple On puts the
        /// clip at the end of V1.
        #[serde(default)]
        gap: bool,
        /// Open the unlocked tracks, as Insert on the Edit page: a clip
        /// across the frame is cut, and the clips after it move right by
        /// the length of the new clip. A track with Sync Lock and Auto
        /// Select both off stays as it is, unless it takes a part of the
        /// new clip. The clip goes in at its frame, also past the end of V1.
        /// Not with `gap`.
        #[serde(default)]
        across: bool,
    },
    /// Fit to Fill (Shift+F11): the source fills the timeline In–Out, else
    /// the clip or gap at `at` on the target track. A lone In or Out does
    /// not count. Its speed changes to fit. It writes over the range, and
    /// nothing moves. The marks clear after the edit.
    #[serde(rename = "edit.fit_to_fill")]
    EditFitToFill {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Replace (F11): the frame `source_at` of the media goes on the frame
    /// `at` of the timeline. The new clip fills the timeline In–Out, else the
    /// clip or the gap between clips at `at` on the target track, else it
    /// has all of the media. It stops at the first and the last frame of the
    /// media, and the rest of the range keeps its clips. The source marks do
    /// not count. Nothing moves, and the playhead stays. The marks clear
    /// after the edit.
    #[serde(rename = "edit.replace_clip")]
    EditReplaceClip {
        #[serde(flatten)]
        source: SourceParams,
        /// The frame of the timeline. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The frame of the media, from its start, that goes on `at`.
        source_at: TimeSpec,
    },
    /// Overwrite (F10): at the timeline In, backtimed to a lone Out, or at
    /// `at`. In and Out cut the clip to their length. Past the end of V1, it
    /// leaves a gap. The marks clear after the edit.
    #[serde(rename = "edit.overwrite")]
    EditOverwrite {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// `false` ignores the timeline In/Out and writes at `at` (drag and
        /// drop places by position).
        #[serde(default = "yes")]
        use_marks: bool,
        /// On an audio track, put each clip on a layer above the clips
        /// that it covers, which stay whole (Layered Audio Editing).
        #[serde(default)]
        layered: bool,
    },
    /// Ripple Overwrite (Shift+F10): replace the In–Out range or the clip at
    /// `at`. With In and Out, the clip starts at the In, also past the end of
    /// V1. The marks clear after the edit.
    #[serde(rename = "edit.ripple_overwrite")]
    EditRippleOverwrite {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// `false` ignores the timeline In/Out and replaces the clip at `at`.
        #[serde(default = "yes")]
        use_marks: bool,
        /// `true` keeps the timeline In and Out after the edit.
        #[serde(default)]
        keep_marks: bool,
    },
    /// Place On Top (F12): on the first track above every clip in its span,
    /// and above V1 when V1 has clips (made if needed), never rippling.
    /// Sound alone goes on a new audio
    /// track after the last one. Lines up with the timeline In, a lone Out,
    /// with `to_edit` the edit nearest `at` (within 5 frames), or `at`. The
    /// marks clear after the edit. Returns the clip and its track.
    #[serde(rename = "edit.place_on_top")]
    EditPlaceOnTop {
        #[serde(flatten)]
        source: SourceParams,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// `false` ignores the timeline In/Out.
        #[serde(default = "yes")]
        use_marks: bool,
        /// With no marks, line up with the edit nearest `at` when it is
        /// within 5 frames (Place On Top on the Cut page).
        #[serde(default)]
        to_edit: bool,
    },
    /// Close Up: a copy of the top enabled clip at a frame, in sync and
    /// with no sound, on the first video track above every clip in its
    /// span (made if needed, with one new audio track for each new video
    /// track). A generator, a title or an adjustment clip is not that clip:
    /// the clip under it is. The frame is the timeline In, else the Out,
    /// else `at`. It runs from the In, else the clip's start, to the Out,
    /// else the clip's end. With no marks it runs 5 seconds from `at`.
    /// Without an Out it stays in the clip. With an In and an Out it stops
    /// at the Out or at the end of the source media. The copy keeps the
    /// grade of the clip, and no other picture setting. The face
    /// model looks at the first frame of the copy. With no face, the copy
    /// has zoom 2 at the middle. With faces, it has the largest zoom up to
    /// `zoom`, and at least 1, at which the box around the faces, a tenth
    /// larger, fits in the frame. The middle of that box goes as near to
    /// the middle of the frame as the picture lets while it covers what it
    /// covers at zoom 1. Clears
    /// the timeline marks. Returns the clip, its track, the `reference`
    /// clip and the `playhead` after the edit, at its end. With no clip at
    /// the frame, nothing changes and it returns no clip.
    #[serde(rename = "edit.close_up")]
    EditCloseUp {
        /// The playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The largest zoom of a copy that shows faces, from 1 to 100.
        /// Usual: 1.5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zoom: Option<f64>,
        /// Download the face model when it is not on this computer, checked
        /// against its SHA-256 (233 kB). Without it, a missing model is an
        /// error that tells its size.
        #[serde(default)]
        download: bool,
    },
    /// Source Overwrite: in sync by timecode with a clip on the timeline, on
    /// the first track above every clip in its span (made if needed). An
    /// audio-only edit makes a new top audio track. The timeline marks win
    /// over the source marks. With neither, the whole file goes in, by the
    /// clip at `at`. Clears the timeline marks. Returns the clip, its track,
    /// the `reference` clip and the `playhead` after the edit. It refuses
    /// when the file has no timecode in common with the timeline. A compound
    /// clip counts by its own start timecode, as the source and on the
    /// timeline.
    #[serde(rename = "edit.source_overwrite")]
    EditSourceOverwrite {
        #[serde(flatten)]
        source: SourceParams,
        /// The playhead. An edit with no marks reads it. With source marks, a
        /// playhead at or past the timeline's end lets the marks pass the end
        /// of every clip.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Line up by the file's synced group in place of the timecode. Only
        /// clips of that group count as the reference.
        #[serde(default)]
        group: bool,
        /// Keep the timeline marks, for the next file of an `apply`.
        #[serde(default)]
        keep_marks: bool,
        /// Line up as the Multi Source viewer does. It needs `range`. The
        /// reference is the clip at `at` that shows part of `range`, else the
        /// first clip that does. The playhead goes to the clip's end.
        #[serde(default)]
        grid: bool,
    },
    /// Split at one or more frames (Ctrl+\).
    #[serde(rename = "edit.split")]
    EditSplit {
        at: OneOrMany<TimeSpec>,
        /// Only split these clips.
        #[serde(default)]
        clips: Vec<ClipRef>,
        /// Split these clips alone, not the clips linked to them (Linked
        /// Selection off). The part before the split stays in the link
        /// group. The part after it has no link.
        #[serde(default)]
        alone: bool,
    },
    /// Join Match Edit Clips: clips that a split left join back into one.
    /// Two or more `clips` join where they meet. Otherwise the clips that
    /// meet at `at` (default: the playhead) join, only the given ones if
    /// any are there (decision D49). Their linked clips that meet each
    /// other on one track join too. When such a pair cannot join, nothing
    /// joins.
    #[serde(rename = "edit.join")]
    EditJoin {
        /// Where the clips meet. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// The clips to join.
        #[serde(default)]
        clips: Vec<ClipRef>,
    },
    /// The Dissolve button and Ctrl+T (decision D50): a Cross Dissolve on
    /// the edit of `track` (default V1) nearest `at` (default: the
    /// playhead), and a Cross Fade +3 dB where its clips' sounds meet
    /// there, or a Cross Fade 0 dB with a smooth cut (the Smooth Cut
    /// button). `length` (default 1 s, 0.2 s for a smooth cut) is shortened
    /// to the frames its clips' media and the track leave. `align`: centered
    /// on the edit, starting
    /// on it or ending on it. `before` and `after` instead give each side
    /// of the edit, each shortened to its own media, as dragging a
    /// dissolve's edge does. `picture` or `sound` false leaves that one
    /// out. `all`: on every edit between two clips of the track (Add
    /// Dissolve to All Edits). Transitions on those edits go. A transition
    /// that is the same as the one it replaces but for its length keeps its
    /// curve, with the frames of the keys scaled to the new length.
    #[serde(rename = "edit.dissolve")]
    EditDissolve {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        /// The selected clips (Ctrl+T): a dissolve on each of their edges
        /// instead, on their own tracks.
        #[serde(default)]
        clips: Vec<ClipRef>,
        #[serde(default)]
        length: Option<TimeSpec>,
        #[serde(default)]
        align: Align,
        /// Frames before the edit, with `after`, instead of `length` and
        /// `align`.
        #[serde(default)]
        before: Option<TimeSpec>,
        /// Frames after the edit, with `before`.
        #[serde(default)]
        after: Option<TimeSpec>,
        #[serde(default = "yes")]
        picture: bool,
        #[serde(default = "yes")]
        sound: bool,
        #[serde(default)]
        all: bool,
        /// A cross dissolve, a dip to color, an edge wipe, a smooth cut, a
        /// push or a slide.
        /// Left out, a cross dissolve.
        #[serde(default, skip_serializing_if = "PictureTransition::is_dissolve")]
        transition: PictureTransition,
        /// Cross Fade +3 dB, -3 dB or 0 dB, with optional independent `fade_in`
        /// and `fade_out` curves. Left out: Cross Fade +3 dB, or 0 dB with a
        /// smooth cut.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_transition: Option<AudioTransition>,
        /// Download the model of the Process of a smooth cut, if this
        /// computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Sets the type of a transition on the edit of `track` nearest `at`
    /// (default: the playhead). The length stays. Give `transition` for a
    /// picture transition (`track` default V1) or `audio_transition` for a
    /// sound cross fade (`track` default the first audio track).
    #[serde(rename = "edit.transition")]
    EditTransition {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transition: Option<PictureTransition>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio_transition: Option<AudioTransition>,
        /// Download the model of the Process of a smooth cut, if this
        /// computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// The Cut button (decision D50): the edit of `track` (default V1)
    /// nearest `at` (default: the playhead) becomes a cut again, its
    /// transitions gone, those of its clips' sounds too. `picture` or
    /// `sound` false keeps those. `all`: every transition of the track
    /// (Clear Transition from All Edits).
    #[serde(rename = "edit.remove_transition")]
    EditRemoveTransition {
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        track: Option<String>,
        #[serde(default = "yes")]
        picture: bool,
        #[serde(default = "yes")]
        sound: bool,
        #[serde(default)]
        all: bool,
    },
    /// Delete clips. On V1 it ripples unless `lift`: V1 closes the part
    /// of the gap that is empty on every track, and the clips after it
    /// follow. Elsewhere gaps close only where V1 has nothing. When a
    /// ripple moves the playhead, returns the new `playhead`.
    #[serde(rename = "edit.delete")]
    EditDelete {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        lift: bool,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// Ripple the tracks, whatever Ripple On is: take the frames of the
        /// clips out of each unlocked track that has one of the clips, Sync
        /// Lock or Auto Select, as Delete on the Edit page does. A clip on
        /// a locked track stays. With `lift`, or with Position Lock on a
        /// track, the clips go and leave a gap.
        #[serde(default)]
        across: bool,
    },
    /// Delete a range on unlocked tracks; ripples unless `lift` or Ripple On
    /// is off. With `across` and `ripple`, ripples only tracks with Sync Lock
    /// on (plus `track`, when deleting a selected gap). With `auto_select`,
    /// lifts only tracks with Auto Select on and ripples tracks with Auto
    /// Select or Sync Lock on. When the ripple moves the playhead, returns
    /// the new `playhead`. When the timeline In and Out mark the range, they
    /// are cleared.
    #[serde(rename = "edit.delete_range")]
    EditDeleteRange {
        range: RangeSpec,
        #[serde(default)]
        lift: bool,
        /// Ripple whatever Ripple On is, as Delete on the Edit page does.
        /// With `lift`, a gap is left.
        #[serde(default)]
        across: bool,
        /// Limit the edit to unlocked tracks with Auto Select on (or Sync Lock
        /// on too when rippling).
        #[serde(default)]
        auto_select: bool,
        /// The track of a selected gap on the Edit page. That track and each
        /// unlocked track with Sync Lock on ripple.
        #[serde(default)]
        track: Option<String>,
    },
    /// Delete multiple timeline ranges in one undoable edit (right-to-left).
    /// Coalesces overlapping ranges and ripples unless `lift` or Ripple On
    /// is off. When any ripple moves the playhead, returns the new
    /// `playhead`.
    #[serde(rename = "edit.delete_ranges")]
    EditDeleteRanges {
        ranges: Vec<RangeSpec>,
        #[serde(default)]
        lift: bool,
        #[serde(default)]
        across: bool,
        #[serde(default)]
        auto_select: bool,
    },
    /// Close the V1 gap containing `at`. The clips of other tracks after
    /// the gap move back with V1. A clip that starts in the gap stays.
    #[serde(rename = "edit.close_gap")]
    EditCloseGap { at: TimeSpec },
    /// Ripple a gap, as the Trim tool does on the edge of a gap: the `edge`
    /// of the gap of `track` at `at` moves by `by`, and the gap gets shorter
    /// or longer. The clips after the gap move, on `track` and on each
    /// unlocked track with Sync Lock on. On those tracks, a clip across the
    /// frames that go out or the frame where room opens is cut. The gap needs
    /// a clip after it.
    #[serde(rename = "edit.ripple_gap")]
    EditRippleGap {
        track: String,
        at: TimeSpec,
        edge: Edge,
        by: TimeSpec,
    },
    /// Delete Gaps: close each gap that is empty on every video and audio
    /// track, from the first clip to the last. Each unlocked track with
    /// Sync Lock on moves back. A track with Sync Lock off stays. When it
    /// moves the playhead, returns the new `playhead`.
    #[serde(rename = "edit.delete_gaps")]
    EditDeleteGaps {},
    /// Move clips to an edit point (`insert`) or over whatever is there
    /// (`overwrite`). `to` is where the first of `clips` starts, in the
    /// timeline as it is before the move; `track` moves them to another track
    /// (the next new track is made). Each linked clip moves by the same count
    /// of tracks of its own kind. A linked clip on a locked track stays. Only
    /// V1 inserts; elsewhere clips overwrite. With Ripple On, V1 closes where
    /// its clips were, and a move past the end of V1 goes to that end. A move
    /// stops where the first linked clip comes to frame 0. An insert on V1
    /// cuts that clip there, and `to` is where its first picture starts.
    #[serde(rename = "edit.move")]
    EditMove {
        clips: OneOrMany<ClipRef>,
        to: TimeSpec,
        #[serde(default = "insert_mode")]
        mode: MoveMode,
        #[serde(default)]
        track: Option<String>,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// Only with the `overwrite` mode. Keep the gaps whatever Ripple On is,
        /// as on the Edit page: V1 does not close where the clips were, and
        /// they go to `to` also past the end of V1. Only these clips and
        /// their linked clips move: cues and the clips of other tracks stay.
        #[serde(default)]
        gap: bool,
    },
    /// Nudge clips `by` frames (`.` and `,`). Each clip writes over what
    /// it moves into, and leaves a gap where it was. The other clips of
    /// its track do not move. No clip moves before frame 0. With
    /// `attached`, a clip of another track whose first frame is over a
    /// moved V1 clip moves with it and with its linked clips (the Cut
    /// page). A clip linked to a V1 clip that does not move stays.
    #[serde(rename = "edit.nudge")]
    EditNudge {
        clips: OneOrMany<ClipRef>,
        /// Frames to move: positive is later.
        by: TimeSpec,
        #[serde(default)]
        attached: bool,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
    },
    /// Move a clip onto another, replacing it (rippling the difference).
    #[serde(rename = "edit.replace")]
    EditReplace { clip: ClipRef, onto: ClipRef },
    /// Move a clip of an audio track to `at`, else leave it where it is,
    /// and put it on the layer above the clips that it covers. They stay
    /// whole. A drag onto a clip with Layered Audio Editing on does this.
    /// Returns the track.
    #[serde(rename = "edit.raise")]
    EditRaise {
        clip: ClipRef,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Keep the clip on its layer: a drag with Show Audio Track Layers
        /// on. The clips that it meets there go whole to a layer above.
        #[serde(default)]
        keep_row: bool,
    },
    /// Flatten Audio Track Layers: on each audio track with layers, cut
    /// each clip at the edges of the clips above it. Only the heard parts
    /// stay, on one layer, and only the fades of the upper clips. Returns
    /// the tracks.
    #[serde(rename = "edit.flatten_layers")]
    EditFlattenLayers {},
    /// Resize a clip edge `by` frames (positive = later) or `to` a frame.
    #[serde(rename = "edit.trim")]
    EditTrim {
        clip: ClipRef,
        edge: Edge,
        #[serde(default)]
        by: Option<TimeSpec>,
        #[serde(default)]
        to: Option<TimeSpec>,
        /// Override Ripple On for this trim.
        #[serde(default)]
        ripple: Option<bool>,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// Ripple each unlocked track that has a trimmed clip or Sync Lock,
        /// whatever Ripple On is. Each track loses the frames that the trim
        /// takes out, or gets the room that it adds, at the edge of its own
        /// trimmed clip. Another track does it at an edit within 1 second of
        /// the old Out or In of `clip`: the last edit at or before it, else
        /// the first edit after it. For a shorter Out, an edit with fewer
        /// frames before it than the trim does not count. Without such an
        /// edit, it does it at the trim point, and a clip across those
        /// frames is cut. Not with `ripple` false.
        #[serde(default)]
        across: bool,
        /// With `across`: more clip edges at the same frame that trim in
        /// the same ripple. The clips after each edge move as the clips
        /// after `clip` do.
        #[serde(default)]
        with: Vec<TrimEdge>,
        /// On an audio track, a clip that the trim covers goes whole to a
        /// layer above, and is not cut (Layered Audio Editing).
        #[serde(default)]
        layered: bool,
    },
    /// Roll the edit at a clip's edge. With a gap at that edge, the edge of
    /// the clip and of its linked clips moves, and the gap changes. It stops
    /// one frame short of the next clip.
    #[serde(rename = "edit.roll")]
    EditRoll {
        clip: ClipRef,
        edge: Edge,
        by: TimeSpec,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
    },
    /// Slip a clip's content.
    #[serde(rename = "edit.slip")]
    EditSlip {
        clip: ClipRef,
        by: TimeSpec,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
    },
    /// Take Selector: make a clip a take selector. Its take 1 is the clip
    /// itself. Not a title, a generator, a clip with a speed change or the
    /// sound clip of a linked picture: the sound follows the take selector
    /// of its picture. Ripple Take starts off. A take selector with a speed
    /// change takes no take requests but `take.finalize`.
    #[serde(rename = "take.create")]
    TakeCreate { clip: ClipRef },
    /// Add a take to a take selector: media, a compound clip or a timeline of
    /// the Media Pool. A clip that is not a take selector becomes one. The new
    /// take goes in use, as with `take.select`. A picture with a linked sound
    /// clip takes no media with no sound. It takes a compound clip or timeline
    /// with no sound. The media of a take has each audio stream and channel
    /// that its sound clips use. Returns its number as `take`.
    #[serde(rename = "take.add")]
    TakeAdd {
        clip: ClipRef,
        /// Media id (`m1`). Not with `compound` or `timeline`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<MediaId>,
        /// A compound clip of the Media Pool, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compound: Option<String>,
        /// A timeline of the Media Pool, by id or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// The part of the source, as TimeSpecs from its start. Left out:
        /// its marks, else all of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<RangeSpec>,
    },
    /// Use a take of a take selector. The clip keeps its settings, grade,
    /// effects and clip color, and its linked sound clips follow. The
    /// keyframes keep their place in the take selector. With
    /// Ripple Take on, the clip gets the length of the take, and the clips
    /// after it move. With it off, the clip keeps the length of the take
    /// selector: a shorter take leaves a gap.
    #[serde(rename = "take.select")]
    TakeSelect {
        clip: ClipRef,
        /// The number of the take, from 1.
        take: usize,
    },
    /// Delete a take of a take selector. When it is the take in use, the
    /// oldest take that is left goes in use first, as with `take.select`.
    /// The last take stays.
    #[serde(rename = "take.remove")]
    TakeRemove {
        clip: ClipRef,
        /// The number of the take, from 1.
        take: usize,
    },
    /// Slip a take of a take selector: move the part of its source that it
    /// shows, and keep its length.
    #[serde(rename = "take.slip")]
    TakeSlip {
        clip: ClipRef,
        /// The number of the take, from 1. Left out: the take in use.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        take: Option<usize>,
        by: TimeSpec,
    },
    /// Turn Ripple Take of a take selector on or off. On, the clip gets the
    /// length of the take in use at once, and the clips after it move. After
    /// a shorter take, the gap after the clip closes. Off,
    /// the clip gets back the length it had before Ripple Take went on, or
    /// the length of a shorter take in use. The clips after it move back.
    #[serde(rename = "take.ripple")]
    TakeRipple { clip: ClipRef, on: bool },
    /// Finalize Take: the clip keeps the take in use and stops being a take
    /// selector. The other takes go. A take selector with one take is
    /// refused.
    #[serde(rename = "take.finalize")]
    TakeFinalize { clip: ClipRef },
    /// New Compound Clip: the clips become one compound clip from the start
    /// of the first to the end of the last, their sound and any gaps
    /// included. Its picture stays on the lowest of their video tracks; a
    /// clip that was left out there puts it on a new track above. Its sound
    /// goes on the first audio track free there, and the two stay linked.
    /// A clip on a locked track stays out, whole. `name` is optional.
    /// Returns its clips.
    #[serde(rename = "edit.compound")]
    EditCompound {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        name: Option<String>,
        /// The bin of its copy in the Media tab. Default: the top level.
        #[serde(default)]
        bin: Option<String>,
        /// Starting timecode of the compound clip. Default: `00:00:00:00`.
        #[serde(default)]
        start_tc: Option<TimeSpec>,
        /// Take these clips alone, not the clips linked to them (Linked
        /// Selection off).
        #[serde(default)]
        alone: bool,
    },
    /// Convert In and Out to Compound Clip: cuts the clips and the subtitle
    /// cues of every track at the In mark and the Out mark. The cues stay on
    /// their tracks. It makes a compound clip of what is
    /// between them. It goes on the lowest picture track and the lowest
    /// sound track with clips in the range, and the clips outside the range
    /// stay. A clip on a locked track stays out, whole, and so does a cue on
    /// a locked subtitle track.
    /// `range` defaults to the timeline's marks,
    /// which stay. With one mark, the range runs from the start of the
    /// timeline or to its end. `name` is optional. Returns its clips.
    #[serde(rename = "edit.compound_range")]
    EditCompoundRange {
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        name: Option<String>,
        /// The bin of its copy in the Media tab. Default: the top level.
        #[serde(default)]
        bin: Option<String>,
        /// Starting timecode of the compound clip. Default: `00:00:00:00`.
        #[serde(default)]
        start_tc: Option<TimeSpec>,
    },
    /// Decompose in Place: a compound clip becomes the clips it holds, at
    /// their times, trimmed to the part it shows. Inner track n goes on the
    /// track of the compound clip's part of its kind plus n. Where a clip is in the way, a new
    /// track goes in, and that clip and the tracks above it move up. One made
    /// here brings its clips back whole. One from another editor brings them
    /// from its file: a picture block its pictures, and a
    /// sound block its sound. The picture settings and the effects of the
    /// compound clip itself are dropped, and a warning says so. Its speed
    /// goes to the clips it holds.
    #[serde(rename = "edit.decompose")]
    EditDecompose { clips: OneOrMany<ClipRef> },
    /// Slide clips (Dynamic Trim's Slide mode, or a drag of the lower half
    /// of a clip with the Trim tool): each keeps its media and moves, the
    /// clip before it getting longer and the one after it shorter (or the
    /// reverse). Clips of one track that touch slide together as one. On a
    /// side with a gap, the gap changes in place of a clip. The slide stops
    /// one frame short of a clip that does not touch it, and where the first
    /// of these clips or their linked clips comes to the timeline's start.
    #[serde(rename = "edit.slide")]
    EditSlide {
        clips: OneOrMany<ClipRef>,
        by: TimeSpec,
        /// Act on these clips alone, not on the clips linked to them
        /// (Linked Selection off). The clips stay in their link groups.
        #[serde(default)]
        alone: bool,
        /// The clips of other tracks follow the V1 frames under their first
        /// frame (the Cut page). Without it, they stay.
        #[serde(default)]
        attached: bool,
    },
    /// Ripple Delete Silence: cut the silent parts out of `clips` and close the
    /// gaps, as one undo step. `dry_run` reports the parts without cutting (the
    /// red stripes, `removed`). `parts` cuts a list of them instead, edited
    /// as the stripes are: the dry run's `removed` with
    /// parts left out to keep them and `start` or `end` moved to trim them.
    /// Returns the parts `removed`, their `frames`, and the number of
    /// `cross_fades` made.
    #[serde(rename = "edit.ripple_delete_silence")]
    EditRippleDeleteSilence {
        clips: OneOrMany<ClipRef>,
        /// Cut exactly these parts and find none: each `start..end`
        /// (timeline frames, `end` excluded) inside its `clip`, one of
        /// `clips`, and parts of a clip apart. `detect` and its settings are
        /// then unused.
        #[serde(default)]
        parts: Option<Vec<ClipPart>>,
        /// What counts as silence.
        #[serde(default)]
        detect: Detect,
        /// Sound below this level (dBFS) is silence (`detect: level`), from
        /// -100 to 10.
        #[serde(default = "silence_threshold")]
        threshold_db: f64,
        /// Speech probability (0..1) from which a moment is speech
        /// (`detect: speech`).
        #[serde(default = "speech_threshold")]
        speech_threshold: f64,
        /// Shorter speech doesn't count (`detect: speech`).
        #[serde(default = "min_speech")]
        min_speech: TimeSpec,
        /// Silence kept before each audible part ("pre head"). With
        /// `detect: level`, from 0 to 60 frames, and none by default. With
        /// `detect: speech`, 0.15 s by default.
        #[serde(default)]
        pre_head: Option<TimeSpec>,
        /// Silence kept after each audible part ("post tail"). With
        /// `detect: level`, from 0 to 60 frames, and none by default. With
        /// `detect: speech`, 0.15 s by default.
        #[serde(default)]
        post_tail: Option<TimeSpec>,
        /// The shortest silence removed ("minimum to trip"). With
        /// `detect: level`, from 2 to 60 frames, and 30 by default. With
        /// `detect: speech`, 0.5 s by default.
        #[serde(default)]
        min: Option<TimeSpec>,
        /// Cross Fade Audio: a 2-frame Cross Fade 0 dB on the sound where
        /// two parts that stay meet after the cut.
        #[serde(default)]
        cross_fade: bool,
        /// `detect: speech` hears with transcribe.cpp's library and Silero VAD:
        /// download them if this computer doesn't have them yet, each checked
        /// against its SHA-256. Without it, a missing one is an error that
        /// says what would be downloaded.
        #[serde(default)]
        download: bool,
    },
    /// Ripple Delete Words: take these words out of the timeline. Each is a
    /// `start` and `end` from `analyze.words` (its other fields are
    /// ignored). Touching or overlapping spans are one cut. The spans come
    /// out of every unlocked track and the rest closes up, whether or not
    /// ripple is on; with `lift`, a gap is left instead. A dry run says what
    /// would go and changes nothing.
    #[serde(rename = "edit.ripple_delete_words")]
    EditRippleDeleteWords {
        words: Vec<SpokenWord>,
        /// Move each cut's edges to the quietest frame boundary nearby, in the
        /// sound of the tracks heard there, as far as the clips' transcripts
        /// show the words: inward no further than a third into any word
        /// wholly inside the cut, so the words cut always lose their middles,
        /// and outward only into the pause beside it, up to the next word,
        /// within about a tenth of a second. Without a transcript the edges
        /// stay. Levels not measured yet are measured first.
        #[serde(default)]
        quiet: bool,
        /// Clear the timeline In and Out in the same step, as the
        /// Transcription window does when they mark the words it deletes.
        #[serde(default)]
        clear_marks: bool,
        /// Clear the spans and leave the gap, as Delete in the Transcription
        /// window does with ripple off.
        #[serde(default)]
        lift: bool,
    },
    /// Detect Scene Cuts: split `clips` where their shots change.
    #[serde(rename = "edit.detect_scene_cuts")]
    EditDetectSceneCuts {
        clips: OneOrMany<ClipRef>,
        /// Scene score (0..100) from which a frame starts a new shot.
        #[serde(default = "scene_threshold")]
        threshold: f64,
    },
    /// Audio-only roll at a clip's edge (J/L cut). With a gap or a clip with
    /// no sound on one side, only the sound on the other side moves. It stops
    /// at the media's ends, at the nearest sound on the track and at the
    /// timeline's start.
    #[serde(rename = "edit.audio_roll")]
    EditAudioRoll {
        clip: ClipRef,
        edge: Edge,
        by: TimeSpec,
    },
    /// Bring a clip and the clips linked to it back into sync. A clip is out
    /// of sync when it plays at another time against a linked clip of the
    /// other kind (picture or sound) than when `clip.link` linked them.
    /// Clips that `clip.link` did not link are out of sync only against
    /// clips of the same media. A picture is out of sync when one of its
    /// sound clips is. Clips with a speed change have no sync offset. A
    /// picture with two or more sound clips takes only the `others` fixes.
    /// A picture with one sound clip takes no fix that moves a clip later.
    /// `timecode` (Resync Clip) lines the clip up with the timeline
    /// timecode instead, whether it is out of sync with its links or not.
    /// One undo step. Returns the `clip`.
    #[serde(rename = "edit.resync")]
    EditResync {
        /// Only `timecode` can leave it out: then the clip at `at` that is off
        /// its source timecode moves. Clips on locked tracks do not count.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clip: Option<ClipRef>,
        how: Resync,
        /// Only without `clip`. Default: the playhead.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<TimeSpec>,
        /// Keep the gaps whatever Ripple On is, as on the Edit page: V1 does
        /// not close where a moved clip was, and a move past the end of V1
        /// goes to its place.
        #[serde(default)]
        gap: bool,
    },
    /// Move clips' head or tail to `at` (Trim Start/End to Playhead).
    #[serde(rename = "edit.trim_to_playhead")]
    EditTrimToPlayhead {
        edge: Edge,
        at: TimeSpec,
        #[serde(default)]
        clips: Vec<ClipRef>,
        #[serde(default)]
        ripple: Option<bool>,
        /// As Trim Start and Trim End on the Edit page. Without `clips`, the
        /// clips under `at` on each unlocked track with Auto Select on. With
        /// `ripple`, each unlocked track with Sync Lock on moves too. When
        /// the edges are at different frames, the clip of the lowest video
        /// track ripples, and the others are trimmed first with no ripple.
        /// A track with no trimmed clip moves at an edit within 1 second of
        /// the old edge, as with `edit.trim`.
        #[serde(default)]
        across: bool,
    },
    /// Roll clips' head or tail to `at` (Trim > Roll > Start or End to
    /// Playhead), as `edit.roll` does. Without `clips`, the clip under `at`
    /// on each unlocked track. For the tail, a clip that ends at `at` counts
    /// and a clip that starts there does not. With `clips`, those clips, also
    /// when `at` is outside them. A clip on a locked track does not roll, and
    /// a linked part on a locked track stays. A roll that needs more source
    /// frames than a clip has does nothing. Another roll that cannot go gives
    /// an error.
    #[serde(rename = "edit.roll_to_playhead")]
    EditRollToPlayhead {
        edge: Edge,
        at: TimeSpec,
        #[serde(default)]
        clips: Vec<ClipRef>,
        /// Act on these clips alone, not on the clips linked to them.
        #[serde(default)]
        alone: bool,
    },
    /// Change Clip Duration (Ctrl+D). `end` runs each clip to the end of its
    /// media, and a longer duration stops there. It ripples as a trim with
    /// Ripple On does, whatever Ripple On is, unless `ripple` is false.
    /// Without ripple, a longer clip writes over the next clip, and a
    /// shorter one leaves a gap.
    #[serde(rename = "edit.change_duration")]
    EditChangeDuration {
        clips: OneOrMany<ClipRef>,
        duration: TimeSpec,
        #[serde(default)]
        ripple: Option<bool>,
        /// Extend Beyond Clip Length: the rest of a duration longer than the
        /// media becomes a gap after the clip, where the edit ripples.
        #[serde(default)]
        extend: bool,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page.
        #[serde(default)]
        across: bool,
    },
    /// Change Clip Speed (R; decision D48): each clip plays at `speed`
    /// (2.0 twice as fast, 0.5 half, -1.0 backward, 0 a freeze frame). With
    /// ripple (Ripple On unless overridden) it keeps its source and its
    /// length changes, later clips following; without, it keeps its length.
    /// A freeze holds the frame at `at` (the playhead) when it is over the
    /// clip, else its first.
    #[serde(rename = "edit.change_speed")]
    EditChangeSpeed {
        clips: OneOrMany<ClipRef>,
        speed: f64,
        #[serde(default)]
        ripple: Option<bool>,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page.
        #[serde(default)]
        across: bool,
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Where the Transform, Crop and Composite keyframes go. Default:
        /// `maintain`.
        #[serde(default)]
        keyframes: KeyTiming,
        /// Download the model of the Retime Process that the clips then use,
        /// if this computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Rate-stretch a clip by dragging its `head` or `tail` edge to `to`,
    /// keeping the same source frames played at an adjusted speed.
    #[serde(rename = "edit.rate_stretch")]
    EditRateStretch {
        clip: ClipRef,
        edge: Edge,
        to: TimeSpec,
        #[serde(default)]
        ripple: Option<bool>,
        #[serde(default)]
        across: bool,
        #[serde(default)]
        keyframes: KeyTiming,
        #[serde(default)]
        alone: bool,
    },
    /// Set the speed of the section under `at` (the playhead) in each clip:
    /// 2.0 twice as fast, 0.5 half. The section keeps its source frames, and
    /// the sections after it move. With ripple (Ripple On unless overridden)
    /// the clip's length changes and later clips follow; without, the clip
    /// keeps its length. A clip with no speed keyframes changes as with
    /// `edit.change_speed`.
    /// On a clip with no speed keyframes, a speed under 0.0001 (0.01%) or 0
    /// gives a freeze frame, with or without ripple: the clip splits at
    /// `at`, the left part keeps its speed, and the right part holds the
    /// source frame at `at`. With `at` on its first frame, the whole clip
    /// holds that frame. With `at` after it, the whole clip holds its last
    /// frame. The length stays, and later clips stay. With `at` before the
    /// clip, or on a clip with speed keyframes, such a speed fails.
    #[serde(rename = "speed.set")]
    SpeedSet {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        speed: f64,
        #[serde(default)]
        ripple: Option<bool>,
        /// The clip's length follows the change, as with ripple, and the
        /// later clips stay: a longer clip writes over the next clip, and a
        /// shorter one leaves a gap (the Selection tool on the Edit page).
        /// Not with `ripple` true.
        #[serde(default)]
        overwrite: bool,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page. Not with `overwrite`.
        #[serde(default)]
        across: bool,
        /// Download the model of the Retime Process that the clips then use,
        /// if this computer doesn't have it yet, checked against its SHA-256.
        /// Without it, an export asks for it.
        #[serde(default)]
        download: bool,
    },
    /// Freeze the frame at `at` (the playhead) in each clip for 2 seconds:
    /// a freeze section between two new speed keyframes. With ripple (Ripple On
    /// unless overridden) the clip grows by 2 seconds and later clips follow;
    /// without, the clip keeps its length.
    #[serde(rename = "speed.freeze")]
    SpeedFreeze {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        ripple: Option<bool>,
        /// Ripple each unlocked track with Sync Lock on, as a Trim tool drag
        /// does on the Edit page.
        #[serde(default)]
        across: bool,
    },
    /// Play the section under `at` (the playhead) in each clip backward, or
    /// forward with `backward: false`. The section turns at the speed
    /// keyframe where it starts, the first section at the one where it
    /// ends. The sections after it go on from where it stops, at their
    /// speeds. The speed keyframes and the clip's length stay. A freeze
    /// frame has no direction.
    #[serde(rename = "speed.reverse")]
    SpeedReverse {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default = "yes")]
        backward: bool,
    },
    /// Ease the speed changes of the section under `at` (the playhead) in
    /// each clip: `ease_in` at the speed keyframe where it starts,
    /// `ease_out` at the one where it ends, `ease_in_out` at both and
    /// `linear` at neither. An eased speed keyframe changes the speed on a
    /// curve, from a sixth of a second before it to a sixth after it.
    #[serde(rename = "speed.ease")]
    SpeedEase {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        at: Option<TimeSpec>,
        ease: Ease,
    },
    /// Move the speed keyframe of each clip at the timeline frame `at` to
    /// `to`, or move the clip's first frame or its end there.
    /// A speed keyframe keeps its source frame. The sections on its two
    /// sides change speed, up to the speed keyframes next to it or the
    /// clip's edges, and the clip keeps its length. It stops at the time of
    /// the speed keyframe or edge next to it, and the source jumps there.
    /// An edge changes the speed of the whole clip. Each speed keyframe
    /// keeps its source frame, and its time scales with the clip's length.
    /// The clip cuts the clips that it reaches, with no ripple. After a move
    /// of the end, a linked picture clip that is not in `clips` keeps its
    /// length. First, the speed keyframes outside the clip go.
    #[serde(rename = "speed.move")]
    SpeedMove {
        clips: OneOrMany<ClipRef>,
        at: TimeSpec,
        to: TimeSpec,
        /// Move the speed keyframe along the sound: it takes the source
        /// frame that plays at `to`. Not for an edge.
        #[serde(default)]
        slide: bool,
    },
    /// Clear Timing Points: the speed keyframes of each clip go. The clip
    /// plays its source at 100% from its start, for the length of the
    /// source that it played. It cuts the clips that it reaches, with no
    /// ripple. Elastic Wave goes off.
    #[serde(rename = "speed.clear")]
    SpeedClear { clips: OneOrMany<ClipRef> },
    /// Copy clips (Ctrl+C): returns them with their tracks as `clips`,
    /// their compound definitions as `compounds` when needed, and the
    /// timeline's frame rate as `fps`, ready for `edit.paste`. The GUI
    /// also keeps them on its clipboard.
    /// With `range` instead of `clips`: the parts of the clips on the
    /// unlocked tracks in that range (Copy in the Transcription window).
    /// With `auto_select`, only unlocked tracks whose Auto Select is on.
    /// With `cues` instead (`q3`, or `S1@15s`): those cues with their
    /// subtitle tracks, as `cues`.
    /// With `timeline`, copies from that project timeline (id or name)
    /// without switching the open timeline.
    #[serde(rename = "edit.copy")]
    EditCopy {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        cues: Option<OneOrMany<CueRef>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        /// With `range`: take only unlocked tracks whose Auto Select is on.
        #[serde(default)]
        auto_select: bool,
    },
    /// Copy clip segments across multiple timeline ranges into `clips`,
    /// ready for `edit.paste` and the GUI clipboard.
    #[serde(rename = "edit.copy_ranges")]
    EditCopyRanges {
        ranges: Vec<RangeSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeline: Option<String>,
        #[serde(default)]
        auto_select: bool,
    },
    /// Cut clips (Ctrl+X): copy, then delete them as `edit.delete` does. When
    /// the ripple moves the playhead, returns the new `playhead`. With
    /// `range` or `ranges` instead of `clips`: copy the parts in those ranges,
    /// then take them out and leave a gap or ripple. With `auto_select`, copy
    /// only unlocked tracks whose Auto Select is on, and delete them; with
    /// `across`, ripple the tracks whose Auto Select or Sync Lock is on. With
    /// `cues` instead (`q3`, or `S1@15s`): copy those cues with their subtitle
    /// tracks, as `cues`, then delete them and leave a gap.
    #[serde(rename = "edit.cut")]
    EditCut {
        #[serde(default)]
        clips: Option<OneOrMany<ClipRef>>,
        #[serde(default)]
        range: Option<RangeSpec>,
        #[serde(default)]
        ranges: Option<Vec<RangeSpec>>,
        #[serde(default)]
        cues: Option<OneOrMany<CueRef>>,
        /// With `clips`: leave a gap, with no ripple (Ctrl+X on the Edit
        /// page).
        #[serde(default)]
        lift: bool,
        /// With `clips` or `range`: ripple the tracks as `edit.delete` with
        /// `across` does (Ripple Cut on the Edit page).
        #[serde(default)]
        across: bool,
        /// With `range`: copy only unlocked tracks whose Auto Select is on.
        #[serde(default)]
        auto_select: bool,
    },
    /// Paste clips (Ctrl+V) at `at`, each over its own track, keeping their
    /// spacing. Defaults: the GUI's clipboard and playhead. With `insert`
    /// and a clip from V1, V1 opens at `at` and the other tracks follow it
    /// (Paste on the Cut page and in the Transcription window). It opens
    /// from the start of the clips to the end of their last V1 clip. Clips
    /// from other tracks overwrite, unless `all_tracks` is set. With
    /// `insert`, a paste at or past the end of V1 opens nothing. It then
    /// moves back as one group, so that its first V1 clip starts at that
    /// end, with Ripple On or off.
    /// With `cues` instead of `clips`: each cue goes on its own subtitle
    /// track when its destination is on, else on the first subtitle track
    /// whose destination is on, else on a new subtitle track. A pasted cue
    /// overwrites the cues it covers.
    #[serde(rename = "edit.paste")]
    EditPaste {
        #[serde(default)]
        clips: Option<Vec<TrackClip>>,
        /// Compound definitions used by `clips`, as `edit.copy` and `edit.cut`
        /// give them. Missing definitions are restored as removed from the Media tab.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        compounds: Vec<vidcut_project::model::NamedCompound>,
        #[serde(default)]
        cues: Option<Vec<vidcut_project::model::TrackCue>>,
        #[serde(default)]
        at: Option<TimeSpec>,
        #[serde(default)]
        insert: bool,
        /// With `insert` and no clip from V1: every unlocked track opens at
        /// `at` to make room, instead of an overwrite (Paste in the
        /// Transcription window).
        #[serde(default)]
        all_tracks: bool,
        /// On an audio track, put each clip on a layer above the clips
        /// that it covers, which stay whole (Layered Audio Editing).
        #[serde(default)]
        layered: bool,
        /// With `insert`: open each unlocked track that takes a pasted clip,
        /// or has Auto Select or Sync Lock on, at `at`, by the length of the
        /// clips (Paste Insert on the Edit page). Without `insert` or with
        /// `across`: with Auto Select off on a track, the clips of its kind go
        /// to the lowest track of that kind with Auto Select on, or to a new
        /// track.
        #[serde(default)]
        across: bool,
        /// Paste only this much of the clips, from their start (Paste over
        /// selected words in the Transcription window).
        #[serde(default)]
        duration: Option<TimeSpec>,
        /// Clear the timeline In and Out in the same step, as Paste in the
        /// Transcription window on the Edit page does.
        #[serde(default)]
        clear_marks: bool,
        /// The frame rate of the timeline they were copied from, as
        /// `edit.copy` gives it. At another rate than this timeline's, their
        /// frames are counted again by time. Default: this timeline's rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        /// Keep each clip on the track named in `clips` instead of moving it to
        /// an Auto Select track.
        #[serde(default)]
        exact_tracks: bool,
    },
    /// Add an effect to the inserts of the Mixer strip of an audio track or
    /// bus, with its usual values and its switch on. A strip has 6 inserts at
    /// most.
    #[serde(rename = "insert.add")]
    InsertAdd {
        /// The audio track (`A1`) or bus (`B1`).
        track: crate::TrackOrBusRef,
        /// The effect.
        effect: vidcut_project::model::InsertEffect,
        /// The catalog id or name of an audio plugin when `effect` is
        /// `plugin`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin: Option<String>,
        /// The format of the audio plugin (`vst3`, `au` or `clap`) to
        /// disambiguate or add an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<vidcut_project::model::PluginFormat>,
        /// Optional display name when adding an uninstalled plugin by id.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The number of the new insert, from 1. The inserts from there on
        /// move down by one. Left out, after the last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
    },
    /// Change an insert of an audio track or bus: its switch, its settings, or
    /// its effect.
    #[serde(rename = "insert.set")]
    InsertSet {
        /// The audio track (`A1`) or bus (`B1`).
        track: crate::TrackOrBusRef,
        /// The number of the insert, from 1.
        insert: usize,
        /// The switch. Off keeps the settings, and the sound passes as it
        /// is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<bool>,
        /// Replace the effect with this one, with its usual values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effect: Option<vidcut_project::model::InsertEffect>,
        /// The settings of a Noise Reduction insert: each field given
        /// replaces its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        noise_reduction: Option<NoiseReductionSet>,
        /// The settings of a Reverb insert: each field given replaces its
        /// own. A track of more than 2 channels takes no Reverb.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reverb: Option<ReverbSet>,
        /// The settings of an audio plugin insert: each field given
        /// replaces its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin: Option<Box<AudioPluginSet>>,
    },
    /// Remove an insert of an audio track or bus. The inserts after it move up
    /// by one.
    #[serde(rename = "insert.remove")]
    InsertRemove {
        /// The audio track (`A1`) or bus (`B1`).
        track: crate::TrackOrBusRef,
        /// The number of the insert, from 1.
        insert: usize,
    },
    /// Move an insert to another place on its strip, or to another strip of
    /// the same kind (track to track, or bus to bus), with its settings.
    #[serde(rename = "insert.move")]
    InsertMove {
        /// The audio track (`A1`) or bus (`B1`).
        track: crate::TrackOrBusRef,
        /// The number of the insert, from 1.
        insert: usize,
        /// The track (`A2`) or bus (`B2`) that it goes to. Must match the
        /// kind of `track`. Left out, its own strip.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_track: Option<crate::TrackOrBusRef>,
        /// The number that it takes there, from 1. Left out, after the
        /// last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<usize>,
        /// Keep the insert where it is, and put a copy at the new place.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        copy: bool,
    },
    /// Enable/disable video (D), mute, gain (dB, -100..30), pan, equalizer, Dialogue Leveler, compressor, Noise Reduction,
    /// Reverb, fades, name, Clip Color, Voice Isolation, Retime Process, Render Cache and Elastic Wave. The sound
    /// settings of a picture clip go to its linked sound clips.
    #[serde(rename = "clip.set")]
    ClipSet {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        muted: Option<bool>,
        /// The volume. A clip with volume keyframes gets it as a keyframe
        /// at `at`, also outside the clip (decision D82).
        #[serde(default)]
        gain_db: Option<f64>,
        /// Added to the volume, in dB (Increase and Decrease Audio Level).
        /// The volume stops at -100 and +30 dB. On a clip with volume
        /// keyframes, each keyframe goes up or down by it. A clip with no
        /// sound is left as it is. Not with `gain_db`.
        #[serde(default)]
        gain_by: Option<f64>,
        /// The pan, from -100 (all the way left) to 100 (all the way right).
        /// 0 is the middle. A value past an end is set to that end. A clip
        /// with pan keyframes gets it as a keyframe at `at`, also outside
        /// the clip.
        #[serde(default)]
        pan: Option<f64>,
        /// The switch of the pan. Off keeps the pan, and the sound plays as
        /// at 0. On brings the pan back.
        #[serde(default)]
        pan_on: Option<bool>,
        /// The equalizer: each field given replaces its own. A clip starts
        /// with none, and its sound plays as with the equalizer off. `{}`
        /// puts on a flat one. null makes it off again, with the usual bands.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        equalizer: Option<Option<EqualizerSet>>,
        /// The Dialogue Leveler: each field given replaces its own, and null
        /// takes it off with its settings. `{"on": true}` turns it on, and
        /// `{"on": false}` turns it off and keeps its settings.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        dialogue_leveler: Option<Option<DialogueLevelerSet>>,
        /// The compressor: each field given replaces its own, and null takes
        /// it off with its settings. `{}` puts on one with the usual values.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        compressor: Option<Option<CompressorSet>>,
        /// Noise Reduction: each field given replaces its own, and null takes
        /// it off with its settings. `{}` puts on one with the usual values.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        noise_reduction: Option<Option<NoiseReductionSet>>,
        /// The Reverb: each field given replaces its own, and null takes it
        /// off with its settings. `{}` puts on one with the usual values. A
        /// clip on a track of more than 2 channels takes no Reverb.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        reverb: Option<Option<ReverbSet>>,
        /// The fade in at the start of the sound: each field given replaces
        /// its own, and null takes it off. The fade in and the fade out
        /// together are not longer than the clip.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        fade_in: Option<Option<SoundFadeSet>>,
        /// The fade out at the end of the sound, as `fade_in`.
        #[serde(
            default,
            deserialize_with = "given",
            skip_serializing_if = "Option::is_none"
        )]
        fade_out: Option<Option<SoundFadeSet>>,
        /// Where `gain_db` or `pan` goes as a keyframe on clips with volume or
        /// pan keyframes: the playhead by default.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Empty string clears the name.
        #[serde(default)]
        name: Option<String>,
        /// Clip Color: orange, apricot, yellow, lime, olive, green, teal,
        /// navy, blue, purple, violet, pink, tan, beige, brown or
        /// chocolate. Empty string clears it, and the clip shows its
        /// media's color.
        #[serde(default)]
        color: Option<String>,
        /// Voice Isolation's Amount, from 0 to 100: that much of the voice
        /// the model hears in the sound, mixed with the rest of it. At 0 the
        /// sound equals the source, and the model does not run. Given alone,
        /// it also turns the switch on. A clip never given a switch or an
        /// Amount follows its track's. The model runs on this computer and
        /// is downloaded once, when `download` allows it.
        #[serde(default)]
        voice_isolation: Option<f64>,
        /// Voice Isolation's switch. Off keeps the Amount, and the clip stays
        /// off when its track has it on. On brings the Amount back. The first
        /// time on, the Amount is 100.
        #[serde(default)]
        voice_isolation_on: Option<bool>,
        /// Retime Process: how the clips make a frame that falls between two
        /// of their source frames, at a speed change or where their media's
        /// frame rate isn't the timeline's. `project` follows the Retime
        /// Process of the project settings.
        #[serde(default)]
        retime: Option<vidcut_project::model::ClipRetime>,
        /// Render Cache: `auto` follows the mode of the project, and `on`
        /// renders the clips in both modes. `off` keeps their slow media and
        /// AI Upscale out of both.
        #[serde(default)]
        render_cache: Option<vidcut_project::model::ClipCache>,
        /// Elastic Wave: how the sound plays the speed keyframes. `off`
        /// plays the sound at 100%. `voice` is for speech and singing, and
        /// `general_purpose` for music and effects: both keep the pitch.
        /// `varispeed` changes the pitch with the speed. A picture clip
        /// passes it to its linked sound clips.
        #[serde(default)]
        elastic_wave: Option<vidcut_project::model::ElasticWave>,
        /// Audio Channel: the channel of the file, counted from 1 over all
        /// its audio streams, that a sound clip of one channel plays. It also
        /// sets each sound clip of one channel of the same file that is
        /// linked with it.
        #[serde(default)]
        channel: Option<u32>,
        /// Download Voice Isolation's model, or the model of the Retime
        /// Process that the clips then use, if this computer doesn't have it
        /// yet, checked against its SHA-256. Without it, a missing Voice
        /// Isolation model is an error that says what would be downloaded;
        /// an export asks for the other.
        #[serde(default)]
        download: bool,
    },
    /// Paste Attributes (Alt+V): give `clips` the chosen `attributes` of a
    /// copied clip. `copied` is the clips as `edit.copy` returns them, and
    /// `from` is a clip of the timeline. Default: the GUI's clipboard. The
    /// first clip and the clips linked to it give the attributes: the sound
    /// attributes come from the one with sound. Each attribute takes the
    /// place of the clip's own, with its keyframes. The sound attributes go
    /// to the linked sound clips of a picture clip. A clip takes only what it
    /// can have: a clip with no sound takes no volume, and a clip with no
    /// source takes no speed.
    #[serde(rename = "clip.paste_attributes")]
    ClipPasteAttributes {
        clips: OneOrMany<ClipRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<ClipRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copied: Option<Vec<vidcut_project::model::TrackClip>>,
        /// The frame rate that `copied` counts its frames at, as `edit.copy`
        /// returns it. Default: the rate of the timeline.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fps: Option<Rational>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flags: Option<Vec<String>>,
        attributes: Vec<ClipAttribute>,
        /// Where the keyframes go in each clip. Default: `maintain`.
        #[serde(default)]
        keyframes: PasteKeyTiming,
        /// With `speed`: the length of each clip changes with its speed,
        /// and the clips after it move (Ripple Sequence). Without, each clip
        /// keeps its length.
        #[serde(default)]
        ripple: bool,
    },
    /// Remove Attributes: give the chosen `attributes` of `clips` their
    /// usual values, with no keyframes. The sound attributes of a picture
    /// clip are those of its linked sound clips.
    #[serde(rename = "clip.remove_attributes")]
    ClipRemoveAttributes {
        clips: OneOrMany<ClipRef>,
        attributes: Vec<ClipAttribute>,
        /// With `speed`: the length of each clip changes with its speed,
        /// and the clips after it move (Ripple Sequence). Without, each clip
        /// keeps its length.
        #[serde(default)]
        ripple: bool,
    },
    /// Link clips: they become one link group and act as one clip in an
    /// edit. A clip leaves the group that it was in. A group with one clip
    /// left ends. One undo step.
    #[serde(rename = "clip.link")]
    ClipLink { clips: OneOrMany<ClipRef> },
    /// Unlink clips: each leaves its link group and then acts alone. A
    /// group with one clip left ends. One undo step.
    #[serde(rename = "clip.unlink")]
    ClipUnlink { clips: OneOrMany<ClipRef> },
    /// Fade In to Playhead and Fade Out to Playhead: the fade in of each
    /// sound clip that `at` (default: the playhead) is inside ends at `at`,
    /// or its fade out starts there. A picture clip gives its linked sound
    /// clips, and the other clips are left out. A fade keeps its curve, and
    /// a new one is a straight line. One undo step.
    #[serde(rename = "clip.fade_to_playhead")]
    ClipFadeToPlayhead {
        clips: OneOrMany<ClipRef>,
        /// `in` or `out`.
        fade: FadeEnd,
        #[serde(default)]
        at: Option<TimeSpec>,
    },
    /// Batch Fades: fades and cross fades on the sound of `clips`. A picture
    /// clip gives its linked sound clips. An edit between two of the clips
    /// gets the `cross_fade`, centered on it, where both sides have the
    /// frames. Each other end of a clip gets the `fade_in` or `fade_out` that
    /// fits in the clip. Each part left out does nothing. One undo step.
    /// Returns the clips that got a fade (`faded`), the new transitions
    /// (`cross_faded`), and the ends and edits left as they were (`skipped`),
    /// with the reason.
    #[serde(rename = "clip.batch_fades")]
    ClipBatchFades {
        clips: OneOrMany<ClipRef>,
        #[serde(default)]
        fade_in: Option<BatchFade>,
        #[serde(default)]
        fade_out: Option<BatchFade>,
        #[serde(default)]
        cross_fade: Option<BatchCrossFade>,
    },
    /// Normalize Audio Levels: set the volume (`gain_db`) of `clips` so
    /// that their level reaches `target`. A picture clip gives its linked
    /// sound clips. Each clip is measured over the
    /// sound it plays, as the export mixes it, without its volume and its
    /// volume keyframes, mute, Voice Isolation and transitions, and without
    /// its track's mixer. The volume of a clip with volume keyframes is its
    /// highest keyframe, and every keyframe moves by the same dB (decision
    /// D83). The volume stops at -100 and +30 dB. One undo step; a dry run
    /// gives the volumes and changes nothing. Returns the `target`, the
    /// `peak_limit` (null without one), and each clip's `level` (null when
    /// silent), its volume before (`from_db`) and after (`gain_db`), `held`
    /// when the volume stopped at its own limit, and `limited` when the peak
    /// limit stopped it.
    #[serde(rename = "clip.normalize")]
    ClipNormalize {
        clips: OneOrMany<ClipRef>,
        /// What is measured and brought to `target`. Default: `youtube`.
        #[serde(default)]
        mode: NormalizeMode,
        /// The level to reach: LUFS with a loudness mode (-30 to 0), dBFS
        /// with `sample_peak` and dBTP with `true_peak` (-20 to 0). Default:
        /// the mode's. A mode with a fixed target takes only that value.
        #[serde(default)]
        target: Option<f64>,
        /// The highest true peak allowed, in dBTP (-20 to 0), for a mode
        /// that has a peak limit. The volume stops where the peaks reach it,
        /// even below `target`. Default: the mode's. A fixed limit takes only
        /// that value.
        #[serde(default)]
        peak_limit: Option<f64>,
        /// Set Level Relative: the clips count as one, so the loudest, with
        /// its volume, reaches `target`, and every volume changes by the
        /// same dB. Otherwise (Independent) each clip reaches `target`, and
        /// a silent clip keeps its volume.
        #[serde(default)]
        relative: bool,
    },
    /// Add an adjustment clip at `at` on `track` (or the lowest video track
    /// above what is there, or V1 when nothing is there). Returns its clip id.
    /// It takes effects, transform, crop, composite mode, composition and
    /// grade over the tracks below it.
    #[serde(rename = "adjustment.add")]
    AdjustmentAdd {
        /// Start time. Default: the playhead.
        #[serde(default)]
        at: Option<TimeSpec>,
        /// Length on the timeline. Default: 5 s.
        #[serde(default)]
        duration: Option<TimeSpec>,
        /// Video track id. Default: the lowest free video track above what is
        /// there, or V1.
        #[serde(default)]
        track: Option<String>,
        /// On V1 past its end, the clip goes at `at`, and the gap before it
        /// stays, as on the Edit page. Without it, Ripple On puts the clip at
        /// the end of V1.
        #[serde(default)]
        gap: bool,
    },
}

impl Area for EditCommand {
    fn method(&self) -> &'static str {
        match self {
            Self::CompoundOpen { .. } => "compound.open",
            Self::CompoundClose { .. } => "compound.close",
            Self::CompoundSet { .. } => "compound.set",
            Self::EditAppend { .. } => "edit.append",
            Self::EditSmartInsert { .. } => "edit.smart_insert",
            Self::EditInsert { .. } => "edit.insert",
            Self::EditFitToFill { .. } => "edit.fit_to_fill",
            Self::EditReplaceClip { .. } => "edit.replace_clip",
            Self::EditOverwrite { .. } => "edit.overwrite",
            Self::EditRippleOverwrite { .. } => "edit.ripple_overwrite",
            Self::EditPlaceOnTop { .. } => "edit.place_on_top",
            Self::EditCloseUp { .. } => "edit.close_up",
            Self::EditSourceOverwrite { .. } => "edit.source_overwrite",
            Self::EditSplit { .. } => "edit.split",
            Self::EditJoin { .. } => "edit.join",
            Self::EditDissolve { .. } => "edit.dissolve",
            Self::EditTransition { .. } => "edit.transition",
            Self::EditRemoveTransition { .. } => "edit.remove_transition",
            Self::EditDelete { .. } => "edit.delete",
            Self::EditDeleteRange { .. } => "edit.delete_range",
            Self::EditDeleteRanges { .. } => "edit.delete_ranges",
            Self::EditCloseGap { .. } => "edit.close_gap",
            Self::EditRippleGap { .. } => "edit.ripple_gap",
            Self::EditDeleteGaps {} => "edit.delete_gaps",
            Self::EditMove { .. } => "edit.move",
            Self::EditNudge { .. } => "edit.nudge",
            Self::EditReplace { .. } => "edit.replace",
            Self::EditRaise { .. } => "edit.raise",
            Self::EditFlattenLayers {} => "edit.flatten_layers",
            Self::EditTrim { .. } => "edit.trim",
            Self::EditRoll { .. } => "edit.roll",
            Self::EditSlip { .. } => "edit.slip",
            Self::TakeCreate { .. } => "take.create",
            Self::TakeAdd { .. } => "take.add",
            Self::TakeSelect { .. } => "take.select",
            Self::TakeRemove { .. } => "take.remove",
            Self::TakeSlip { .. } => "take.slip",
            Self::TakeRipple { .. } => "take.ripple",
            Self::TakeFinalize { .. } => "take.finalize",
            Self::EditCompound { .. } => "edit.compound",
            Self::EditCompoundRange { .. } => "edit.compound_range",
            Self::EditDecompose { .. } => "edit.decompose",
            Self::EditSlide { .. } => "edit.slide",
            Self::EditRippleDeleteSilence { .. } => "edit.ripple_delete_silence",
            Self::EditRippleDeleteWords { .. } => "edit.ripple_delete_words",
            Self::EditDetectSceneCuts { .. } => "edit.detect_scene_cuts",
            Self::EditAudioRoll { .. } => "edit.audio_roll",
            Self::EditResync { .. } => "edit.resync",
            Self::EditTrimToPlayhead { .. } => "edit.trim_to_playhead",
            Self::EditRollToPlayhead { .. } => "edit.roll_to_playhead",
            Self::EditChangeDuration { .. } => "edit.change_duration",
            Self::EditChangeSpeed { .. } => "edit.change_speed",
            Self::EditRateStretch { .. } => "edit.rate_stretch",
            Self::SpeedSet { .. } => "speed.set",
            Self::SpeedFreeze { .. } => "speed.freeze",
            Self::SpeedReverse { .. } => "speed.reverse",
            Self::SpeedEase { .. } => "speed.ease",
            Self::SpeedMove { .. } => "speed.move",
            Self::SpeedClear { .. } => "speed.clear",
            Self::EditCopy { .. } => "edit.copy",
            Self::EditCopyRanges { .. } => "edit.copy_ranges",
            Self::EditCut { .. } => "edit.cut",
            Self::EditPaste { .. } => "edit.paste",
            Self::InsertAdd { .. } => "insert.add",
            Self::InsertSet { .. } => "insert.set",
            Self::InsertRemove { .. } => "insert.remove",
            Self::InsertMove { .. } => "insert.move",
            Self::ClipSet { .. } => "clip.set",
            Self::ClipPasteAttributes { .. } => "clip.paste_attributes",
            Self::ClipRemoveAttributes { .. } => "clip.remove_attributes",
            Self::ClipLink { .. } => "clip.link",
            Self::ClipUnlink { .. } => "clip.unlink",
            Self::ClipFadeToPlayhead { .. } => "clip.fade_to_playhead",
            Self::ClipBatchFades { .. } => "clip.batch_fades",
            Self::ClipNormalize { .. } => "clip.normalize",
            Self::AdjustmentAdd { .. } => "adjustment.add",
        }
    }

    fn reads(&self) -> bool {
        matches!(self, Self::EditCopy { .. } | Self::EditCopyRanges { .. })
    }

    fn clip_ids(&self, out: &mut Vec<ClipId>) {
        match self {
            Self::CompoundOpen { clip, .. }
            | Self::CompoundSet { clip, .. }
            | Self::EditResync { clip, .. } => {
                if let Some(clip) = clip {
                    push_clip_ref(clip, out);
                }
            }
            Self::EditReplace { clip, onto } => {
                push_clip_ref(clip, out);
                push_clip_ref(onto, out);
            }
            Self::EditRaise { clip, .. }
            | Self::EditRoll { clip, .. }
            | Self::EditSlip { clip, .. }
            | Self::TakeCreate { clip }
            | Self::TakeAdd { clip, .. }
            | Self::TakeSelect { clip, .. }
            | Self::TakeRemove { clip, .. }
            | Self::TakeSlip { clip, .. }
            | Self::TakeRipple { clip, .. }
            | Self::TakeFinalize { clip }
            | Self::EditAudioRoll { clip, .. }
            | Self::EditRateStretch { clip, .. } => push_clip_ref(clip, out),
            Self::EditTrim { clip, with, .. } => {
                push_clip_ref(clip, out);
                for edge in with {
                    push_clip_ref(&edge.clip, out);
                }
            }
            Self::EditSplit { clips, .. }
            | Self::EditJoin { clips, .. }
            | Self::EditDissolve { clips, .. }
            | Self::EditTrimToPlayhead { clips, .. }
            | Self::EditRollToPlayhead { clips, .. } => push_clip_refs(clips, out),
            Self::EditDelete { clips, .. }
            | Self::EditMove { clips, .. }
            | Self::EditNudge { clips, .. }
            | Self::EditCompound { clips, .. }
            | Self::EditDecompose { clips }
            | Self::EditSlide { clips, .. }
            | Self::EditDetectSceneCuts { clips, .. }
            | Self::EditChangeDuration { clips, .. }
            | Self::EditChangeSpeed { clips, .. }
            | Self::SpeedSet { clips, .. }
            | Self::SpeedFreeze { clips, .. }
            | Self::SpeedReverse { clips, .. }
            | Self::SpeedEase { clips, .. }
            | Self::SpeedMove { clips, .. }
            | Self::SpeedClear { clips }
            | Self::ClipSet { clips, .. }
            | Self::ClipRemoveAttributes { clips, .. }
            | Self::ClipLink { clips }
            | Self::ClipUnlink { clips }
            | Self::ClipFadeToPlayhead { clips, .. }
            | Self::ClipBatchFades { clips, .. }
            | Self::ClipNormalize { clips, .. } => push_clip_refs(clips.iter(), out),
            Self::EditRippleDeleteSilence { clips, parts, .. } => {
                push_clip_refs(clips.iter(), out);
                if let Some(parts) = parts {
                    for part in parts {
                        push_clip_ref(&part.clip, out);
                    }
                }
            }
            Self::EditCopy { clips, .. } | Self::EditCut { clips, .. } => {
                if let Some(clips) = clips {
                    push_clip_refs(clips.iter(), out);
                }
            }
            Self::EditPaste {
                clips: Some(clips), ..
            } => out.extend(clips.iter().map(|tc| tc.clip.id)),
            Self::ClipPasteAttributes {
                clips,
                from,
                copied,
                ..
            } => {
                push_clip_refs(clips.iter(), out);
                if let Some(from) = from {
                    push_clip_ref(from, out);
                }
                if let Some(copied) = copied {
                    out.extend(copied.iter().map(|tc| tc.clip.id));
                }
            }
            _ => {}
        }
    }
}
