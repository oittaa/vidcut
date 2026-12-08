# Project model

- A project is one `Project` value in vidcut-core: settings, its media, bins and timelines. Large collections use `Shared` and `SharedVec` for copy-on-write sharing. A timeline holds tracks of clips, subtitle tracks of cues, marks and markers.
- It is saved as one `.vidcut` SQLite file. Only the editor changes it ([requests](requests.md)).
- This page tells about the types, time, ids, the file, OpenTimelineIO and the preferences.

```mermaid
classDiagram
  class Project {
    rev: u64
    edited
    next_id: NextIds
    bins: Vec~String~
    tape_marks, speakers
  }
  class Settings {
    fps: Rational
    width, height
    sample_rate, channels
    drop_frame
    ripple_on
    auto_format, use_proxies, render_cache
    fillers, timeline_colors, output_colors
    scaling, retime, upscaler
  }
  class Timeline {
    id, name, bin
    start_tc
    own: TimelineSettings
    buses: Bus
    vcas: Vca
  }
  class Compound {
    id, name, bin, removed
    sequence_id, fps, drop_frame
    start_tc, frames
  }
  class Media {
    id
    path, name, bin, color, camera
    size, mtime_ns, fingerprint
    info: MediaInfo
    color_space, alpha_mode, upscale, left_out
    sequence, still_secs, subtitles, words
    subclip, markers
  }
  class Proxy {
    file, codec
    source_size, source_mtime_ns
  }
  class Track {
    id, name
    kind: Video or Audio
    locked, muted, solo, volume_db
    video_enabled, voice_isolation, dialogue_leveler, duck
    inserts, effects_in
    equalizer, pan, pan_on, render_cache
    format, outputs, vca
    layers
  }
  class Clip {
    id, name, color
    media, adjustment
    start, duration, source_in
    video, enabled, retime, render_cache
    link
  }
  class ClipAudio {
    stream, channels
    gain_db, muted, pan, equalizer, dialogue_leveler, compressor, noise_reduction, reverb, voice_isolation
    fade_in, fade_out
  }
  class Keyframe {
    frame, value
    in_handle, out_handle
  }
  class Transition {
    id
    from, to
    before, after
  }
  class Marker {
    id
    at, duration
    name, color, note
  }
  class Marks {
    mark_in
    mark_out
    audio
  }
  class Kept {
    OTIO JSON as read
  }
  class SubtitleTrack {
    id
    name, language
    shown, locked
    style
  }
  class Cue {
    id
    start, duration
    text, place
    words, speaker, color
  }
  class Title {
    kind, align
    text, style
    position
  }
  class Picture {
    position, zoom, rotation
    anchor, flips, crop
  }
  class Generator {
    SolidColor color
    Carried reference
  }
  Project *-- Settings : settings
  Project *-- "*" Media : media
  Project *-- "*" Timeline : timelines
  Project *-- "*" Compound : compounds
  Compound *-- "*" Track : tracks
  Compound *-- "*" Marker : markers
  Compound *-- Marks : marks
  Compound *-- "0..1" Kept : kept_otio
  Timeline *-- "*" Track : tracks
  Timeline *-- "*" Marker : markers
  Timeline *-- "*" SubtitleTrack : subtitles
  SubtitleTrack *-- "*" Cue : cues
  Timeline *-- Marks : marks
  Media *-- Marks : source marks
  Media *-- "0..1" Proxy : proxy
  Track *-- "*" Clip : clips
  Track *-- "*" Transition : transitions
  Clip *-- "0..1" ClipAudio : audio
  ClipAudio *-- "*" Keyframe : gain_keys, pan_keys
  Clip *-- "0..1" Title : title
  Clip *-- "0..1" Picture : picture
  Clip ..> Media : media id
  Clip ..> Compound : compound id
  Clip *-- "0..1" Generator : generator
  Generator *-- "0..1" Kept : reference
  Clip *-- Kept : effects, speed
  Transition *-- Kept : otio
```

## The project

- `Project` holds `rev`, one more for each change, and `edited`: when.
- `media` is the pool, in pool order. `bins` are slash-separated paths, and each `Media` names its `bin` (spec §3).
- `media` also keeps the items that `media.remove` took out while clips or compound clips use them (`Media::removed`, with no `bin`).
  - `Project::pool_media` and `Project::pooled` give only the pool. The pool, the requests that name media, and the lists of the GUI use them.
  - `Project::media` finds each item. The code that plays, draws or writes clips uses it.
  - The plans play the clips of removed media with no sound. Their picture is `Generated::Offline`, with only their opacity and composite mode.
  - `render::flatten` makes them so in a copy of the project.
  - `drop_unused_removed` runs after each change (`Editor::apply`, `history.revert`). It deletes each removed item that no clip and no compound clip uses (`Project::is_used`).
  - `add_media` puts each removed item of the same file back in the pool, with its id, its subclips too (`bring_back`).
    - It does so only when the project stays valid with the file as it is now. Else the file comes in as a new item, and the clips stay offline.
    - Why: a file can change at the same path, and the clips can then need frames that it no longer has.
  - `join_pool` puts a removed item of the same file back in the pool, with its id.
  - A remove of an item also removes its clip mattes (`remove_media`).
  - `drop_unused_removed` keeps a removed item while `Project::clip_mattes_kept` finds a matte of it. Thus `Matte::of` always names an item.
- `Media::matte` marks a matte. `Matte::of` names the pool item of a clip matte (spec §3).
  - `Project::clip_mattes` gives the clip mattes of an item in the pool. `PoolView::media` leaves them out, and the List view puts them under their item.
  - `PoolFiles` and `add_media` take an item for a file only when its `matte` is the same. Thus one file can be a clip, a clip matte and a timeline matte.
  - `join_pool` gives `of` the new id of the item. An item that does not come in leaves a timeline matte.
- `tracks` are the video tracks, then the audio tracks. A video track holds pictures, and an audio track holds sound.
- A clip on a video track carries its picture only. A clip on an audio track carries its sound in its `ClipAudio`. `validate` refuses sound on a video track.
- A picture clip and its sound clips have one link group (`Clip::link`). A J/L cut is a sound clip that starts or ends apart from its picture.
- Only an audio track has sound settings. `ops::tracks::set_track` refuses them on a video track.
- An audio track has a `TrackFormat`: its channels and their order. It plays the first channels of each clip, as many as it has (spec §6).
- `ClipAudio::channels` holds the channels of the stream that the clip holds. Empty means all of them.
  - `MediaInfo::sound_tracks` gives the sound tracks of a file. An edit puts one sound clip for each of them (`linked::with_sound`).
    - `AudioInfo::tracks` (`StreamTracks`) tells the sound tracks of a stream: one track, a Mono track for each channel, one 5.1 track or one 5.1 Film track.
    - The probe sets it (`sound_header::Header`). The codec, the channel layout and the header of the file decide.
      - A stream of 3 or 4 channels is one Adaptive track only when its header names a layout. This is a WAV EXTENSIBLE header, or a layout tag in the `chan` atom of a MOV.
      - Why not the channel layout of FFmpeg: it is the same for a WAVE_FORMAT_PCM header and for an EXTENSIBLE one with no mask.
      - It is also the same for a `chan` atom with a layout tag and one with a bitmap.
      - The major brand of the file tells a MOV file from an MP4 file. FFmpeg reads both with one demuxer.
    - A 5.1 Film track holds the channels of the stream in the order L, C, R, Ls, Rs and LFE (`ClipAudio::channels`). Why: the decoder gives AC-3 in the order L, R, C, LFE, Ls and Rs.
  - `ops::ensure_sound_track` gives a new audio track the type of its sound track. A new A1 is Stereo.
  - Why: a new timeline has only V1, and the first sound makes A1. A new timeline in Resolve starts with a Stereo A1 (spec §6).
  - `MediaInfo::embedded` and `MediaInfo::of_embedded` count the channels of a file from 1, over all its streams (Audio Channel).
- `tape_marks` holds the In and Out of the source tape.
- `MediaInfo` keeps what the probe found: streams, duration, start timecode. `media_tags::read` parses moov/meta (`mdta`) and WAV `iXML` into `MediaTags` and `MediaDetails`.

Timelines (spec §3):

- `timelines` holds the timelines in the order they were made. Each `Timeline` has an `id` (`t<N>`, never reused), a `name`, a `bin` and a `start_tc`.
- `recent` lists the ids, the last opened first. Its first id is the open timeline. The Timeline Selection menu shows `ops::timelines::RECENT_SHOWN` of them.
- In memory, the open timeline is checked out: its `tracks`, `marks`, `markers` and `subtitles` are the fields of `Project` with these names. Its entry in `timelines` has empty lists.
  - Why: the code that edits, plays and exports a timeline reads these fields. It does not change for many timelines.
  - `Project::check_in` puts them back into the entry, and `Project::check_out` takes them out. `Project::open_timeline` does both.
  - `Project::compounds` holds canonical compound clip definitions (`Compound`). `Compound::removed` keeps a removed item while clips still use it (`drop_unused_removed`).
  - `Project::clip_name` gives the name that a clip shows: its own `name`, else the name of its `Compound`, else the name of its media. A multicam clip adds the name of the angle.
    - Why: a rename of the compound clip then shows on each clip that has no name of its own.
  - `Project::compound_path` holds open compound clips (`OpenCompound`, outermost first) with their `CompoundTarget`.
    - Each `OpenCompound` refers by id to a `Compound` in `Project::compounds`.
    - While one is open, `Project::checked_out_compound` names it. `Project::format` uses its `fps` and `drop_frame`, and `Project::start_tc` gives `Compound::start_tc`.
  - `Project::checked_out_timeline` and `Project::sheet_key` name what is checked out. Exports while open export that compound clip with no `project` metadata, and `steps::since` reads `sheets_of` including open compounds.
  - The file and the history hold each timeline and compound with its contents (`Project::whole_timeline`, `Project::sheets`, `Project::take_sheets`). Thus a diff names the sheet that changed.
  - `Sheet::end` and `Project::end` give the end of a timeline: the latest clip, trailing transition or subtitle cue (`subtitles_end`).
- `TimelineSettings` (`own`) gives a timeline its own frame rate, size, drop-frame, color space and `Scaling`. Without it, the timeline uses the project's.
- `Timeline::buses` holds the buses of a timeline (`Bus`): a number, a name, a `TrackFormat`, a fader, a mute, `Bus::outputs` and `Bus::sends`.
  - Each `BusSend` holds `buses` (one or more target bus ids), level, pan, `pre` and `mute`. `BusSend::label` joins bus names with ` + `, and `BusSend::strip_label` prefixes shared sends with `+ `.
  - `ops::buses::send_count` sums the target bus count across sends against `SENDS_MOST`. `ops::buses::order` checks cycles across outputs, sends and bus sidechains.
  - Without them, the timeline has one bus: `Bus::first`, a stereo Bus 1. `Project::buses_mut` writes that bus into the timeline before the first change.
  - The id of a bus is its number (`Bus::id`, `B3` for bus 3). `Bus::position` finds a bus in the list by its id.
  - A new bus takes the lowest free number (`ops::buses::free_number`) and goes to the end of the list. `ops::buses::remove` changes no number.
  - `ops::buses::problem` refuses two buses of one number, and a list whose first bus is not `B1`.
  - `Track::outputs` names the buses of an audio track. A video track keeps `B1`.
  - `ops::buses::problem` refuses an output to a missing bus, a repeated output, more than `OUTPUTS_MOST` outputs and a loop (`ops::buses::order`).
  - It also refuses an adaptive bus, more than `BUSES_MOST` buses and more than `BUS_CHANNELS_MOST` channels.
  - While a compound clip is open, `Project::buses` gives the default bus, and `Project::buses_mut` refuses.
- `Timeline::vcas` holds the VCAs of a timeline (`Vca`): a number, a fader, a mute, a solo, `Vca::vca`, `Vca::automation` and `Vca::automation_armed`.
  - The id of a VCA is its number (`Vca::id`, `VCA2` for VCA 2). The numbers go from 1 to `VCAS_MOST`, and the list is in their order.
  - `Track::vca` and `Bus::vca` name the VCA of an audio track and of a bus. `Vca::vca` names the VCA of a VCA.
  - `ops::vcas::assign` makes a VCA when it gets its first member. A VCA with no members stays.
  - A strip taken off a VCA gets the sum of its faders as its own fader. Thus its level does not change.
  - `ops::vcas::problem` refuses duplicate numbers, out-of-range faders, self-assignment and loops. It also refuses pan points on a VCA.
  - It also refuses a bus on a missing VCA. `validate::violations` refuses a track on a missing VCA.
  - `VcaLevel::of` and `VcaLevel::of_at` add up the chain of VCAs above a strip: static or automated faders, mute and solo.
  - `Project::fader_db`, `Project::fader_db_at`, `Project::bus_db` and `Project::bus_db_at` add the `VcaLevel` of a strip. The render and the meters use them.
  - `Project::followed_vca` gives the automation of a VCA while `Timeline::automation` is on, and no points while it is off. `ops::automation` accepts VCA ids for `VCA_PARAMS`.
  - `Track::in_mix` takes the `VcaLevel` of the track. Thus the mute and the solo of a VCA act as the mute and the solo of each member.
  - While a compound clip is open, `Project::vcas` is empty, and `Project::vcas_mut` refuses. A track inside a compound clip has no VCA.
  - An OTIO file carries the VCAs in the `vidcut` metadata of its timeline, and `Track::vca` in the metadata of each track.
- `Track::inserts` and `Bus::inserts` hold the effects on the Mixer strip (`Insert`), in the order that they run.
  - An `Insert` is Noise Reduction, the Reverb, or an `AudioPlugin` (`PluginFormat`: VST3, AU or CLAP). Its own `on` is its switch.
  - `ops::inserts` adds, changes, removes and moves them on tracks and buses. It refuses more than `INSERTS_MOST` and a Reverb above `MOST_CHANNELS` channels.
  - `ops::inserts::moved` refuses moving or copying an insert between a track and a bus.
  - `ClipAudio::plugins` holds the audio plugins on a clip (`AudioPlugin`). `ops::plugins` adds, changes, resets, removes and moves them, up to `CLIP_PLUGINS_MOST`.
  - `PluginCatalog` caches scanned plugin metadata and failed plugins in `audio-plugins.json`. `AudioPluginPrefs` keeps format switches, extra folders, disabled ids and category overrides.
  - `Track::effects_in` and `Bus::effects_in` off keep the inserts, and the plan leaves them out.
  - `EffectsOrder` sets the order of inserts, Dynamics and equalizer on a track or bus (`Track::effects_order`, `Bus::effects_order`).
  - `Track::trim_db` (`validate::TRIM_DB`) and `Track::polarity` hold input Trim gain and polarity inversion from Path Settings.
  - An OTIO file carries track inserts, `effects_in`, `effects_order`, `trim_db`, `polarity` and clip `audio_plugins` in vidcut metadata.
- `Track::automation` holds the automation of an audio track (`Automation`): a list of points (`Point`) for each `Param`.
  - A point has a timeline frame and a value. Each list is in the order of the frames, with one point on a frame at most.
  - `Automation::at` gives the value at a frame, by the `Ramp` of its `Param`. The mute steps, and the pan goes in a straight line.
  - The fader goes in a straight line on the scale of the Mixer fader (`fader_px`), and then back to dB (`fader_db`).
  - Before the first point, a control has the value of the first point. After the last point, it has the value of the last.
  - `ops::automation` adds, changes, moves and removes points. A point moves only between its neighbors.
  - `ops::automation::trim` adds an amount to the points in a range (`trimmed`).
    - Points at the start and at the end of the range keep the values of the line there. Points one frame inside them take the change.
    - A point on an edge keeps its value. A range needs a frame between its edges. The mute refuses.
  - `ops::automation::erase` removes the points of a range, also the points on its edges.
  - `ops::automation::close` removes them and moves the later points back by the length of the range.
  - `ops::automation::Lift` is the change of `by` or `travel`. `ops::automation::traveled` moves a value a share of the height of its scale: the fader on its fader law.
  - `ops::automation::nudged` gives the result of a nudge of one frame at a time, in one pass over the points.
    - A point that the range gets to, or that a moving point lands on, moves too.
    - The nudge stops at frame 0. A nudge past the last frame is an error.
  - `ops::automation::draw` puts the drawn points in the place of the points from the first to the last drawn frame (`with_drawn`). Of two points on one frame, the later one stays.
  - `ops::automation::copy` gives a `CopiedLine`: a `CopiedControl` for each control, with frames from the start of the copy.
    - A copy of a range holds each control with points, with the values of the line at its edges. A copy of points holds their control only.
  - `ops::automation::cut` copies, then removes as `erase` does. `ops::automation::paste` writes one control of a `CopiedLine` over its frames, with a point one frame before it and one frame after it.
  - `ops::automation::shifted` moves points by a number of frames. `shift_range` gives the shifts that keep them between the points that do not move.
  - The GUI keeps the Pencil, the range, the selected points, the row that was clicked last and the drag in `AutomationView`.
    - A drag of a selected point moves all selected points of the row (`Workspace::move_group`). With all points selected, a drag on the line moves the whole line (`Workspace::trim_line`).
    - With Shift, `travel_by` moves the value under the pointer in steps of 0.1. It gives the travel of that value, and all the points move by it.
    - On the Audio page, `Workspace::select_automation`, `nudge_automation`, `copy_automation` and `paste_automation` take Select All, the nudge keys, Copy, Cut and Paste.
    - `paste_automation` pastes on the target track (`Workspace::target`) when it is an audio track, else on the track of the copy.
    - It writes the control that the row of that track shows. `Snapshot::automation_clipboard` tells the controls of the copy, and a paste of a missing one sends nothing.
    - With a range, `nudge_automation` sends `automation.nudge`. It moves the range and selects its points as `nudged` gives them.
    - Delete sends `automation.remove` with `ripple` for a range. Backspace and Erase send it without.
    - A drag in the upper half of a row selects a range (`Workspace::automation_pointer`). A drag from a clip edge, a fade or the clip volume line does not.
    - A drag on the line in the range trims it. The preview and the request use `trimmed`.
    - The Pencil puts a point on the frame under the pointer at each move of the pointer. On one frame, the last point stays. The preview uses `with_drawn`.
  - `Timeline::automation` is the Automation button of the timeline. `Project::followed` gives the points of a track while the button is on, and no points while it is off.
  - The render, the mix and the meters read the points through `Project::followed`.
  - `ops::automation::button` sets the button. Off, each control with points keeps its value at a frame, as Hold of Clear Track Automation does. The points stay.
  - While the button is off, `automation.add`, `automation.set` and `automation.remove` refuse. `automation.clear` works, and Hold keeps the values that the controls have.
  - With mute points, `Project::in_mix` leaves out `Track::muted` (`Project::held_muted`). The tracks of a compound clip take the mute of their host by the same rule.
  - With fader points, `Project::fader_silent` takes only the VCA. `Project::fader_db_at` and `Project::audible_at` give the fader and the mute at a frame, for the meters.
  - `Automation::problem` refuses points out of order and values out of range. `validate::violations` uses it.
  - While a compound clip is open, the edits of `ops::automation` refuse.
  - An OTIO file carries `Track::automation` and `Track::automation_armed` in the metadata of the track, and `Timeline::automation` in the metadata of the timeline.
- `Timeline::offline_ref` holds the optional `OfflineRef` (media id, frame offset and offset lock) of a timeline.
  - `Project::offline_ref_frame` aligns the linked clip by start timecode (or frame 0 without timecode) and adds `OfflineRef::offset`.
  - `timeline.set` links, unlinks, offsets and locks it, refusing offset changes while `OfflineRef::offset_locked` is on.
  - An OTIO export writes `offline_ref` in timeline metadata and includes the clip in `otio::used_media`. Import resolves `ImportedOfflineRef` back onto the timeline.
  - An OTIO export of a range writes `Automation::cut`. It keeps the points in the range and moves them by its start.
    - An edge with points past it gets a point with the value there.
  - `render::sound_alone` clears the automation, as it clears the other controls of the track.
  - `Settings::automation_follows_edit` is Automation Follows Edit, a setting of the project. While it is on, the points go with the clips of their track.
    - `mutate` takes a `Before` of the tracks, and `ops::automation::follow` compares the audio clips after the edit.
    - It acts for each edit on each page while the Automation button is on.
    - A track that is added or removed changes the numbers of the tracks after it. `follow` pairs the old and the new audio tracks in their order, by their points and their clips.
    - A new clip comes from the old clip with the same id. A clip with a new id comes from an old clip whose frames of the source hold it. Each part of a split clip does.
      - A clip with frames that the part with the old id still has is no part. A second clip of the same media is an example.
    - A clip or a part moves when its place or its track changes, and its source frames and its speed stay. A trim, a slip and a change of speed move no points.
    - Parts that move by the same count of frames to the same track, with no other clip between them, move as one. The points over the gaps between them go along.
    - A moved clip takes the points of its range to its new place, also on another track. Points at its first and its last frame keep the values of the line there.
    - The points under the old and the new place of a moved clip go.
    - Points one frame before and one frame after the new place keep the old line of the track that the clip goes to.
      - A frame in the old place of a moved clip gets no such point. A point already on the frame stays.
    - A clip that goes to another track leaves a step on its old track.
      - A point one frame before its old place keeps the old line. Points at the start and the end of the old place get the old value at its end.
    - On its own track, a clip leaves the part of its old place that its new place does not cover.
      - With a gap after that part, the part acts as the old place of a clip that goes to another track.
      - With a clip after the part and a gap or the timeline start before it, the part is flat at the old value before it.
      - Between two clips, the part gets no point.
    - A ripple: clips that move back on their track by the length of the clips and parts removed before them.
      - They take only their points, with no points at their edges and no points one frame outside them.
      - A point at the start of the removed part gets the old value at its end, unless a moved point is there. A point one frame before the next point keeps that value.
    - A point is on a frame. So a step at an edge is a ramp over one frame.
    - The points over a deleted clip go, also when a gap stays. So do the points over a removed part between two parts of a clip.
      - A clip that holds the same place, as a compound clip, keeps them.
    - A point on the cut between two clips goes with the clip that starts there. The points over other gaps stay.
    - `edit.copy` puts `ops::automation::of_clip` in each `TrackClip`. After `edit.paste` and its ripple, `ops::automation::pasted` puts it under each new clip, while the Automation button is on.
  - `ops::recording::record` writes a pass of automation recording (`automation.record`). A pass holds the moves of the controls (`Move`): their points and their release.
    - `Settings` holds the Mode (`RecordMode`), the `Touch`, the `OnStop` and the Enables. `Track::automation_armed` is the arm button.
    - `recording::latched` tells whether a control records, and whether it latches. It refuses a control with its Enable off, and a track that is not armed while Touch is off.
    - In Latch, the moves of a control become one run, from the first move to the stop. Between two moves, the last value holds.
    - In Snap, each move is a run to its release, then a glide to the old line. The runs write one after the other.
    - A run without a release ends with On Stop. A run writes over the points from its first frame to its end. A point one frame before it keeps the old line.
    - `Pass::trims` is true for the fader and the pan in Trim. Then a run is a trim curve.
      - The old line plus the trim gives a value on each frame of the run.
      - `fitted` keeps the old frames and the fewest points that follow these values on the scale of the ramp.
    - The glide is the Glide Time in frames (`glide_frames`), one frame at least. `Env::automation_glide_ms` reads the preference.
    - The GUI keeps the pass in `Recorder`. `Workspace::follow_pass` sends it at the stop, without the moves of controls that `latched` refuses.
    - During the pass, `follow_pass` plays the fader and the mute through `mixer.preview`.
    - A pass belongs to the project, the timeline and the open compound clips where its first move was. When they change, `follow_pass` drops the moves.
    - `recording::written` gives the line of the pass at the playhead. The Mixer and the row of the track show it in red.
  - `Project::fps`, `width`, `height`, `start_tc` and `counts_drop_frame` give the values of the open timeline. `Settings` holds the project's own values.
  - `Project::flat_settings` gives `Settings` with the format of the open timeline. The export, the render cache and ducking use it.
- A timeline in the project locks the project's frame rate and drop-frame (`project_set`). A timeline with its own settings changes them only while it has no clips (`ops::timelines::set`).
  - Its markers, cues and In/Out marks then keep their time (`ops::conform`).
- `ops::timelines` holds the requests: `new`, `open`, `rename`, `duplicate`, `delete` and `set`, and `list`.
  - `duplicate` gives the copy new ids for its clips, transitions, markers and cues.
  - `delete` opens the timeline made before the deleted one, else the one after. A project can have no timeline.
  - An edit into a project with no timeline makes one first (`Editor::apply`).
    - `Project::keep_sheet` makes "Timeline 1" from the open tracks.
    - `need_timeline` applies the rule after the request, and after each command of a batch. Thus a batch gives the same result as its commands one by one.
- A pool item counts at the project's rate: a sound file and a still count `Settings::fps` (`Media::rate`). A compound clip keeps its own `Compound::fps` and `Compound::drop_frame`.
- `ops::conform` converts clips by time from one frame rate to another. `render::expanded`, `ops::compound::unnest` and `edit.paste` use it, and `edit.copy` returns the rate of its clips.
- Synced groups and the Sync Clips window count frames at the project's rate.
  - The Sync Bin, `multicam.pick` and Source Overwrite line up the files on the frame grid of the project (`ops::synced_at`).
  - `multicam::timeline_frames` converts a frame of a group to the open timeline's rate by time, for the strips of the rows.
- Source Tape (`render::tape`) and Multi Source (`multicam::source_grid`, `render::camera_tape`) count frames at the open timeline's rate. The source viewer of one clip (`render::clip_tape`) counts frames at the clip's own rate.

Volume and Pan keyframes ([spec D81](../spec/audio.md#decisions)):

- `ClipAudio::gain_keys` holds the volume keyframes, and `ClipAudio::pan_keys` holds the pan keyframes, in order on whole source frames.
- On a clip with a speed, they are on its retimed source.
- With volume keyframes, the volume is their curve (`keyframes::value_at`), and `gain_db` is not heard.
- With pan keyframes and `pan_on`, the pan is their curve (`ClipAudio::pan_at`), and `pan` is not heard.
- `keyframes::reshape` makes each change. It keeps the order, one keyframe on a frame, and the ease of each keyframe.
- A `Keyframe` can hold a `KeyStep` for the segment after it. It can also hold a `KeyRepeat`: `loop`, `ping_pong` or `relative` on the first keyframe of a repeat, and `end` on its last.
  - `keyframes::value_at` and `keyframes::value_mapped` play them for each kind of value.
  - Why marks on the keyframes: they move with their keyframes, and each list of keyframes takes them.
  - `keyframes::step_keys` and `keyframes::repeat_keys` set them. `ops::keyframes::shape` finds the lists of each kind of value.
  - `ops::keyframes::takes_shape` names the values that take no step and no repeat.
  - Each edit that removes or moves keyframes calls `keyframes::keep_repeats`. It keeps each repeat whose two ends are still there, in order, and apart from an earlier repeat.
    - Why: a mark without its partner, or two repeats that overlap, would play a span that no request set.
  - `keyframes::hold` gives the held keyframe no repeat mark. Thus a freeze keeps the span of a repeat.
- `ops::keyframes` holds the requests. `ops::change_speed` moves the keyframes with `keyframes::retimed`.

Clip fades ([spec §9](../spec/audio.md#9-audio-pp-642-649650-743744-771-773-778779)):

- `ClipAudio::fade_in` and `ClipAudio::fade_out` hold a `SoundFade`: `frames`, `x_level` and `x_point`. A clip with no fade leaves them out.
- The module `fades` holds the ranges (`X_LEVEL`, `X_POINT`), the Batch Fades shapes (`SHAPES`) and the curve (`SoundFade::along`).
- `ClipAudio::fade_lengths` gives the lengths that play. The fade in comes first, and the fade out takes what is left of the clip.
- `fades::fitted` refuses two fades that are longer than the clip together. `clip.set`, `ops::fades::to_playhead` and `ops::fades::batch` call it.
- `ClipAudio::cut` clears the fade at each cut end. `split_at` and `cut_to` use it. `joined` refuses a fade at the meeting point.
- `ops::fades::batch` puts the cross fades of Batch Fades with `transition::batch_cross_fade`. It returns `Batched`, with the ends that it kept (`Skipped`).

Speeds ([spec D48](../spec/editing.md#decisions)):

- `Speed` holds the `sections` of a clip's speed, and `skip`.
- A `Section` starts at a frame of the clip's retimed source (`at`), at a source position (`from`). It has one `speed`.
  - Its `ease` holds the handles of the speed keyframe at its start, in frames before and after it.
- `Pace::position` gives the source position on the curve. `Pace::bend` gives the handles that an ease uses, kept inside the sections.
  - `ops::speed` and the OTIO import stop a new ease at the clip's edges. `Pace::bend` stops it at the speed keyframes, at each render and export.
- With speed keyframes, each frame shows `source_frame` of the curve, also backward. A clip with one backward speed shows the bottom of each stretch.
  - `source_frame` rounds down with the small amount that the spec gives.
  - `ops::speed` works on the curve form. `sections` and `with` change a clip with one backward speed to that form and back.
- The retimed source has one frame for each timeline frame. `skip` is its frame at the clip's first frame.
- `render::Pace` gives the source frame at each frame of the retimed source. `source_in` is the first source frame that the clip shows.
- A trim or a split moves only `skip` and `source_in` (`Clip::walk`). Thus all the speed keyframes stay.
- The keyframes of a clip with a speed are on its retimed source (`Clip::content_at`). Thus they stay on their frames of the clip.
- `ops::speed` adds and removes speed keyframes, and holds `speed.set`, `speed.freeze`, `speed.reverse`, `speed.ease`, `speed.move` and `speed.clear`. `ops::change_speed` gives a clip one speed.
- `speed.move` (`ops::speed::move_keyframe`) moves a speed keyframe or an edge of the clip (`Grip`).
  - Each section keeps the straight line between its two ends. The ends that do not move keep their source positions.
  - A section of no length is a jump of the source. Its speed is 100%.
  - An edge scales the times of all the speed keyframes of the clip (`stretched`).
  - An edge and `speed.clear` cut the clips under the part that they add (`placed`).
  - All the clips of the edit move by the same frames. `room` gives the limits of each clip, and the edit takes the smallest.
- `speed.clear` (`ops::speed::clear`) gives the clip and its linked clips 100%, and sets their `ElasticWave` to `Off`.
- The sound of a clip at `ElasticWave::Off` with speed keyframes plays at 100% (`Clip::unretimed`, `Clip::heard`). The picture plays the speed keyframes.
  - The source checks, trim limits and render of such a sound clip use `Clip::heard`.
  - `Clip::walk` moves `source_in` by the frames walked, not along the speed curve. A split or a trim then keeps the sound and stays in bounds.
  - A change to or from `Off` sets `source_in`, `phase` and the length of the sound clip (`ops::speed::relength`).
  - From `Off` to a mode, `relength` finds the frame whose source span is nearest to the clip's length. It searches between the speed keyframes and the ease ends.
  - `placed` finds the length that the media holds (`ops::fitting`) before it cuts the next clip.
- `freeze_from` makes the freeze frame of a speed under `Speed::RANGE`. `ops::split_clip` cuts the clip, and `ops::change_speed` freezes the right part.
  - Why two clips: the spec gives two clips, one after the other. `speed.freeze` gives one clip with a freeze section.
- A compound clip takes speed keyframes as a plain clip does. `linked::with_ties` gives the edit to its picture block and its sound block.
  - A speed edit gives each block its new speed first. Then `ops::trim` changes both lengths once, through the block on the main track. Thus the clips after it move once.
  - `render::stretches` cuts the compound clip for `render::expanded`, and each stretch plays its inner tracks.
  - A picture track has one stretch for each run of one speed. Thus each stretch is at one speed, and a title and a Dynamic Zoom follow it.
  - A sound track has one stretch for each direction. Thus the sound stays one lane through a change of speed.
  - `render::paced` gives an inner clip the sections of the compound clip. `composed_over` multiplies them with the speed of the inner clip.
  - `paced_keys` moves the keyframes of an inner clip through the sections. Each keyframe stays on its frame of the inner timeline.
  - It adds a keyframe where a section ends, between two keyframes (`Picture::split_keys`). Thus the value follows each change of speed.
  - A freeze section gets a keyframe at each end with the same value (`Picture::hold_keys`).
  - A stretch with no motion keeps the value of its frame.

Stills ([D38](../spec/media-pool.md#decisions)):

- A file is a still when an image demuxer reads it (`image2`, the `_pipe` demuxers).
- A GIF or animated WebP (`gif`, `webp_anim`) of one frame is also a still.
- `still_secs` is the length of a still. The import takes it from the preference `editing.still_duration`, through `Env::still_duration`. A later change of the preference keeps it.
- An animated WebP of more frames lasts as long as its frames do. Why: `webp_anim` reports no duration.
- `probe` refuses an animated WebP that `webp_pipe` reads ([gotchas](../gotchas.md#ffmpeg-reading-and-decoding)).

Frame rate of a file:

- `probe` takes the frame rate that the file states.
  - It reads the rates of the streams after the header only (`Input::open_header`).
  - Then `decode::find_stream_info` runs FFmpeg's `avformat_find_stream_info`.
  - Why: for a file that states no rate, FFmpeg's step makes a rate up from a few packets. That rate can be far off ([gotchas](../gotchas.md#ffmpeg-reading-and-decoding)).
- For a file that states no rate, `measured_rate` gets the rate from the timestamps of the frames.
  - An image sequence is not measured. Its rate is the rate that it is opened with.
  - It opens the file again, and reads from the start. Why: other steps of `probe` read packets from the first input.
  - It reads the packets of the first `MEASURED_SECS` of the video, and the packets of `REORDERED_FRAMES` frames more.
  - Why the frames more: a frame out of order comes at most that many frames late in H.264 and HEVC.
  - A video packet with no timestamp stops the measurement, and the rate of FFmpeg stays. Thus a file with no timestamps is not read to its end.
  - The rate is the number of frames in that span, divided by the length of the span.
  - Why that length: a timestamp in milliseconds then moves the rate by less than half the step from 24 to 23.976 fps.
  - `fields_of` gives the fields of a packet, as FFmpeg's own rate step does. Two fields are one frame.
    - For a codec with fields (`AV_CODEC_PROP_FIELDS`), a packet has the fields that its parser gives: `repeat_pict` plus 1.
    - Each other packet has 2 fields.
    - Why: an H.264 stream that is coded in fields has a packet and a timestamp for each field. Thus a count of packets gives two times the rate.
  - The rate is a `Rational` of these whole numbers. Why: a fraction from a decimal number can get very large terms.
  - Both rates of the stream (`avg_frame_rate`, `r_frame_rate`) get the measured rate. Thus the file shows a constant rate.
- `Input::open` does both steps for the other readers.
- The rate from `probe` is the one rate of the media. All readers use it.
  - `decode::Input` keeps the rate as a `Rational`, and `Input::rate` gives it.
  - `Input::of` is the one builder of an input from a path, its image sequence and its rate. Each reader uses it.
  - `Input::of_media` gives `Input::of` the media's `fps` and its image sequence (`render::image_of`).
  - An export sets it from the timeline: `VideoPiece::media_rate` multiplies the rate of the timeline by the frames of media for each frame.
  - `Rational::times` removes the common factors before it multiplies. Thus the product is exact when the rate fits 64 bits.
  - `ffmpeg_rate` is the one conversion of a `Rational` to the 32-bit fraction of FFmpeg. It uses `av_reduce`.
    - A rate that does not fit gets the nearest fraction that fits.
    - The result is always above 0. A rate below 1/`i32::MAX` gets 1/`i32::MAX`, because `av_reduce` gives 0 for it.
    - The readers, the probe, the measured rate and the writers (export, bypass, subtitles, OpenEXR, proxies) all use it.
    - Why: one conversion gives one result, and a fix to it fixes each user.
  - `VideoReader::frame_rate`, the proxies, the thumbnails and the analyses use `Input::rate`.
  - Why: a reader that asks FFmpeg for the rate can get a rate that is not the media's rate.

Multicam layout:

- `multicam::layout` works out where the files of a multicam clip lie (spec §3).
- It works in frames at the project's rate. A start timecode at another rate rounds down (`StartTimecode::frames_at`).
- `Layout` is the answer to `multicam.layout`. `ruled_rows` makes its rows: `camera_row` for each camera name by the row rule, then `rows_with_no_name`.
- `by_sound` joins the files by the best `SoundMatch` first, while the score reaches `SOUND_MATCH_SCORE`.
  - `Env::sound_match` compares two files by a `Listen` rule.
    - `Listen::FirstChannel` compares the first channel of the first sound stream of each file. `multicam::new_clip` uses it.
    - `Listen::EveryChannel` compares each channel of each sound stream of one file with each channel of the other. `multicam::create` uses it.
      - `multicam::loudest_match` takes the matches that reach `SOUND_MATCH_SCORE`. Of these, it takes the loudest, and within `SAME_LEVEL_DB`, the longest `SoundMatch.overlap`.
      - With no such match, the best score counts. Thus `pairs` shows how close the files came.
    - `vidcut_av::analysis::sound_envelopes` gives a `SoundEnvelope` for each channel of a stream: the RMS level, `LEVELS_PER_SECOND`.
    - The envelopes are kept on disk. Thus a sync decodes each stream once.
  - `vidcut_av::analysis::sound_match` correlates the log of the RMS level, with its mean removed.
    - Why the log: a gain changes the log level only by a constant. The mean removal takes that constant out. Thus the microphone's level plays no part.
    - Why the RMS: under steady noise the peak of a short part is mostly noise. The RMS still shows the sound that both files share.
    - `SoundMatch.level` is the covariance of the power of the two envelopes over the overlap, in dB.
      - Why the covariance: steady noise adds power, but it adds no covariance. Thus the level follows only the sound that both files share.
    - The score is the correlation of the overlap times the square root of the overlap's length. Thus a short overlap needs a closer match.
    - The overlap must be at least `MIN_COMMON_SECONDS`.
    - `SOUND_MATCH_SCORE` lies between the measured non-matches and a full match over that shortest overlap.
  - A triangle over the lags (`SMEAR`) finds the region of a broad peak, which is what drift gives. The best score in that region gives the shift.
    - Why not the middle of the triangle: at the shortest overlap, the lags past the peak have no score. The middle then falls one value early.
- `Project.groups` stores `SyncGroup`, the result of `multicam.create`. It is a list beside `Project.media`, because a group has no file.
- A `SyncGroup` stores `GroupRow` values. The row is stored because a camera name that changes later must not move a file until Auto Sync.
- `Project::group_of` takes the newest group that holds a file, the last in `Project.groups`. A file can be in more than one group, because the Sync Clips window makes a new group from files of two groups.
- `SyncGroup.dropped` lists the files that the row rule or a drag took off its rows. The Sync Clips icon needs the list, because such a file is still in the bin and is not a new file. The file leaves out `dropped` when it is empty.
- A `GroupRow` has its `camera`, `locked` and its `clips`. The file leaves out `camera` for a file with no camera name, and `locked` when it is off.
- `multicam::row_camera` gives the name of a row. A row with no name takes its number among those rows.
- `locked` is the sync lock of the Sync Clips window. It is for each row.
- A `GroupClip` stores the media, `at`, `hidden`, `head` and `tail`. `multicam.list` works out `frames` from the media.
- `at` is the place of the first visible frame in the group, with far gaps closed. `hidden` holds the closed frames before it, so `at` plus `hidden` is the place in real time.
- `head` and `tail` are the frames that the file loses at each end. The file leaves `hidden`, `head` and `tail` out at 0.
- `GroupClip::start` is the place of the file's own first frame. `SyncGroup::at_of` gives it. It can be below 0 when the earliest clip has a head.
- `multicam::row_file_at` gives the file of a row at a frame of the group.
- `start`, `at`, `hidden`, `head` and `tail` are in frames at the project's rate. `groups_to_rate` converts them when the rate changes.

Multicam clips:

- `multicam::new_clip` makes a multicam clip for `multicam.clip`. It is a `Compound` with `Compound::multicam` on and `Compound::multicam_audio` (`MulticamAudio`).
  - Each row of `multicam::layout` becomes one angle: the video track `Vn` and the `Adaptive` audio track `An`, both with the name `multicam::angle_name`.
  - Both subtracks receive deep copies of each source file's markers on `Clip::markers`.
  - `multicam::audio_layout` builds the timeline audio tracks (`MulticamTrack`) for `MulticamAudio`. Each audio clip carries its channel selection in `Clip::sound_channels`.
  - Why a `Compound`: Open in Timeline, the edits inside, undo and the OTIO `Stack` then come from the code of compound clips.
- `Clip::angle` is the angle that a clip of a multicam clip shows. `ops::compound_clip` gives a new clip angle 1.
- `ops::compound::plays_track` tells whether a track inside plays for a clip. For a multicam clip, only the track of the clip's kind and angle plays.
  - `played_tracks`, `render::expanded`, the pictures and dissolves inside, and `spread` use it.
  - `render::compound_tape` plays V1 and A1 of a multicam clip in the Source viewer.
- `Project::clip_name` adds the name of the angle's track to the name of the multicam clip, except on audio clips in `MulticamAudio::Adaptive` or `MulticamAudio::All`.
- `multicam::cut` cuts each part at a frame with `ops::split_clip`, and gives the new part the angle. `multicam::switch` changes only `Clip::angle`.
  - `multicam::parts_at` gives the parts of multicam clips at a frame, on the unlocked tracks that `AngleTracks` takes.
  - `multicam::switch` skips a given part on a locked track, or on a track that `AngleTracks` does not take.
  - `angle_count` gives the number of angles: the most video or audio tracks of the multicam clip.
- The OTIO export writes the `Sequence Type` "Multicam Clip" and the angle of each clip (`compound_item`).
  - The import reads such a `Stack` with an angle as a multicam clip (`angle_of`). `multicam_name` takes the angle's name off the name of the clip.

Take selectors:

- `Clip::takes` holds the takes of a take selector (`Takes`). The clip itself is the take in use, and its `Take` has no `TakeSource`.
  - Playback, the render and the edits see a plain clip. They need no case for take selectors.
  - `ops::takes::select` puts the frames of the clip into its `Take`, and the frames of the new take into the clip (`TakeSource::put`).
  - The clip then gets the length of the new take. With `Takes::ripple` off, a longer take gets `Takes::length`.
  - With `Takes::ripple` on, `trim_across` moves the clips after it. With it off, `trim_one` moves nothing.
  - `ops::takes::select` moves the keyframes of the clip and of its linked sound clips by the change of `Clip::source_in`. They then keep their place in the take selector.
- `Takes::length` is the length of the take selector, and `Takes::out` is the end of the take in use.
  - `Takes::shown` is the length of the clip after the last take request. When the clip has another length, `ops::takes` reads a trim at the next take request.
  - With `Takes::ripple` on, a trim does not change `Takes::length`. When Ripple Take goes off, the clip gets that length again.
  - When Ripple Take goes on, `ops::takes::set_ripple` closes the gap between the clip and `Takes::length`. It moves the clips after it on the tracks of the clip and on the tracks with Sync Lock.
  - `Takes::length` then gets shorter by the closed gap. A longer take with Ripple Take off then writes over no clip.
- The linked sound clips follow the picture: its media, its source position and its length (`ops::takes`).
  - A compound clip with no sound can be the take of a picture with linked sound. The sound clips then hold that compound clip.
  - A sound clip with a compound clip as its take has no `ClipAudio`. With media, it keeps its `ClipAudio`, else it gets the first sound track of the media.
  - A take is refused when its media has no audio stream or channel that a sound clip uses.
- `Project::is_used` and `Project::is_compound_used` also see the takes (`Clip::take_sources`, `Clip::compound_refs`). A removed item that a take uses stays.
- `ops::takes::problem` checks the takes of each clip in `validate::violations`.
- The GUI draws an open take selector over its clip (`TakePanel`). While it is open, the timeline takes no clicks.
  - `TakePanel::seen` is on after the clip has takes. When the clip then has no takes, for example after an undo, the panel closes.
  - Escape closes the panel also before the clip has takes.
- OTIO export puts the `Takes` of a clip in its `vidcut` metadata. Only the import of a vidcut project keeps them (`ops::takes::kept`).

Nested timelines:

- `Clip::compound` holds the id of a timeline (`t<N>`) for a nested timeline.
- `Project.nested` holds one `Compound` for each timeline. The file leaves them out.
  - `ops::nested::synced` makes them on load, after each request, after each command of `apply` and after each undo step (`undo_step`).
  - Each has the id, the name, the tracks, the markers, the frame rate and the start timecode of its timeline.
  - `frames` is the end of the timeline, or `Timeline::nested_end` when that is later. It is also at least the last frame that a nested clip shows.
  - With a `Compound`, the code of compound clips does the edits, the trims, the linked sound and `edit.decompose`. It also gives the OTIO `Stack`.
- `ops::nested::ends_kept` sets `Timeline::nested_end` after each request and after each command of `apply`, before `ops::nested::synced`.
  - When a timeline that a nested clip holds gets shorter, `nested_end` keeps the earlier `frames`. Its nested clips can then trim out to there.
  - It reads the earlier `frames` from `Project.nested`. The undo steps do not call it. The undo of a request gives back its `nested_end`.
- OTIO import first makes a compound clip of each `Stack`. `ops::nested::adopted` then moves each one with the `Sequence Type` `Timeline Clip` into a new timeline.
- `Project::compound` finds a compound clip or a nested timeline. `Project::source_compound` finds one that a source can take: a compound clip in the pool or a nested timeline.
- `Project::pool_compounds` and `Project::pooled_compound` give only the compound clips in the pool.
- `Project::compound_sheet` gives the live tracks of the open timeline for its `Compound`.
- `render::plan_lanes` first calls `ops::nested::lowered`. It puts the nested timelines among the compound clips of a copy of the project.
- `SourceParams` takes `timeline`. `ops::nested::placeable` refuses the open timeline and a timeline that holds it.
- `ops::compound::open_ids` puts the open timeline among the open compound clips. The cycle checks then refuse a timeline in itself.
  - `ops::compound::open_sequence_ids` and `ops::compound::check_imported_no_cycle` use only the open compound clips. An OTIO import makes new copies of its nested timelines. These copies cannot hold the open timeline.
- `timeline.delete` calls `ops::nested::offline`. It makes each nested clip of a deleted timeline a clip with no media: `Generator::Carried` with a `MissingReference` that has the name of the timeline.
- `ops::compound::open_clip` opens the timeline of a nested clip with `ops::timelines::open`.
- `put_back` gives the clips of a nested timeline new ids, as `timeline.duplicate` does.
- `TakeAdd` accepts `timeline`, and `ops::nested::offline` drops inactive takes of a deleted timeline.
- `TimelineNew` takes `clips` (`TimelineSource`) and `use_marks` so `ops::timelines::new` builds a timeline from mixed media, compound clips and timelines.
- `ops::mark_clip_timeline` marks the clip or gap under a frame of any timeline. `ops::match_frame::Source` carries `timeline` for nested timelines.
- `ops::nested::shown_subtitles` and `ops::nested::shown_subtitles_of` gather shown host and nested subtitles without grading them. `ops::compound::spread` also decomposes nested subtitles.
- `ops::nested::active_grade` returns the active timeline grade of a nested timeline for `VideoPiece::Flat`.
- In the GUI, `Gesture::Compound` with `nested` sends `timeline`. `pooled_timelines` starts the drag of a timeline from the Media tab and renders timeline strips in Filmstrip mode.

Media fields:

- `camera` is the name of the camera, as text (spec §3). The file does not give it, and `media.set` sets it.
- `created`, `scene`, `shot`, `take` and `comment` are text (spec §3). The file does not give them, and `media.set` sets them. The project leaves out an empty one.
- `color_space` (`ColorSpace`, spec §3) reads a file whose color tags are wrong as another space.
  - `Media::video_as_read` is the `VideoInfo` of the file, read in that space. Render pieces carry it.
  - `VideoReader` retags each decoded frame with it (`color::retag`). This drops the HDR side data.
  - A proxy is made from the pictures as read in that space. Thus its own tags are right.
- `input_lut` is the `.cube`, `.vlt`, `.clf` or `.xml` file that the pictures of each clip of the media go through (spec §3, [the LUT files](README.md#lut-files)). It replaces the `input_lut` of the settings.
- `alpha_mode` (`AlphaMode`, spec §3) tells how to read the alpha channel of the pictures.
  - `VideoPiece::Source` carries it. `Picture::alpha_mode` gives it to the draw ([playback](playback.md#gpu-pictures)).
  - `Media::opaque` is true for a picture with no alpha channel, or with the mode None.
- `upscale` (`Upscale`, spec §3) enlarges the pictures with a better upscaler before they are fitted.
  - `upscaler` (`Upscaler`) is AI Fast, AI Slow or Classic. [gpu](gpu.md#upscale) tells which upscaler each path uses.
  - Proxies do not use it. The viewer uses it only with `viewer.upscale` ([playback](playback.md)).
- `left_out` holds the source frames that the Delete of the Transcription window left out (`media.leave_out`, `ops::leave_out`).
  - Each edit of the media leaves these frames out. `resolve_sources` cuts each source range around them (`model::uncovered`).
  - An edit that fills the timeline In to Out can need more frames than the range. Then the frames after the range also skip them (`fit_to`).
- `words` holds the words that the project takes from the transcripts of each sound stream (`ChosenWords`, [analysis](analysis.md)).
- `subclip` (`Subclip`) makes the item one part of its file (`media.subclip`, `ops::create_subclip`).
  - `info` still tells about the whole file. `Project::file_frames` gives its length, and `Project::media_frames` gives the length of the part.
  - The source frames of a subclip count from the start of the part. `Media::origin` adds `Media::skipped`, thus the render pieces and the measurements find the right part of the file.
  - `Subclip` holds the first frame of the part, the frame after its last frame, and the frame rate that they count.
    - For video, this is the rate of the video. Thus the part is always whole source frames, and no reader rounds a time to find a frame.
    - A still or a sound file counts frames of the project. Its part keeps the project's rate from when the part was set.
    - Thus a change of the project rate and an OTIO import from a project at another rate keep the part at the same time.
    - After such a change, `Project::subclip_span` gives the part at the new rate, to the nearest frame (`Subclip::at`).
    - A length at the rate of the item comes from these frames (`Project::frames_of`).
    - For a still or a sound file, the item's rate is the project's rate. Thus `Project::media_frames` and `Project::clip_frames` agree, and an edit can reach the last frame.
  - An OTIO import finds a subclip that is already in the pool by its file and its part (`Subclip::same_part`). The part counts as the same at any rate.
  - The measurements, transcripts, proxies and waveforms belong to the file. A subclip uses them as they are.
  - Word times are in seconds of the file. `analysis::words_in` takes the skipped seconds to place them.
  - `Media::timecode_at` gives the source timecode of its first frame.
  - `Tiles::job` keeps no blocks on disk for a subclip, because the blocks count the frames of the whole file.
  - `PoolFiles` and `otio::same_media` never take a subclip for its file.
  - An OTIO file gives a clip of a subclip as a clip of the whole file, at the right time. `Media::skipped_at` gives the start of the subclip from its first frame, in exact steps between the two rates. Thus media at the rate of the project starts on a whole frame.
  - An import takes the start of the subclip off a source start that counts in the whole file (`otio::Counted`, `at_project_rate`). The `vidcut` metadata of a clip counts in the subclip.
  - An import finds the pool item of a clip by its file and its `vidcut` media id (`media_key`). Thus the clips of two items of one file keep their own items.
  - `Speakers::share` gives a new subclip the people of its parent.
  - `ops::set_subclip_limits` changes the part (`media.subclip_set`). `Project::subclip_span` gives the part in frames of the file.
    - The source frames count from the start of the part. Thus a new start moves each frame that counts from it by the same amount.
    - `ops::shift_source` moves `source_in`, the `phase`, the keyframes and the `from` of the effects of each clip. A clip with a `Speed` keeps its keyframes, because they count on the retimed source.
    - `ops::shift_source` counts the `phase` in whole steps between the two rates. Thus the parts of one split clip keep the same `phase`.
    - The `head` and `tail` of a `GroupClip` take the change, so that its visible part stays.
    - `validate` refuses a clip outside its media, so `ops::set_subclip_limits` refuses the change first and names the clip.
    - A `Marker` can be outside the part for this reason. Nothing shows it there, and a later change can bring it back.
    - `Tiles` forgets the pictures of the item, because their frames count from the start of the part.
- `markers` holds the markers on the source clip, at its source frames (`ops::add_source_marker`). `Project::marker` finds a marker by id in the timeline or in a source clip.

Folders:

- `media.add_folder` lists the folder with `Env::read_folder` (`folder::read`).
  - It sorts the files and folders by name, without case, as the pool does.
  - It leaves out names that start with a dot.
  - It skips a link to a folder. A link to a file is added.
  - It skips a folder that is the same folder as one above it, for example a bind mount (`folder::LOOPS`).
- It adds the media in that order, each into the bin of its folder. Each folder that it reads gets its bin.
- A file is media by its extension (`folder::MEDIA_TYPES`, `folder::IMAGE_TYPES`). Why:
  - A probe of each sidecar and document in the folders of a camera card is slow.
  - FFmpeg opens some of these files as streams, for example subtitles.
- It lists the files that it skips, and the files that do not probe. A run of numbered images shows as the run (`ImageSequence::display`).
- With `sequence`, `Folder::runs_here` finds the runs of numbered images of each folder (`sequence::find_among`).
- It is one request, thus one undo step.

## Time

- Each timeline position and length is a whole frame at the rate of its timeline (`Project::fps`). Below, "project frames" are these frames.
- The rate is an exact `Rational` (30000/1001, not 29.97).
- The `source_in` of a clip also counts project frames, from the first frame of its media.
- `Clip::phase` is the part of a project frame from `source_in` to the exact start of the clip.
  - An edit of media at another frame rate starts on a frame of that media. This start can fall between two project frames.
  - Its sound clips start at the same exact time.
  - The clip of Source Overwrite starts on a frame of its file, as each edit does.
- A position on a pool item counts its source frames: the frames of its video, at the frame rate of the video (`Media::rate`).
  - A still or a sound file counts frames at the project's own rate, `Settings::fps`.
  - The marks, the markers, the left-out spans and the subclip limits of an item count source frames.
  - `media_context` resolves times on an item at its frame rate, with the drop-frame count of its file (`Project::clip_rate`).
- Conversions between the two counts:
  - `Project::on_timeline` gives the project frames and the `phase` of a marked range, for an edit.
  - `Project::clip_frame_at` gives the source frame that a frame of the Source Tape shows. `Project::tape_frame` gives the first frame of the tape that shows a source frame.
  - `Project::left_out_frames` gives the left-out spans in project frames, for the `phase` of an edit.

Requests take times as strings that parse into a `TimeSpec`:

- frames: "450f", or a JSON integer
- seconds: "15s", "1m30s", "250ms"
- timecode: "HH:MM:SS:FF", with ";" for drop-frame. FF has three digits where the rate has more than 100 frames in a second (`Rational::frame_digits`).
- a keyword: start, end, in, out, playhead
- an offset: "+5s"

Ranges and resolution:

- A `RangeSpec` is half-open: "A..B" or "A..+D".
- The editor resolves times with a `TimeContext` from the project:
  - "15s" is the nearest frame (`Rational::secs_to_frames`).
  - Timecode counts from the `start_tc` of the open timeline ([spec §4.3](../spec/viewer.md#43-timecode-pp-640-688-713714)).
  - The playhead keyword resolves only when the caller gives a frame. The live core gives the frame of the timeline. Thus a command that the GUI runs can use the playhead, and a headless command cannot.
- A clip reference is an id, or "V1@15s": the clip under that frame on V1 (`resolve_clip`).

## Source Overwrite

`ops::source_overwrite` holds `edit.source_overwrite`. The behavior is in [spec §7.2](../spec/edit-functions.md#72-edit-functions).

- `origin` turns `MediaInfo.timecode` into frames of the open timeline with `StartTimecode::frames_at`. A file with no tag counts as 0.
  - `origin` and `shown` choose the reference clip.
- `Grid` and `Spot` line up the files on the frame grid of the project ([spec §7.4](../spec/edit-functions.md#74-sync-bin-pp-708710)).
  - `Grid::place` gives the project frame of a timeline frame: the first project frame that is not before it.
    - Its time is the exact source time of the reference clip.
  - `Spot` holds the start of a file as a whole project frame, rounded down. With a group, it is the place of the file in the group.
  - `Spot::frame` gives the frame of the file at a project frame, rounded down.
  - `synced_at` gives the frame that the Sync Bin shows at a timeline frame. `multicam::pick` and the rows use it.
  - The clip starts at the playhead when the playhead shows the source In. Else it starts at the first timeline frame that shows the source In or a later frame.
  - The clip starts with the frame In. With timeline marks, it starts with the frame that `Spot::frame` gives at its first timeline frame.
- A generator as the source has `origin` 0 and the length of `ops::titles::default_length`.
- A compound clip as the source starts at `Compound::timecode_at` and has the length `compound_frames`.
  - `compound::with_sound` adds its sound, as in the other edits.
- `Lining::start` gives the start of a clip in frames of the open timeline. `Lining::placed` gives it in frames of the project.
  - A file starts at `origin`. A compound clip starts at its own start timecode (`Compound::timecode_at`).
  - With a group, a compound clip has no start. Why: a compound clip is in no synced group.
- `shown` gives the timecode range that a clip shows, from `Clip::source_at`.
  - A still, a generator and a title have no such range. Thus they do not count.
- `first_where` takes clips by the order of the tracks: video from the lowest, then audio.
  - `by_marks` and `by_playhead` choose the reference clip with it.
  - A video clip and an audio clip that give different positions under one rule make the edit fail (`disagree`). No measurement tells which of them wins.
- `track_above` gives the track. `place_on_top` uses it too.
- The result names the clip, its track, the `reference` and the `playhead`. `editor::moved_to` gives this `playhead`, and the GUI seeks there.
- The GUI sends no `range` for media (`edit_from`). The core then reads `Media.marks`, and it can tell source marks from no marks.
- The GUI sends `range` for a generator with marks. Why: its marks are in the live session, not in the project.

## Replace

`ops::replace_clip` holds `edit.replace_clip`. The behavior is in [spec §7.2](../spec/edit-functions.md#72-edit-functions).

- The editor gives it all of the media as the source, and the timeline frame of `source_at` (`aligned`).
- `home` gives the target track. The timeline marks, the clip at `at` on that track, or all of the media give the span.
- The source range is the span, moved to put `aligned` on `at`. `ops::overwrite_block` then writes it.

## Split marks

`Marks::audio` holds the audio In and Out of split marks. `mark_in` and `mark_out` are then the video marks. The behavior is in [spec §4.4](../spec/viewer.md#44-inout-pp-691693-700-882-973974) and [spec §7.2](../spec/edit-functions.md#72-edit-functions).

- `Marks::with` sets a mark of one part or of both. It leaves `audio` out when the two parts have the same marks.
- `ops::parts::marked` gives the source range of the edit: from the leftmost In to the rightmost Out. It also gives the range of each part.
- `Source::parts` keeps the range of each part, in the frames of the timeline.
- `editor::by_parts` runs the edit with the span of the timeline marks, from `ops::parts::spanned`. Then `ops::parts::trim` cuts each new clip to the range of its part, in the source and on the timeline.
  - Each edit then works on the span with no change, and one function makes the parts.
- `ops::parts::for_fill` gives Fit to Fill the video range, and the audio range inside it.
- `ops::parts::lead` gives the offset of a part from the start of the span. A drop on the Edit page starts the span that many frames before the pointer.
- With split marks, the GUI sends no `range` for the media (`edit_sources`, `split_whole`).
- `ops::implied::implied` uses the span of source split marks, as `ops::parts::marked` does. Timeline split marks give no preview mark.

## Close Up

`ops::close_up` holds `edit.close_up`. The behavior is in [spec §7.2](../spec/edit-functions.md#72-edit-functions).

- `ops::close_up::target` gives the copy: a clone of the clip. `Clip::move_head` moves its start, so it stays in sync.
  - With an In and an Out, the end can pass the end of the clip. The tail handle of the media limits it (`Project::handles`).
- The editor finds the faces on the first frame of the copy with `Env::subjects`. `ops::close_up::framing` turns them into the zoom and the position.
  - The faces are fractions of the picture. `place::mapped` puts them in the frame, by the timeline's `Scaling`.
  - In the app, `close_up_looks` gives the frame to the background step that runs the face model first, as for `motion.find`. The edit then reads the found faces from the cache.
  - Before that, `Workspace::close_up` asks to download the face model when it is not there (`Workspace::ask`), as for `motion.find`. On a frame with no clip, it does not ask.
- `ops::close_up` puts the copy with that framing on its track.
- `track_above` gives the track, as for `place_on_top`.
- The result is a `Placed`, as for Source Overwrite. `editor::moved_to` gives its `playhead`, and the GUI seeks there.
- With no clip at the frame, the result is empty. Why: nothing changes, as in the measurements.

## Ids

| Thing | Id | Made by |
|---|---|---|
| media | m1, m2 … | `Project::alloc_media_id` |
| clip | c1, c2 … | `Project::alloc_clip_id` |
| marker | k1, k2 … | `Project::alloc_marker_id` |
| carried transition | t1, t2 … | `Project::alloc_transition_id` |
| cue | q1, q2 … | `Project::alloc_cue_id` |
| track | V1 … then A1 …, by place | `ops::tracks`; removing one renumbers the rest |
| subtitle track | S1 …, by place | `ops::subtitles::add_track`; removing one renumbers the rest |
| bus | B1, B2 …, the lowest free number | `ops::buses::add` |
| VCA | VCA1 … VCA128, a fixed number | `ops::vcas::assign` |
| still | s1, s2 … | `Project::alloc_still_id` |

- The counters are in `NextIds`. Each alloc call adds one.
- Undo restores `next_id` with the project. Thus an id of an undone edit can come again.
- `ops::MAIN`, V1, always exists.

## The `.vidcut` file

- `Store` reads and writes `Project` as one SQLite database file, with `synchronous = FULL`. Why: edits come at the speed of a person, and each save must stay after a power loss.
- On local drives, `Store` uses WAL mode. On a network drive (`dirs::on_network`), it uses the rollback `DELETE` journal mode, because WAL needs shared memory on one host.
  - On Linux, `dirs::on_network` also counts FUSE (sshfs, gvfs, rclone, virtiofs), 9p, Ceph and AFS. WAL is not safe on them, because they do not share memory between hosts.
- After each save, `Store` copies the WAL into the main file (`settle`, a `PASSIVE` checkpoint). Thus a copy, a backup or a sync of the `.vidcut` file alone has the saved edits.
  - A `PASSIVE` checkpoint does not wait. It leaves in the WAL the changes that a reader in another process still needs. The next checkpoint copies them.
- Entity tables hold rows by item: `meta`, `media`, `timelines`, `tracks`, `clips`, `subtitles`, `cues`, and `compounds`.
  - `MetaRow`, `TimelineRow`, `CompoundRow`, `TrackRow` and `SubtitleTrackRow` borrow their fields from the model. `Store::save` compares them to find a dirty row.
  - Each row takes all the fields of its model struct by name, with no rest pattern. Thus a new field does not compile until the store writes it.
  - The clips of an upper audio track layer are rows of `clips` (`layer_row`, `sync_layers`). Their track id is the id of the track, a slash and the layer, as A1/1.
- `blobs` holds zlib-compressed, content-addressed arrays for `MotionPath` samples and `Stabilized` frames above the threshold.
  - `gc_blobs` removes the blobs that no clip row names. A compaction and `Store::close` run it. A save writes a blob again when a clip needs it.
- `Store::save` writes only dirty rows and skips unchanged subtrees with `SharedVec::ptr_eq`.
  - When only `rev` and `edited` change, it updates those two columns of `meta`, and does not write its `data` again.
- A media path in or under the folder of the project is stored relative to it. Other paths are stored absolute. In memory, media paths are absolute.
  - The same rule holds for the `input_lut` of a media item, and for the `input_lut`, `output_lut`, `video_monitor_lut`, `color_viewer_lut` and `scopes_lut` of the settings.
  - `history_base` and `history_events` store those project-folder paths relative too, so undo and external diffs stay valid after moving the folder.
  - Why: a project folder that moves, to another computer too, keeps its media ([deviation X1](../deviations.md#x1-a-project-is-one-file-and-its-media-paths-are-relative)).
- A proxy is stored by its file name (`Proxy::file`), and found in the proxy folder of this computer (`Proxy::path_in`, `Env::proxy_dir`).
- The picture of a still is stored by its file name (`Still::picture`), and found in the stills folder (`Env::stills_dir`).
- `Store::create` and `Store::replace` write a checkpointed database through `temp::file` and rename it over the target.
- `Store::transact`, `Store::save`, `Store::compact`, and `OpenProject::apply` serialize writers through SQLite `BEGIN IMMEDIATE` transactions. `Store::close` removes unreferenced `blobs` and empties the WAL (a `TRUNCATE` checkpoint).
- A load verifies the database header and runs `validate::violations`. It refuses another file type or an inconsistent project.
  - `open_conn` verifies the header before it sets the journal mode. Thus it does not change a file that it refuses.
- The undo history lives in the same `.vidcut` file ([requests](requests.md#undo-history)).

Temporary files:

- Each file that vidcut writes whole goes through `temp`.
- `temp::file` and `temp::dir` make a hidden file beside the target. Its name is the target's, a random number and a part piece. The extension is last, for FFmpeg.
- It is created exclusive (`create_new`). Thus nothing that is already there, a link included, opens.
- `Temp::keep` renames it over the target. A `Temp` that is dropped and not kept is removed.
- `temp::remove_left` removes leftover temporary files in `threads::exit_now` as a GUI exits.
- When two processes write one target, each writes its own file, and the last rename wins.
- Windows can refuse a rename over a file that is open elsewhere. This is an error, never dropped.
- A model download keeps one `.part` to continue from ([analysis](analysis.md#transcription)).

## Fingerprints and relinking

Stamps:

- `Media::size` and `Media::mtime_ns`, read at the probe, make the `Origin` of the file (`fingerprint::origin`).
- The origin names and stamps each cache file made from the media ([analysis](analysis.md)).
- A proxy made from another size or time, or with another `color_space`, is stale (`Media::fresh_proxy`).
- The file of a proxy is named by the content of the source (`paths::proxy_origin`). Thus it has the same name on each computer.
- A proxy whose file is gone is lost (`Env::proxy_present`). Automatic proxies make it again, as the project names it.
- `Media::fingerprint` is a SHA-256 of the content (`fingerprint::file`). It reads a small file whole (`WHOLE`), else one `PIECE` from the start, the middle and the end. An image sequence uses three pictures (`fingerprint::pictures`).

Relinking:

- A file is missing when `Env::present` says so. A path that is absolute only on the other kind of system is missing.
- `media.relink` looks for missing files by name in `search` folders. A candidate in more of the same parent folders comes first.
- It relinks a candidate only when its size, pictures, sound streams, duration, timecode and fingerprint match.
- A file given as `path` is used either way. The answer tells what differs.

## Subtitles

- `Project::subtitles` holds the subtitle tracks. S1 is nearest the video. One track is `shown` at a time.
- A `Cue` spans whole frames, as a clip does. The cues of a track are sorted by start, and can overlap.
- Its `text` is lines, with `<i>`, `<b>`, `<u>` and `<font color>` around words. `Place` tells where on the picture it goes.
- `speaker` is the person who says it. `color` is its own color, over the color of the person (`Speakers::color_of`, [spec §8.12](../spec/subtitles.md#812-subtitles-pp-645646-702-12271248)).
- `picture` is a `Picture` for a picture as large as the frame.
  - Its keyframes count frames from the start of the cue. Thus `Cue::as_clip` makes a `Clip` with `source_in` 0, and the keyframe code uses that clip for the time.
  - `Project::key_holder` finds a clip or a cue by id for the `keyframes.*` requests.
  - `Cue::move_keys` keeps keyframes on their timeline frames when the start of the cue changes. A timeline edit moves them with the frames of each part (`remap`).
- `words` holds a `CueWord` for each word of the text, in order. The cue leaves `words` out when no word has a start frame or a style.
  - The `at` of a word is its start frame, from the start of the cue ([spec D70](../spec/subtitles.md#decisions)).
- Styles nest: the track style, then the `style` of a cue, then the `style` of a word. `SubtitleStyle::for_cue` merges each over the one under it. A field left out keeps the style under it.
- The `SubtitleStyle` of a track holds:
  - its font, size, color, outline, background and margin ([spec D61](../spec/subtitles.md#decisions))
  - its bold face, letter case and shadow
  - `SubtitleWords`: how its words show as they are spoken ([spec D69](../spec/subtitles.md#decisions))
  - `SpeakerPaint`: what the color of a cue paints (`SubtitleStyle::paints`)
  - `SubtitleAlign`: `left`, `center` or `right`. It lines up the lines with the longest line. Left out, the lines are centered.
  - `position`: `[x, y]` as fractions of the picture from the top left. It is the point that `anchor` names, else the middle of the longest line. Left out, the block stays in the place of the cue.
  - `anchor`: a `TitleAnchor`, the point of the block that goes to the position. `SubtitleStyle::anchor` gives the point down, and `SubtitleStyle::anchor_across` the point across.
- `ops::subtitles` holds the edits. `editor::resolve_cue` reads a cue reference: its id, or a track and a time (S1@15s).

**Cues follow Track 1** ([spec D57](../spec/subtitles.md#decisions)).

- `follow::follow` moves the clips of the other tracks after an edit on Track 1. It also calls `ops::subtitles::remap` with its frame mapping. `ops::delete_range` calls `remap` with the mapping of its range.
- `ops::delete` of a Track 1 clip closes the last part of the gap that is empty on all tracks (`empty_run`) ([spec §8.4](../spec/editing.md#84-delete-pp-721-724725)).
  - The clips of other tracks from the end of that part move back with Track 1. `follow::follow` skips them (`placed`).
  - `follow::Edit::kept` holds the spans of the deleted clips. The other clips of other tracks that start there stay where they are.
  - With `across`, `ops::delete` takes each span of the clips out of the unlocked tracks (`take_out`). A track takes part when it has one of the clips, Sync Lock or Auto Select.
  - Under `ops::position_held`, `ops::delete` with `across` lifts.
  - `edit.cut` with `across` is Ripple Cut. It deletes with `across` after the copy.
  - `ops::auto_select_tracks` moves the copied clips of each kind to the tracks with Auto Select on, before a paste of the Edit page.
  - `ops::paste_across` is Paste Insert of the Edit page. It opens each track with Auto Select or Sync Lock on, and each track that takes a pasted clip (`open_all`). Then it pastes.
  - `ops::delete_gaps` finds the gaps that are empty on all tracks. It takes each one out of the unlocked tracks with Sync Lock on (`take_out`).
  - `ops::delete`, `ops::close_gap` and `ops::delete_gaps` return the spans that they take out. `edit.delete`, `edit.cut`, `edit.close_gap` and `edit.delete_gaps` return the new `playhead`.
    - `editor::moved_to` gives it to the GUI.
    - `ops::past_cuts` moves the playhead for `edit.delete` and `edit.cut` with `across`, `edit.close_gap` and `edit.delete_gaps` ([spec §8.4](../spec/editing.md#84-delete-pp-721-724725)).
    - `editor::deleted_playhead` gives the rule of `across` to `edit.delete` and `edit.cut`.
    - `ops::back_by` moves it for `edit.delete` and `edit.cut` without `across`. For `edit.delete`, `ops::first_start` gives the frame that it does not go before.
  - `ops::nudge` moves clips with no ripple. With `attached`, `follow::follow` moves the clips over a moved V1 clip, and skips the moved clips (`placed`).
  - `ops::slide` calls `follow::follow` after a slide on V1 only with `attached`. Off the Edit page, the GUI sends `attached`.
- `remap` maps each frame of a cue. A frame survives when it has a place, and the next frame does not land on the same place.
- The surviving frames, in runs, are the new spans of the cue. The first span keeps the id of the cue, and the other spans get new ids.
- The frame of each word goes through the same mapping. A word on a removed frame starts on the next kept frame. Each span counts its words from its own start.
- A locked subtitle track stays as it is.

**Files.**

- A subtitle file in the pool is a `Media` with `subtitles` (`SubtitleFile`: its `SubtitleFileFormat`, encoding, cue count, language, first cue and warnings).
- `subtitles::pool_item` makes it when `Env::probe` meets a subtitle extension.
- It has no streams. Thus `Project::media_frames` gives it no frames, and `ops::make_clip` refuses it.
- `subtitles.import` reads its cues from the file again when it places it.

Reading:

- `subtitles::parse` decodes the bytes (`Encoding`): a BOM, else UTF-8, else UTF-16 by its zero bytes, else Windows-1252.
- It tells the format by the first lines, then by the extension (`subtitles::read_format`). A `.srtx` extension chooses `SubtitleFileFormat::Srtx` over plain SRT.
- It reads SRT and SRTX (`srt::read`, `srt::read_extended`) and WebVTT line by line, the `::cue` colors of a WebVTT STYLE block too.
- `srt::read_extended` takes the first line after each timecode as the speaker, and ends the cue on a blank line after it.
- It reads TTML with roxmltree:
  - its styles and regions, down to each span
  - its time base: media, or smpte with its drop mode, as appendix N.3 of TTML1 counts
  - its language (xml:lang), which the new track takes
- A WebVTT `position` or percent `line`, and a TTML region, give `Timed::style` a position and an anchor. The `align` of WebVTT and the `multiRowAlign` or `textAlign` of TTML give its alignment ([gotchas](../gotchas.md#resolves-imports)).
- The markup of each format becomes the cue markup. Other tags go.

Placing:

- `ops::subtitles::import` turns each time into the nearest frame in the time base of the file (`SubtitleTimeBase`). The time base is real time, or timecode labels when the times sit on their grid.
- A file in timecode then loses the start timecode of the timeline. A cue that starts before the timeline starts is left out.
- Without a track, the cues go on the shown track, else on a new track.
- On a track that has cues, the new cues overwrite them (`overwrite`).
- `subtitle_target` gives the track of a drop from the pool. A video or audio track gives the first subtitle track. The space above the top track gives a new track.
- It keeps the position, the anchor and the alignment of a cue only where they differ from the style of the track.
- A new track takes the alignment that all the cues of the file share.

Writing:

- `ops::subtitles::collect` gives the cues of a track in a range, in seconds: from zero, or in timecode. `subtitles::origin` gives the frames of the start timecode ([spec D58](../spec/subtitles.md#decisions)).
- `subtitles::write` writes the cues as SRT, WebVTT or IMSC1.
  - WebVTT writes colors other than its eight named colors as STYLE classes.
  - The IMSC1 file carries the `SubtitleStyle` of the track, and regions sized from its cues ([spec D64](../spec/subtitles.md#decisions)). What does not fit goes in `Written::warnings`.
- `subtitles.export` writes the file through a partial file beside it (`Env::write_file`).
- `subtitles::beside` makes the files that an export writes beside its output ([export](export.md#subtitles)).

## Titles

- A clip with a `title` is a title ([spec §8.14](../spec/titles.md#814-titles-pp-762764-11761178)): no media, no audio, no speed, any length, on a video track.
- `Clip::is_generator` and `Clip::is_block` count it. Thus edits treat it as a generator.
- Its `Title` holds:
  - a `TitleKind`: `text`, `lower_third` or `scroll`
  - the `TitleAlign` of its lines
  - an optional `TitleAnchor`. Without one, the block takes the usual anchor of its kind, alignment and part (`Title::usual_anchor`). `Title::anchor_of` gives the anchor in force.
  - its lines, with markup that `rich::spans` reads into `Span`s
  - a `TitleStyle`
  - an optional `position`: the point that its anchor goes to (`Title::place`, [spec D65](../spec/titles.md#decisions))
  - `position_keys` with `position_y`, `zoom_keys` with `zoom_y`, and `rotation_keys`: `Keyframe`s on source frames, beside the plain values
  - `position_handles`: the `PositionHandles` of the position keys that have any, each with the frame of its key
  - `keys`: one `EffectKeys` for each value of the text style, the shadow and the background with keyframes (`Title::KEYED`)
- `Title::takes_keys` tells which values take keyframes. A scroll has no zoom or rotation.
- The `Picture` of the clip places the picture that the text is drawn on ([pictures](#pictures)). Its opacity is the opacity of the title.
- `KeyParam::on_text` tells which values of the `keyframes` requests are those of the text: its position, zoom and rotation, and those of each line. The other values are those of the clip's `Picture`, as on every clip.
- `Title::as_picture` gives a `Picture` with these values, and `Title::take_picture` takes them back. Thus `ops::keyframes` and the sampling use the code of `Picture`.
- `Title::sampled` gives the title of one frame, without keyframes.
- `Title` is `Keyed` for the values of its shadow and background, as an `Effect` is. `Title::steps_of` names the values that stay whole. `Title::stepped_at` rounds them for `Keyed::adopted` and for a new key.
  - `KeyParam::style_value` names these values in the `keyframes` requests. `ops::keyframes` works on them through `Keyed`.
  - Why: then the keyframe work of the effects serves them, and their numbers stay those of `TitleStyle`.
- The upper line of a lower third can go apart from its lower line:
  - `Title::upper` holds a `TitleLine`: the anchor, place, zoom, rotation and keyframes of the upper line. The other fields are then those of the lower line.
  - Without `Title::upper`, the two lines go together. The point of the upper line is then `Title::UPPER_DROP` below the point of the lower line (`Title::upper_with_lower`).
  - `Title::swap_lines` swaps the values of the two lines, and `Title::upper_view` gives a title with the upper line's values in the fields of the title. Thus `ops::keyframes`, `ops::titles` and `otio::titles` have one code for the two lines.
  - `Title::part_lines` puts the values of `Title::upper_with_lower` into a `TitleLine`. `ops::titles::on_line` parts and swaps the lines around one edit.
  - `Title::each_line` makes one change on each line.
- `Title::blocks` tells what to draw. A `TitleBlock` has its `TitlePart`, its pivot, its anchor, the edge of its text, its zoom across and down, and its rotation:
  - A Text title or a scroll is one `TitlePart::Whole`.
  - A lower third is a `TitlePart::Lower` under a `TitlePart::Upper`, with a `TitlePart::Backing` under them when the title has a background. Each line has its own point, as in the file.
  - `Title::block_text` gives the text of a block.
- A title's zoom has an X and a Y: `zoom`, `zoom_keys` and `zoom_y`. `Title::scale` gives both.
- `zoom_link` is the Zoom link of the title, and of each `TitleLine`. It is a stored switch, because the link stays on when Zoom X and Zoom Y are different.
- A handle of a title's position key is a point in the picture, not frames and a value. Thus it is not a `Handle` of the `Keyframe`:
  - `Title::place_at` gives the point on the path. It uses the same `cubic` as the other curves, at one speed along the length.
  - `Title::as_picture` leaves the handles out. `Title::take_picture` keeps the handles of the keys that stay.
  - `Title::move_handles` follows a key that moves, or a new frame rate.
  - `Title::ease_position` computes the handles of an ease from the two neighbors. It reads their values as the file holds them (`Title::in_file`), and it stores the result with Y from the top.
  - `Title::put_handles` replaces the handles of one key. The other keys keep theirs.
  - `Title::position_ease` gives the current ease of a key, from the sides that have a handle.
- `ops::titles` holds the edits. `ops::titles::checked` is the check that `titles.add`, `titles.set` and `validate::violations` share.
- It checks the style through the checks of the subtitle style (`checked_font`, `checked_size`, `checked_color`, `checked_outline`, `checked_background`).

## Generators

- A clip with a `generator` makes its own picture ([spec §8.17](../spec/generators.md#817-generators-p-766)): no media, no audio, no speed, no effects, any length, on a video track.
- `Clip::is_generator` and `Clip::is_block` count it.
- `Clip::takes_speed` is false for a generator, a title and an adjustment clip. The speed requests, the OTIO import, the Inspector and the menus use it.
  - An offline clip takes a speed. It stands for a media clip.
- A left trim of a generator changes `source_in`, as on any clip. Its keyframes stay on their source frames.
  - Thus they stay on the same timeline frames, and the picture does not move.
  - An OTIO file counts them from the first frame of the clip (`generators::reference`).
- A `Generator` is one of these kinds:
  - `Generator::SolidColor` holds a `color`.
  - `Generator::FourColorGradient` holds a `Gradient`.
  - `Generator::EbuColorBar` holds an `EbuLevel`.
  - `Generator::TenStep`, `Generator::HundredMvSteps`, `Generator::GreyScale`, `Generator::YcbcrRamp` and `Generator::SmpteColorBar` hold nothing.
  - `Generator::Bt2111HlgNarrow`, `Generator::Bt2111PqFull`, `Generator::Bt2111PqNarrow` and `Generator::Window` hold nothing.
  - `Generator::Carried` holds the OTIO reference of a kind that vidcut does not model, as `Kept`. It plays as a gap.
- `Generator::draws` and `Clip::draws` tell whether a generator has a picture.
- A `Gradient` holds a plain Center X and Center Y and the keyframes of each one.
  - Keyframes stay on source frames, as other keyframes do. Thus a trim or a split does not move the picture.
  - `Gradient::center_at` gives the value on a source frame.
- `generators::Pattern` is one frame of a generator's picture, with nothing that changes over time. `generators::draw` writes it as RGBAF32LE, in 32-bit floats.
  - The render plan and the GUI cards share this rule. Why: each picture has one rule.
  - `generators::timeline_code` gives the code values of a color in the colors of the timeline.
  - `Generator::chart` gives the `Chart` of a kind that has no value over time. A `Chart` draws as rows of columns, from the size of the timeline. Its code values do not change with the colors of the timeline.
- `generators::name` gives the name of a generator. `generators::shown` gives its JSON form, for `generators.list` and `clip_json`.
- `ops::generators` holds the edits. `generators.add` and `titles.add` share `ops::titles::add_block`. `ops::block_clip` makes the clip of a title or a generator, for `add_block` and `make_clip`.
- `GeneratorKind` is the kind that `generators.add` takes. `GeneratorSettings` holds the values of `generators.add` and `generators.set`. A kind refuses a value that it does not have.
- `SourceParams`, `viewer.load` and `frame.render` also take a generator. `ops::generators::source_of` reads it.
- `render::generator_tape` plans a generator alone on V1. Why: the source viewer and `frame.render` then draw it by the path of a clip on the timeline.
- `ops::keyframes` keeps the keyframes of a volume and of a center on one path (`Number`).

## Adjustment clips

- `Clip::adjustment` marks an adjustment clip ([spec §8.24](../spec/color-grades.md#824-adjustment-clips-pp-1145-1154-33753376)): no media, no audio, no speed, no motion paths, on a video track.
- `Clip::ADJUSTMENT_CLIP` is its display name and OTIO generator kind (`otio::generators::adjustment_reference`). `Project::clip_name` returns it when `Clip::name` is absent.
- `ops::titles::add_adjustment` shares `ops::titles::add_block` and `ops::block_clip` with titles and generators, backing `adjustment.add` and `edit.*` adjustment sources.
- `ops::picture::has_picture` and `ops::picture::takes_effects` accept it, while `ops::speed` and `ops::motion::takes` refuse it.

## Pictures

- Footage, a still, an image sequence, a compound clip, a drawing generator, a title or an adjustment clip can carry a `Picture`. A `Picture` holds ([spec D75](../spec/transform.md#decisions)):
  - `position`: where the middle of the whole picture goes, before the zoom and the rotation
  - its `zoom` across and down, its Zoom link (`zoom_link`), and its `rotation`
  - its `anchor`: the point that the zoom and the turn work about (`Picture::pivot`)
  - its `pitch` and its `yaw` (`Picture::pitch`, `Picture::yaw`)
  - its flips
  - a `Crop` of each side, and the softness of its edges (`crop_softness`)
  - a `DynamicZoom`: a start and an end `ZoomBox`, and an `Ease`
  - its `scaling` (`ClipScaling`): the timeline's `Scaling`, or its own
  - its `composite_mode` (`CompositeMode`, `Picture::mode`) and its `opacity` (`Picture::opaque`). Effects (`Glow`, `Vignette`, `GrainComposite`) and `GradeTool::LayerMixer` take `BlendMode`, which has only the 27 blend modes.
  - its `effects`, in their order: each an `Effect` with an `EffectKind`, a `GaussianBlur`, a `MosaicBlur`, a `Glow`, a `FilmGrain`, a `Vignette` or a `Sharpen` ([export](export.md#effects))
  - its `composition`: the nodes that work on its own picture before all of the above ([compositions](#compositions))
  - its `stabilization` (`Stabilization`): the values (`Stabilizing`), the switch, and the correction that `picture.stabilize` made (`Stabilized`, [analysis](analysis.md#stabilization)). A clip of a file and a compound clip take it (`ops::picture::steadies`). A generator, a title and an adjustment clip do not.
- Each value is left out at its usual value. A picture that `Picture::is_usual` accepts only goes into the frame by the timeline's `Scaling`.
- Each value of `keyframes::PictureValue` can hold `Keyframe`s beside the plain value. `Picture::is_usual` is false while a value has keyframes.
  - These values are position, zoom, rotation, the anchor point, pitch, yaw, each crop side, the crop softness and the opacity.
  - `position_keys` holds X, and `position_y_keys` holds Y. Each list has its own frames, values and handles. Zoom does the same with `zoom_y_keys`.
  - Each axis plays its own list (`Picture::channel_at`). An axis with no keyframes keeps its plain value.
  - `anchor_keys` holds X of the anchor point, and `anchor_y_keys` holds Y, on the same frames. Why: the file keeps one key with X and Y.
  - `PictureValue::PositionX`, `PictureValue::PositionY`, `PictureValue::ZoomX` and `PictureValue::ZoomY` name one list. They are not in `PictureValue::ALL`. Thus a loop over all values sees each list once.
    - `PictureValue::axis_of` gives the value with X and Y and the index of the axis.
    - The `keyframes` requests take them as `position_x`, `position_y`, `zoom_x` and `zoom_y`. An edit changes only that list.
    - `keyframes.list` and the Keyframes tab show a clip's lists in the order of `PictureValue::TRACKS`.
  - `Picture::paired` gives one key on each frame of either list, with X on the key and Y beside it. `Picture::keys_of` gives these keys for `PictureValue::Position` and `PictureValue::Zoom`.
    - An edit of one of these keys changes the key on that frame in each list.
  - `Picture::set_handle` on a pair gives the handle to X. Y gets the same handle `frames`, with a value of 0 (`keyframes::y_keys`). On one list, the handle keeps its value.
  - The keyframes of a compound clip count the frames of the compound clip.
  - An import at another rate moves the keyframes to the frames of the project (`at_project_rate`, `Picture::scale_times`), as it moves the volume keyframes.
- `ops::picture` holds the edits:
  - `ops::picture::checked` is the check that `picture.set`, `validate::violations` and the metadata of an OTIO file share. It checks each keyframe as it checks the plain value.
  - `ops::picture::has_picture` tells which clips take a picture: not sound or generators that do not draw.
  - `ops::picture::takes_effects` tells which of them take effects: not generators and not titles ([spec §8.16](../spec/effects.md#816-effects-pp-765-3526-3536)).
  - `ops::picture::clear` puts back one `PictureTool`, or all of them. `ops::picture::cleared` is the reset of one `PictureTool`, which the Inspector also uses.
  - `picture.set` takes a `DynamicZoomSet`. Its fields replace their own (`DynamicZoomSet::on`).
  - `picture.set` takes a `StabilizationSet` in the same way (`StabilizationSet::on`). A changed value keeps the old correction until `picture.stabilize` runs again (`Stabilization::ready`).
  - `ops::picture::stabilized` stores a new correction with the values that made it.
  - `ops::picture::effect_checked` checks an effect. It is part of `ops::picture::checked`.
- `ops::effect` holds the edits of the effects: `effects.add`, `effects.set`, `effects.key`, `effects.reset`, `effects.remove` and `effects.move`.
- The `keys` of an `Effect` hold one `EffectKeys` for each `EffectValue` with keyframes, sorted by value.
  - A point (Position, Center) keeps X in `keys` and Y in `y`, as `Picture` keeps its Position.
  - The functions of `keyframes` that split, hold, scale, move and drop keys keep the two lists in step (`split_channel`, `move_channel`).
  - `effect_keys` maps each `EffectValue` to its place in the kind of effect. An `EffectValue` of another kind has no place, and `ops::picture::effect_checked` refuses it.
  - `effect_checked` checks each keyframe as a plain value of the effect.
  - A request names an effect by its place in the list of the clip, from 0.
  - `picture.clear` of all the tools keeps the effects.
- `place::Placing` turns the picture of a clip, with the pictures of the compound clips around it, into maps.
  - Each `place::Level` maps a pixel of the frame back to a picture, with the part shown, its soft edges and its opacity.
  - Each map zooms and turns the picture about its anchor point. `place::anchored` gives the pixel where the anchor point lands.
  - Pitch and yaw lean the picture about its middle, in its own axes, before the zoom and the turn ([spec D93](../spec/transform.md#decisions)). Thus `Level.back` is a projective map. Without a lean, it is affine.
  - An export and the viewer both draw by these maps ([export](export.md#placed-pictures), [playback](playback.md#the-engine)).
- The shader of the viewer and the export holds the sums of the composite modes (D75, `mixed` in `picture.wgsl`).
- `ops::attributes` holds Paste Attributes and Remove Attributes ([spec §8.26](../spec/color-grades.md#826-paste-attributes-pp-11551156)).
  - `paste` moves the keyframes of the copied picture to the clip with `Picture::scale_times`. Then it takes each chosen value with `Picture::take_channel`.
  - `Picture::take_axis` takes one axis of the zoom. It keeps the keyframes of the other axis.
    - It keeps only the keyframes that change an axis. When no axis changes, the zoom has no keyframes.
    - Thus a Remove of Scale X from a clip with keyframes on Scale X only leaves no keyframes.
  - `paste` changes the speed first, with `change_speed`. Thus the keyframes fit the new length.
  - `remove` takes each chosen value from a usual `Picture`.
  - `picked_at_open` gives the boxes that the window checks for a new copy.

## Compositions

- A `Picture` can hold a `Composition`: the nodes that work on the clip's own picture, before its crop and its transform ([spec §8.19](../spec/compositions.md#819-compositions-pp-1332-1385-1403-1420-21082111-2472-2480-2483-24902492-2500)).
- Each `Node` has a `name`, a `Tool`, its joins, a `place` in the node editor and its `keys`.
  - `Tool::MediaIn` is the clip's own picture. `Tool::MediaOut` is the picture that the clip shows.
  - `Tool::is_media` tells these two apart from the tools. A composition has one of each, and Copy and Pass Through leave them out.
  - `Tool::Blur` holds a `Blur`. `Tool::Effect` holds an `EffectKind`, one of the kinds of the clip effects.
  - `Tool::Ellipse`, `Tool::Rectangle` and `Tool::Polygon` hold a `Mask`. `Tool::Bitmap` holds a `BitmapMask`.
  - `Tool::Tracker` holds a `Tracker`: its list of `Pattern` values and its Operation (`TrackerOperation`).
    - Match Move takes a `TrackerMerge`, the edges, mode, operator and slider of a Merge, three switches, a `PivotType`, a `ReferenceTime` and the fade.
    - `pivot_tracker` names a pattern by its number. A removal of an earlier pattern makes the number one less. A removal of that pattern sets it back to 1.
    - Corner Positioning and Perspective Positioning take a `MappingType` and `corners`, four pattern numbers. `Tracker::corners_without` keeps them on their patterns after a removal, as for `pivot_tracker`.
    - `Tracker::turned_corners` gives the corners after Rotate Clockwise or Rotate Counter-Clockwise. The Inspector sends them with `comp.set`.
    - `Tracker.find` holds the values of Find (`FindValues`). `motion.find` takes each value that its request leaves out from them (`FindValues::over`).
    - `comp.set` with `find` replaces all of them. It keeps each given value, also one at its usual value.
  - `Tool::Merge` holds a `Merge`: the transform of its foreground, its `MergeEdges`, its `FilterMethod`, its `WindowMethod`, its `ApplyMode`, its `MergeOperator` and its sliders.
    - It also holds the values of its depth merge (`Merge::depth_merge`). No picture has a depth channel. Thus `place::Merging` does not take them.
    - Its reference size (`Merge::reference`) gives the units that the Inspector shows its Center in. `place::Merging` does not take it. With `Merge::auto_resolution` on, it is the size that `composition_size` gives.
  - `Tool::TextPlus` holds a `TextPlus`: its text, its font and face, its spacings, its anchors, its layout (`TextLayout`) and its shading elements.
    - It holds up to 8 tab stops (`TabStop`, `TabAlignment`).
    - It keeps only the `ShadingElement`s that are not at their usual values. `TextPlus::element` gives any element, kept or usual.
    - An image shading element chooses `ImageSource` (`Tool`, `Clip` or `Brush`), with `ClipExtend` and `BrushImage` for clip and brush fills.
    - A `ShadingElement` has its own keyframes. `comp.set` and `comp.key` reach them with `element`.
    - `TextPlus.modifiers` holds up to `TextModifier::MAX` chained `TextModifier`s: `CharacterLevelStyling`, `CompName`, `Follower`, `TextScramble`, `TextTimer` and `TimeCode`.
    - `text_modifiers::evaluate_modifiers` runs the chain during `Node::adopted` and writes `resolved_text` and `resolved_chars` (`ResolvedChar`).
    - `text_modifiers::normalize_styles` merges overlapping `CharacterStyle` spans into disjoint sorted ranges, and `text_modifiers::tag_clip_context` supplies clip name and frame rate.
    - `comp.set` and `comp.key` target individual modifiers with `modifier` (and `element` for `FollowerModifier` shading elements).
  - `Tool::Background` holds a `Background`: its `BackgroundFill`, its four colors, its gradient (`stops` and `stop_keys` of `GradientKey`) and its `ImageFormat`.
    - `Corner` names a color and its four `EffectValue`s. Each channel of each color can have keyframes, as Start, End and Offset can.
    - A `GradientStop` is a color at a place on the gradient. `Background::color_at` gives the color between two stops. The gradient bar of the Inspector uses it.
    - `InterpolationSpace::blend` mixes two stops in RGB, HLS, HSV or LAB. `fs_background` and `fs_noise` do the same math in `space_mix`.
  - A hue difference within `InterpolationSpace::HALF_TURN_NEAR` of half a turn does not go across the end of the hue scale. Thus the CPU and the GPU turn the same way.
    - `ImageFormat` holds `auto_resolution`, `width`, `height`, `pixel_aspect`, `process_mode` (`ProcessMode`), `depth` (`ImageDepth`), `global_in`, `global_out`, `color_space` (`ImageColorSpace`) and `remove_curve`.
  - `Tool::FastNoise` holds a `FastNoise`: its noise values, its `NoiseColoring`, its two colors, its gradient (`stops` and `stop_keys` of `GradientKey`) and its `ImageFormat`.
    - Its node has two more mask inputs, `NodeInput::DetailMap` and `NodeInput::BrightnessMap`. `Composition::masks_on` gives the masks on any mask input.
  - `Tool::Plasma` holds a `Plasma`: its Scale, its `PlasmaOperation`, four `PlasmaCircle`s, its phases and its `ImageFormat`.
    - It keeps the circles only when one of them is not at its usual values (`Plasma::circles_usual`).
  - `Tool::Mandelbrot` holds a `Mandelbrot`: its place in the plane, its Zoom, its limits, its Rotation, its `MandelbrotGradient`, its color values and its `ImageFormat`.
  - `Tool::DaySky` holds a `DaySky`: the place on the earth, the date, the time and the turbidity. It also holds the tone mapping, the values of the Advanced tab and its `ImageFormat`.
  - `Tool::inputs` lists the inputs of each tool (`NodeInput`). `Tool::gives_picture` tells whether a tool gives a picture, and `Tool::feeds` whether it fits an input. Each check of a join reads them. Thus a new tool sets its inputs in one place.
  - `Tool::takes_from` adds one case: the effect mask of a tool takes a picture too (`Tool::takes_picture_mask`). `Node.mask_channel`, `Node.mask_range` and `Node.mask_clip` then make the mask from it.
  - A `Pattern` has a name, its own box, an offset and its motion path ([motion paths](#motion-paths)). On a frame, its box comes from its path (`Pattern::area_at`).
    - Its `PatternKind` tells how a track follows it. A `point` pattern also has a search area and a `PatternChannel` ([analysis](analysis.md#tracks)).
    - `Tracker.made` counts the patterns that the Tracker made, also the deleted ones. `Tracker::made_count` gives the count.
    - `Tracker::next_pattern` names a new pattern with the next number of the count, and puts it in the place of that number (`Tracker::CORNERS`, `Tracker::LATER`).
    - `Tracker::push_pattern` and `Tracker::remove_pattern` keep the count. Each op that adds or removes a pattern uses them.
    - `Tracker.made` is left out while it is the number of patterns.
    - `Pattern.select_time` is the frame of the composition where its own box was set last. `comp.set` sets it on an add, and on a move with `pattern_handle`.
    - `Pattern.placed` is on while the own box is newer than the last track. An add and a move with `pattern_handle` turn it on. A track and the removal of the path turn it off.
    - `Pattern::leads` is true for a `point` pattern with `placed`. Then `Pattern::shown_at` gives its own box on each frame, else the box of its path.
    - `Pattern.tracked_center` keeps Tracked Center of a pattern with no path after a move with `pattern_handle`. `Pattern::tracked_at` gives it. Nodes follow the own box.
    - `Tracker.path_center` tells where a track puts the new part of a path (`PathCenter`, [analysis](analysis.md#tracks)).
    - Why: a track from Select Time starts from the box of the last handle drag, also where the path has a box. The viewer and the track take the same box.
    - The `AdaptiveMode` and the Match Tolerance of the `Tracker` act on its `point` patterns.
    - A `Pattern` has its own keyframes (`Pattern.keys`): its offsets, and the search area of a `point` pattern. `comp.set` and `comp.key` reach them with `pattern`.
    - `Node::sampled` samples them with the node. A track takes the search area on its first frame.
  - The Center of a node can follow an output of a Tracker of the same composition (`Node.connect`, a `Connect`).
  - Its numbers can follow the numbers of a Tracker (`Node.connect_numbers`, a `NumberConnect`). `Node::linked` tells whether a value follows a Tracker.
    - `Composition::sampled` writes each connected value on a frame (`place::point_output`, `place::number_output`). Thus each tool reads its values in one way.
    - It keeps each value in the range of that value, as a keyframe does.
    - With `size`, a mask also takes the box of the pattern as its picture. Only a mask takes `size`.
    - `ops::picture::connect_checked` refuses a connection to a pattern that is not there, a node with no Center, and a connected node with its own center.
    - It also refuses a number that the node does not have, and a reference size of a Merge while `auto_resolution` is on.
    - `comp.set` refuses a connection of a value with keyframes. A rename of the Tracker renames the connection. A removal of the Tracker or of the pattern takes it off.
    - When `comp.set` stops a connection, the value keeps its value of the given frame (`left_point`, `left_numbers`). A value that the request sets wins.
    - `comp.key` refuses a connected value. A key of the whole node skips the connected values.
  - `input` names the node whose picture comes in. For a Merge, this is the background. `foreground` names the node whose picture a Merge puts on it. `effect_mask` names the last mask of a chain of masks, or on a tool a node that gives a picture.
- A composition counts the frames of the file of its clip. `Composition::start` is the frame of the file that is its frame 0.
  - `ops::comp` sets it to the In of the clip when it makes the composition. A later trim does not change it.
  - `render::FileClock` takes a keyframe position of the clip to the frame of the file that it shows. It follows the speed of the clip and the two frame rates.
  - `composition::Frames` gives the frames of a composition: the first and the last frame of the source, the In and the Out.
  - `Frames::time` and `Frames::at` take a frame of the composition to the timeline and back.
- The joins are names, not places in the list. Why: a request, the GUI and the OTIO metadata then name a node in one way, and a removal moves no other join.
- The module `composition` reads a composition:
  - `Composition::picture_order` follows the picture inputs from the MediaOut node back. It gives the nodes in the order that they run, and how many nodes take the picture of each.
  - `Composition::masks_on` follows the masks on a node input back. It gives the masks in their order.
  - `Composition::loops` finds a loop of joins.
  - `Composition::plain` is the composition of a clip without one: `MediaIn1` joined to `MediaOut1`.
  - `Composition::free_name` gives the name of the tool with the first free number. `Composition::copy_name` adds `_` and the first free number from 1.
  - `composition::cleaned` keeps letters, digits and `_`, with no digit first.
- `ops::comp` holds the edits: `comp.add`, `comp.set`, `comp.connect`, `comp.rename`, `comp.remove`, `comp.paste`, `comp.key`, `comp.reset` and `comp.loop`.
  - A clip without a composition gets `Composition::plain` on its first `comp.add` or `comp.paste`.
  - `ops::comp::paste` puts the copies into a clone of the composition first. Thus a copy that is refused changes nothing.
  - A pasted Tracker keeps the paths of its patterns. On a clip that takes no paths, its patterns lose them (`kept_paths`). A pasted node keeps its connection when its Tracker is there (`kept_connect`).
  - `ops::comp::Landing` tells where the copies go: after a node, at a place, over a node, or under all the nodes.
  - Over a node, one copy takes its place and its joins (`replaced`). A join that the copy cannot take goes.
  - `comp.set` takes a `NodeChange`. Its `values` are a `KindChange`: the values of an effect's kind, which `effects.set` also takes in its `EffectChange`.
  - A blur takes its `size`, a mask its `center` and `invert`, and a Gaussian Blur node its `blur_alpha`, from the `KindChange`.
  - Only a tool takes `multiply_by_mask`: not a mask, the MediaIn node or the MediaOut node (`Tool::multiplies`).
  - Why: the names in the request are then those of the model. Each name has one field, and thus one text in the schema and in `--help`.
- `ops::picture::composition_checked` checks the names, the joins, the loops and each node (`ops::picture::node_checked`). It is part of `ops::picture::checked`.
- The keyframes of a node are in its `keys`, one `EffectKeys` for each `EffectValue` with keyframes.
  - The trait `effect_keys::Keyed` holds the keyframe work: read, write, sample, split, hold, scale, retime and retarget.
  - An `Effect`, a `Node`, a `ShadingElement`, a `Pattern` and a `Title` have it.
  - An `Effect` and a `Node` give only the slots of their values (`Keyed::read_point`, `Keyed::write`). Why: then one copy of the keyframe work serves both.
  - The functions of `Picture` that work on keyframes do not change the keys of the nodes. Why: the keys are on frames of the file, and a trim or a speed change keeps those frames.
- `picture.clear` of all the tools keeps the composition. `PictureTool::Composition` takes it off.
- The draw of a composition is in [export](export.md#compositions).

## Motion paths

- Each `Pattern` of a Tracker holds its motion path in `Pattern.path`, a `MotionPath`. Without a path, the pattern is at its own box.
  - Why: the Tracker node holds its tracking data ([spec](../spec/compositions-page.md#the-tracker)). Thus the paths go with the node: in a copy, at a removal and in an OTIO file.
  - Only a clip of footage, a still or an image sequence takes paths (`ops::motion::takes`): not titles, generators, compound clips or sound. `ops::motion::violation` refuses a path on another clip.
- A `MotionPath` tells where one thing of the source picture is on the frames of the file of the clip: its box. It holds its samples.
  - A path that `motion.find` made also has its `Subject`, for example `Face` ([analysis](analysis.md#subjects)). Without `replace`, `motion.find` refuses a Tracker with patterns of that subject.
    - With `replace`, the patterns of that subject stay.
    - A found thing that such a pattern already follows gets no second pattern (`same_thing`). Its samples go into that path (`merged`).
    - Between the first and the last new sample, the path keeps only the new samples. Outside them, it keeps its old samples.
    - Thus a second find adds the new things, and a kept pattern follows its thing on the frames of the new find.
  - A path that `motion.track` made has `tracked`. A later track of the same pattern writes its samples again.
  - `MotionPath.tracks` holds the parts that a track found. Each frame in them is a point of the path, and each end of a part has a sample.
    - Why: a path keeps fewer samples than a track finds. The parts tell a tracked frame from a frame of a gap.
    - `MotionPath::add_track` joins a new part to the parts that it touches.
    - `motion.track` keeps the samples that `motion::simplified_between` keeps. It keeps the ends of each part and of each gap with bends.
  - `MotionPath.bends` holds points with no frame. A bend is in a gap: two samples next to each other, with frames between them and no tracked frame (`MotionPath::is_gap`).
    - On the frames of a gap with bends, the box goes at an even speed along the lines through them (`motion::along`). The size and the turn go in a line.
    - `MotionPath::tidy` takes away the bends of a gap that an edit closed, and the tracked frames outside the path.
- A `PathSample` holds the `frame` of the file, the `center` and the `size` of the box as fractions of the source picture, and the `rotation`.
  - The `frame` goes at the frame rate of the file. It counts from the frame where `source_in` counts from. `FileClock::file` takes a source frame to it.
  - Why: a thing is at one place on a picture of the file, at any speed that plays that picture. A track and a find look at each frame of the file.
  - Thus a trim, a slip, a split, a copy and a speed change do not change a path. A new frame rate of the timeline does not change it.
  - `shift_source` moves the samples when the limits of a subclip change (`ops::motion::shift`). The step in frames of the file is the step of `source_in` at the rate of the file, rounded.
- `MotionPath::area_at` gives the `motion::Area` on a frame.
  - A path lasts from its first sample to its last. Before and after them it has no box. Between two samples, the box goes in a line.
- `MotionPath::base_at` gives the box of a pattern on a frame.
  - On a path with `tracked`, it gives the first or the last sample outside the samples (`MotionPath::held_at`). Other paths use `area_at`.
  - Why: a tracked window holds its first and its last place. A Magic Mask stroke ends where its thing goes off the picture.
- A path is not keyframes. Why: a new path must not remove the keyframes that the user set.
- `MotionPath` compares its samples by their place in memory first. Its debug text gives only the counts of its samples, parts and bends ([export](export.md#placed-pictures)).
- `ops::motion` holds the edits: `motion.add`, `motion.set`, `motion.remove`, `motion.find` and `motion.track`. `motion.list` reads the patterns and their paths.
  - Each request names the clip and the Tracker node. `motion.set` and `motion.track` also name the pattern, from 1.
  - `motion.add` adds a pattern with a path. `motion.remove` takes the path off a pattern, and the pattern goes back to its own box.
  - `motion.set` removes a range of samples first (`motion::clear`). Then it puts the new samples on their frames (`motion::put`). A pattern without a path gets one.
    - Before the removal, a tracked frame next to the range gets a sample at its place (`MotionPath::pins`). The range also cuts the parts (`MotionPath::clear_tracks`).
    - Then `bends` takes the place of all the bends of the path.
  - `comp.set` with a box and a `frame` changes the path of the pattern on that frame. Off the path, it changes the first or the last sample.
    - It also puts the samples next to that frame on the path, at their places. Why: then no other frame of the path moves.
  - `comp.set` with `pattern_trim` takes samples off the path. With no sample left, the pattern has no path.
  - A path keeps one sample at least.
- A Tracker has at most `Tracker::PATTERNS_KEPT` patterns. A path has at most `SAMPLES_KEPT` samples, `TRACKS_KEPT` parts and `BENDS_KEPT` bends.
- The track of a grade window (`WindowTrack`) has at most `MATRICES_KEPT` matrices. `ops::grade::checked` refuses a longer list.
- A gradient window (`WindowShape::Gradient`) has no track. `ops::grade::checked` and `grade.window.track.set` refuse one.
- A grade window has at most `MOVES_KEPT` Frame mode keyframes (`WindowMove`). `ops::grade::checked` refuses a longer list.
- `motion::samples_problem` is the check that the requests, `ops::paste`, `ops::picture::checked` and `validate::violations` share. `motion::parts_problem` checks the parts and the bends in the same places.
- An OTIO file keeps the paths in the `Picture` of the `vidcut` metadata of the video item, on the same frames of the file.
  - An import reads the picture back only when `ops::picture::checked` accepts it (`our_picture`).
  - An import at another frame rate keeps the samples as they are. Why: the frames of a file do not change with the frame rate of the timeline.

## Audio track layers

- `Track::clips` is the bottom layer of a track. `Track::layers` holds the layers above it on an audio track, the lowest first ([spec §9.5](../spec/audio-page.md#95-audio-track-layers-pp-37553757-38363837-3854-38883889)).
- `Track::every_clip` gives the clips of all layers. `Track::end`, `Project::any_clip` and the checks of used media use it.
  - `otio::used_media` uses it, so a bundle also copies the media of the clips above.
  - `ops::linked::end_lone` and `Project::free_link` use it, so a clip on a layer keeps its link.
- The edits of the bottom layer use `Track::clips`, as on a track with no layers. `ops::clear_range` cuts only the bottom layer.
- `ops::shift_from` also moves the clips above that start at or after its frame (`ops::layers::shift`).
- The ripple trims also move the clips above across the trim point (`ops::layers::spanning`). A move of one before frame 0 refuses the trim.
- The ripple deletes and the closed gaps move the clips above from the start of the removed span (`ops::layers::close`). A move of one before frame 0 refuses the delete.
- `edit.overwrite` and `edit.paste` with `layered` keep the audio tracks before the edit (`ops::layers::before`).
  - After the edit, `ops::layers::lift` gives each audio track its clips back. Then `ops::layers::put` puts each new clip on a layer.
  - `ops::layers::put` uses the layer above the highest layer with a clip in the span. It adds a layer on top when it is necessary.
- `ops::layers::settle` runs after each request of the editor.
  - It removes the empty layers and the layers of a video track.
  - A clip that overlaps an earlier clip of its layer goes on a new layer just above.
- `edit.trim` with `layered` also keeps the audio tracks before the edit.
  - After the trim, `ops::layers::trimmed` finds the clips that the trim cut or removed, next to a clip that grew.
  - It puts each of them back whole with `ops::layers::put`, above the grown clip. A clip that a ripple only moves keeps its layer.
- `ops::layers::raise` takes a clip off its layer and puts it back with `ops::layers::put`.
  - With `keep_row`, the clip goes back on its own layer. The clips that it meets there go to a layer above with `ops::layers::put`.
- `editor::mutate` lets the other edits act on a clip of an upper layer.
  - For a request that names the clips of one upper layer, `ops::layers::swap_in` makes that layer the only layer of its track.
  - It reads the clip fields of the request only (`CLIP_KEYS`). A request with clips of two layers of one track is refused.
  - A request that changes the open timeline makes no swap (`touches_timelines`). The parent timeline then keeps its layers.
  - `editor::query` reads a copy of the project with that layer swapped in (`ops::layers::swapped`). `edit.copy` and the queries find the clip there.
  - After the edit, `ops::layers::swap_out` puts the layers back. A layer that the edit added goes just above the edited layer.
- `ops::layers::flatten` cuts each clip where the layers above cover it (`ops::layers::showing`).
  - The first piece of a clip keeps its id and its link.
  - Only the transitions whose clips keep their edges stay.
- `ops::layers::flattened` gives the render a copy of the project with the heard pieces as the bottom layer, in the compound clips too.
  - Its one layer above holds the pieces of the lower clips under the fades of the upper clips. Two fade spans of one clip that overlap make one piece (`fade_spans`).
  - `render::row_lanes` plays that layer. `render::under_fades` gives each piece `Curve::Under`, which is 1 less the gain of the fade above.
  - `Curve::Under` also tells the clip above. `render::edges_gain` gives 1 less the product of the fade gains of that clip.
  - `render::plan_lanes` plays this copy after `ops::nested::lowered`. Playback, scrub and the export use it.
- `editor::resolve_any_clip` finds a clip of an upper layer by its id, or by the time where it shows. `edit.delete`, `edit.raise` and the selection use it.
- `validate::violations` refuses layers on a video track, an empty layer and an overlap in a layer.
- In the GUI, `Options::layered` holds the mode and `Options::layers` holds the view.
  - `Rows::layered` tells a drop and a paste on the Audio page to layer. On the Edit page, only a drop into the drop row layers.
  - `Workspace::linked` adds `layered` to each `edit.trim` request while the edits layer.
  - With `Rows::layers`, each audio track has a row for each layer, the bottom layer last, under an empty drop row (`layer_row`, `in_drop_row`).
  - With the layers hidden, `paint::track` paints the parts of the upper clips that show over the bottom clips. `shown_hit` hits them first.
  - `raise_preview` sends `edit.raise` for a drag into the drop row or of an upper clip. It keeps the row of the clip with the layers shown.
  - While the edits layer, it also does so for a drag of an audio clip with no link on the same track (`raises`).
  - With the layers hidden, it also does so for a covered bottom clip.
- `otio::export_with` writes the tracks of `ops::layers::heard`, which cuts each track as Flatten does.
  - `ops::layers::rows` gives each layer of a track as a track. The export writes them in the `layers` key of the `vidcut` metadata of the track.
  - The import reads them back (`ImportedClip::layer`, `put_imported`). `otio::unheard` gives the note of the export.

## Ducking

- A track can carry a `Duck` ([spec D76](../spec/audio.md#decisions)). It holds `on`, its `sources` by track id, the Duck Amount, the four times, `detect` (`DuckDetect`) and `threshold_db`.
- Each value is left out at its usual value. `on` is written only when it is off.
- `track.set` takes a `DuckSet`. Its fields replace their own (`duck::patched`). A new `Duck` takes `duck::default_sources`. `all_other_tracks` sets `duck::other_tracks`.
- `duck::checked` is the check that `track.set`, `validate::violations` and the import of an OTIO file share.
- `duck::patched` sets a value past an end of its range to that end (`duck::limited`). A value that is not a finite number is refused.
- An import sets the values of a `Duck` in the same way (`Duck::clamped`).
- `ops::remove_track` renumbers the tracks. Then `duck::renamed` moves the sources to the new ids, and drops the removed track.
- An OTIO file carries the `Duck` in the `vidcut` metadata of its track. An import drops the sources that its tracks do not have (`duck::tidy`).
- [export](export.md#sound) tells how the ducking plays.

## Track equalizer

- A track can carry a `TrackEqualizer`. It holds `on`, the `EqType`, six `EqBand` values as a clip equalizer has, the slopes of the pass filters and `gain_db`.
- `track.set` takes a `TrackEqualizerSet`. Its fields replace their own (`equalizer::track::patched`).
  - Its `preset` comes first. `equalizer::track::preset` gives the values of an `EqPreset`.
- `Curve::stages` of a `TrackEqualizer` ends with a flat stage for `gain_db`.
- A Q goes to a whole step, and the band keeps the Q of that step (`equalizer::track::stepped`). `patched` and the Equalizer window both use it.
- `equalizer::track::problem` is the check that `validate::violations` and the import of an OTIO file share.
- An OTIO file carries the `TrackEqualizer` in the `vidcut` metadata of its track.
- [export](export.md#sound) tells how it plays.

## Track pan

- An audio track has a `pan` and a switch, `pan_on`, as a clip has. `Track::heard_pan` gives 0 when the switch is off.
- `track.set` sets a pan past -100 or 100 to that limit with `keyframes::clamped_pan`, as `clip.set` does. A pan that is not a finite number is refused.
- An OTIO file carries `pan` and `pan_on` in the `vidcut` metadata of its track. An import also sets a pan past -100 or 100 to that limit.
- [export](export.md#sound) tells how it plays.

## Track Dynamics

- A track or a bus can carry `TrackDynamics`. They hold `on`, an `Expander`, a `Compressor`, a `Limiter`, `makeup_db` and a `Sidechain`.
- `Sidechain` holds `on` and the `source` track or bus of the Compressor. `Sidechain::source` gives the source only when `on` is on.
- `Expander` is an Expander or, with `gate`, a Gate. A bus refuses `expander.on` (`dynamics::check_bus`, `dynamics::bus_problem`).
- The compressor of a clip is a `ClipCompressor`: a `Compressor` and the `makeup_db` of the clip.
- `track.set` and `bus.set` take a `TrackDynamicsSet`. Its fields replace their own (`dynamics::patched`, `dynamics::patched_bus`).
  - Its `preset` or `user_preset` comes first. `dynamics::preset_for` and `dynamics::user_to_dynamics` keep the `Sidechain` and keep Expander off on a bus.
  - User presets (`DynamicsUserPreset`) live as TOML files in `dynamics::presets_dir` (`dynamics::save_user_preset`, `dynamics::delete_user_preset`).
  - `dynamics::checked_source` checks track sources. `dynamics::checked_bus_source` checks bus sources against tracks and other buses.
  - `ops::buses::order` checks bus outputs and bus sidechain edges together to prevent routing cycles.
  - `validate::violations` checks stored track and bus sources with the same functions.
- `ops::insert_at` and `ops::remove_track` renumber the tracks. Then `dynamics::renamed` moves track and bus sources to new ids, or clears them.
- An import of an OTIO file clears any `Sidechain` whose source is missing (`dynamics::tidy`).
- `dynamics::problem` and `dynamics::bus_problem` are the checks that `validate::violations` and OTIO import share.
- An OTIO file carries track `TrackDynamics` in track metadata and bus `TrackDynamics` in timeline bus metadata.
- [export](export.md#sound) tells how they play.

## Track Dialogue Leveler

- An audio track can carry a `DialogueLeveler`, as a clip can. A track with none has it off.
- `track.set` takes a `DialogueLevelerSet`. Its fields replace their own (`leveler::patched`).
- `leveler::on_track` refuses it on a track or in a project of more than `TRACK_CHANNELS` channels. `leveler::fits` is the same test for the plan and the strip.
- `leveler::problem` is the check that `validate::violations` and the import of an OTIO file share.
- An OTIO file carries the `DialogueLeveler` in the `vidcut` metadata of its track. `otio::unheard` gives the note of the export.
- [export](export.md#sound) tells how it plays.

## Clip Reverb

- The sound of a clip can carry a `Reverb`. A clip with none has no Reverb.
- `clip.set` takes a `ReverbSet`. Its fields replace their own (`reverb::patched`). With no Reverb before, they replace those of `reverb::first`.
- `reverb::check` refuses a value outside its range. `reverb::problem` is the check that `validate::violations` and the import of an OTIO file share.
- On a track of more than `MOST_CHANNELS` channels, `clip.set` refuses a change that leaves the Reverb of a clip on. It takes the switch off. Paste Attributes does not give such a clip a Reverb.
- `reverb::room_size` and `reverb::room_ratio` give the values that the window shows.
- An OTIO file carries the `Reverb` in the `vidcut` metadata of its clip. Its export tells that other editors do not hear it (`otio::unheard`).
- [export](export.md#sound) tells how it plays.

## Looks

- Looks are named styles ([spec D71](../spec/subtitles.md#decisions)). They are not in the project.
- `looks::Styled` is a `SubtitleLook` (a `SubtitleStyle` with `chars` and `lines`) or a `TitleLook` (a `Title` without its text: `TitleLook::of`, `TitleLook::on`).
- `looks::checked` runs each look through the check of its kind (`checked_style`, `ops::titles::checked`).
- `looks::built_in` holds the built-in looks. The user's looks are TOML files under `looks::dir`, one folder for each `LookKind`.
- `looks::read` lists the looks of a folder. A file that fails to parse or check goes in `Listing::refused`, with the reason.
- `looks::save` and `looks::delete` refuse built-in names. `looks::find` looks up a name in any case, built-in looks first.
- The editor reads looks through `Env::looks`, which only `AvEnv` fills. Thus tests give their own folder.
- `looks.list`, `looks.save` and `looks.delete` are projectless. `track.set`, `titles.add`, `titles.set` and `subtitles.transcribe` take a `look` by name.

## OpenTimelineIO

```mermaid
flowchart LR
  project["Project"] -- "otio::export" --> doc["OTIO document"]
  doc -- "export::timeline" --> plain[".otio"]
  doc -- "bundle::write<br>media copied in" --> bundles[".otioz zip<br>.otiod folder"]
  plain -- "Env::open_timeline" --> file["TimelineFile"]
  bundles -- "Env::open_timeline<br>bundle::open unpacks" --> file
  file -- "otio::import" --> imported["otio::Imported"]
  imported -- "timeline.import<br>project.create from" --> project
```

- `export.start` to an `.otio`, `.otioz` or `.otiod` path writes the timeline, or the range given. `otio::export` builds the document, and `export::timeline` writes it.
- A file that vidcut wrote of a whole timeline holds the rest of the project too (`otio::holds_project`). `editor::open_otio` gives it back.
- The file of another editor goes into the project (`timeline.import`), or into a new project (`editor::project_from_otio`).
- [spec D40](../spec/interchange.md#decisions) tells why, and has the conventions.

**Bundles** (`bundle::plan`):

- A bundle holds `content.otio`, `version.txt` in a zip, and the media used under `media`, as the adapters of OpenTimelineIO lay them out.
- The media used include the media that compound clips play (`otio::used_media`). They are whole and uncompressed.
- A bundle holds no LUT file. Each LUT of a media item or of the settings keeps its path.
- In a file name under `media`, `_` replaces each character that some file systems refuse. An image sequence keeps one name pattern, in its files and in the timeline text.
- In the kept `Stack` of a compound clip, a reference to a file that the compound clips play also points into `media` (`otio::same_media`). Other references keep their URLs.
- `bundle::open` unpacks an `.otioz` into a folder named after it, or into `unpack`. It keeps files whose CRC-32 matches.
  - It refuses a symbolic link in the zip, media over a size limit, and a file whose length differs from its declared size.
  - Anything in the way is an error, a symbolic link at the destination too.
- `bundle::write` moves the old `.otiod` folder aside before the new folder takes its place.

| vidcut | Written as |
|---|---|
| video track | a `Video` track, disabled with its video off |
| audio track | an `Audio` track, disabled when muted |
| audio track layer | a `Track.1` in the `layers` key of the `vidcut` metadata of its track; the track holds the clips that play |
| link group | one `Link Group ID`, the link number, on each clip of a group with more than one clip in the file (`ties`) |
| clip | `Clip.2`, its source range from the media's start timecode; the start has the clip's `phase` as a fraction of a frame |
| media | `ExternalReference` by plain path, relative in a bundle; a still one frame long, its clips from source 0; an image sequence an `ImageSequenceReference` at its rate |
| Clip Color | the item's `color` |
| title | a `Clip.2` of a `GeneratorReference` in Resolve's shape (`otio::titles::reference`, [spec D67](../spec/titles.md#decisions)) |
| generator | a `Clip.2` of a `GeneratorReference` in Resolve's shape (`otio::generators::reference`, [spec §8.17](../spec/generators.md#817-generators-p-766)) |
| clip with no media | a `Clip.2` of a `MissingReference` on its track, with the kept `Channels`. A sound transition is written as on other audio clips (`transitions::head`, `transitions::tail`) |
| markers | the top-level stack's, with their lengths |

The metadata:

| Metadata | Holds |
|---|---|
| `vidcut` on clips, for the sound | `stream`, `channels`, `gain_db`, `muted`, `pan`, `pan_on`, `equalizer`, `dialogue_leveler`, `compressor`, `noise_reduction`, `reverb`; `gain_keys` and `pan_keys` from the item's first source frame |
| `vidcut` on clips | `clip`, `media`, `color`; `source_in`, `phase`, `skip` and `sections` of stills and speeds; a title's `Title`; a placed or compound clip's `Picture`, with the motion paths of its composition, read before Resolve's effects |
| `vidcut` elsewhere | track settings and `name`; marker id and `color`; the timeline's `fps`, `marks` and, when whole, `project` (`ProjectMeta`, with the subtitle tracks) |
| `Resolve_OTIO` on clips | `Link Group ID`, `Channels`; volume with `Key Frames` and the fades (`effects::sound`), pan with `Enabled` and `Key Frames`, and equalizer (`effects::sound`); `Media In` on reversed clips |
| `Resolve_OTIO` on placed clips | Transform, Cropping, Dynamic Zoom, and Retime and Scaling with the `scale` of `ClipScaling` (`otio::picture`), in place of carried ones; `ClipRetime` on clips via `picture::take_retime` and `picture::with_retime` |
| `Resolve_OTIO` on compound clips | a `Sequence ID`, kept or made from the compound's content |
| `Resolve_OTIO` on tracks | `Locked`, `SoloOn` and `Audio Type` (`audio_type`). A type that writes `Unsupported` keeps its `TrackFormat` in the `vidcut` metadata as `format` |
| `Resolve_OTIO` on markers | `Note` |

- Other editors read the `Resolve_OTIO` metadata.
- `Channels` names each channel of a sound clip by the sound track of the file and the channel in it (`MediaInfo::sound_track_of`).
  - An import reads the `vidcut` `stream` and `channels` first. Else it reads `Channels` back (`MediaInfo::of_sound_track`).
- An import extracts `ClipRetime` on non-block video clips (`picture::take_retime` into `ImportedClip`), and reads placed effects as `Picture` (`picture::take`).
  - This occurs when the clip has no `vidcut` picture, and the parameters and keys fit the model.
  - A Resolve effect is an OTIO `Effect.1` with the `effect_name` `Resolve Effect`. Its `Resolve_OTIO` metadata holds `Effect Name`, `Name`, `Type`, `Enabled`, `Display Type` and `Parameters`.
  - A parameter has `Parameter ID`, `Parameter Value`, `Default Parameter Value` and `Variant Type`. It can have `minValue`, `maxValue` and `Key Frames`.
  - `Key Frames` maps each keyframe time, a frame count as a string, to its `Value` and `Variant Type`, and optional `InBez` and `OutBez`.
  - `effects::read` keeps an effect that is on when a parameter or a keyframe is off its default (`in_use`). It keeps a Dynamic Zoom that is on.
  - `picture::read_keys` reads the keys of one parameter. When the X and the Y of the zoom or of the position both have keys, the keys must be on the same frames (`merge`).
  - `picture::read_point_keys` reads the anchor point, a `POINTF`. Keys with Bezier handles do not fit.
  - The center and the scale of Dynamic Zoom need exactly two keys (`ends`). The earlier key is the start box.
  - The export writes the keys of each keyed value in the `Key Frames` of its parameter, and the anchor point keys without handles.
  - `Effects::written` moves the times of the kept effects by `Effects::from` less the first source frame of the written item.

Import:

- `otio::import` also takes `Clip.1`, and float rates, snapped (`rational`).
- It takes media named by a `file` URL; a plain, Windows or relative path; or the `Media Url` of an offline `MissingReference`. `locate` gives no path for other schemes.
- A clip of media at another frame rate keeps the fraction of its source start as its `phase` (`at_project_rate`).
  - The `phase` is a whole number of steps between the two rates, as in an edit from marks.
  - A clip in reverse or with speed keyframes gets the `phase` only from the `vidcut` metadata.
- Each track of the file is one track: the video tracks become V1, V2, …, and the audio tracks A1, A2, ….
- A file with no audio tracks gives each picture clip its linked sound clips (`linked::with_sound`).
- Names other than the defaults (`default_track_name`) name tracks. Markers on tracks and the stack become timeline markers; markers on clips become `Clip::markers`.
- Nested tracks, unknown items, clips with no reference and clips that overlap are left out, with a warning.
- A clip with no media on its track comes from two items (`plain_reference`, [spec D40](../spec/interchange.md#decisions)):
  - a multicam `Stack` with no angle of vidcut;
  - a `MissingReference` with no `Media Url`.
- A clip keeps only the frames inside its media, at its speed and direction. A warning tells how many frames went.
- `Project::tied` finds the other clips of a link group (`Clip::tied_with`): the clips with the same `Clip::link`.
  - A link group joins a picture clip and its sound clips. It also joins the picture and the sound of a compound clip, and the parts of a clip with no media.
  - The clips of a group can differ in place and length. Why: a J/L cut is such a group.
  - `Project::free_link` gives a number that no clip of the timeline has.
  - `linked::Relink` gives new numbers to the links of pasted, spread and imported clips. It keeps a number that no clip of the timeline has. Thus they do not join a group of the timeline, and a round trip keeps the numbers.
  - An import keeps the link groups of the file. In a file with no link groups, a sound clip links to the picture clip of the same media, start and length.
  - `linked::link_blocks` links the picture and the sound of a compound clip from a file with no link groups. They need the same sequence, start, length, source start and speed.
- `ops::linked` makes an edit act on each part ([spec D40](../spec/interchange.md#decisions)):
  - `linked::parts` selects one part as the lead: the part on V1, else the part that the request names.
  - `linked::take` removes the other parts before the edit, so `follow::follow` does not move them.
  - `linked::put` writes them back. Each part moves and changes by the same amount as the lead.
  - A move to another track gives each part a new track: the same count of tracks of its kind (`track_shift`, `shifted`). A part on a locked track stays.
  - `linked::split_main` splits each part before an insert on V1, so that the sound keeps its place under the picture.
  - The GUI sends one lead for a selection that holds two parts (`linked::leads`, `edits::Plan::new`), because each part acts on the other parts.
    - With Linked Selection off, it sends each selected clip, because each clip acts alone.
  - `linked::with_sound` puts the sound of each placed picture on the audio track of the same number, and each next stream on the next audio track. It writes over what is there, and links the clips.
    - `Source::sound_rows` gives the track of a sound track of the source, or leaves it out. The editor makes it from `source_tracks` (`source_rows`).
    - `Source::lead_sound` is the sound track of a clip with no picture. It is the first sound track that is on.
    - `Source::fixed_tracks` leaves out a sound track whose track is not there, except A1. It comes from `Env::create_tracks_on_edit`.
    - Why one place: each edit puts its sound with `with_sound`. Thus the source controls act on each edit in the same way.
    - `SourceControls` holds the source controls of the GUI. `edit_tracks` gives the `source_tracks` of an edit, and `rows_of` gives the row of each control.
      - `SourceControls::rows` holds the places among the sound tracks of the source, not tracks of the timeline. Why: a new target track then moves the rows together, and no two meet.
    - `ops::append_block` calls `linked::with_sound_around`. It does not write over a clip ([spec §7.2](../spec/edit-functions.md#72-edit-functions)).
    - `fit_around` starts the sound after a clip at its first frame, and stops it at the next clip. `Clip::move_head` keeps it in sync. When no part fits, the edit fails.
    - `above_main_row` gives the track of sound alone in an append: the audio track after the last one with sound linked to V1.
  - After an edit function, `editor::moved_to` gives the end of the new clips, and the GUI seeks there.
  - `linked::sounds` gives the linked sound clips of a picture clip. The sound requests, the Inspector and the clip menu use it. Why: a picture clip has no sound of its own.
  - `follow::follow` moves a clip that is linked to a V1 clip by the change of the start of that clip. Thus a J/L cut keeps its offset.
  - `linked::link` gives the clips one new link number. It writes `linked_at` on each clip: `start` less `source_in`. `linked::unlink` takes the link and `linked_at` of each clip away.
  - `linked::end_lone` ends each group with one clip left. The editor calls it after each request. Thus an edit that cuts one clip of a group leaves no group of one clip.
  - `linked::alone` takes the named clips out of their groups for one edit, then gives the links back.
    - The requests with `alone` use it (`linked::apart`). Thus each edit acts on the named clips only, and no edit function needs a second form.
    - The other clips of those groups off Track 1 leave the timeline for the edit. Then they go back to their places.
    - Why: they must not follow Track 1 ([spec D21](../spec/timeline.md#decisions)). Thus a picture on Track 1 moves or slides apart from its sound.
    - A clip that goes back onto another clip goes to the next free track of its kind (`follow::settle`).
    - `edit.roll`, `edit.roll_to_playhead` and `edit.slide` also name the clips beside the clip (`linked::touching`). Their sound does not change either.
  - `linked::offset` gives the sync offset of a clip. It compares the clip with a linked clip of the other kind.
    - A sound clip compares with the first picture. A picture compares with the first sound clip that is out of sync with it.
    - The offset is the frames between the start of each clip, less the frames between their source starts. With `linked_at`, the same difference at the time of the link is taken away. Why: the offset counts from the moment of the link.
    - Without `linked_at`, only clips of the same media have an offset. A clip with a speed change has none.
    - `conform::clip` changes the frame rate of a clip. It also writes `linked_at` at the new rate, and keeps the time that the clip moved since the link. Thus a clip in sync stays in sync.
    - `linked::offsets` gives the offset of each clip of the timeline in one pass. `clip_json` writes it as `sync`.
  - `linked::resync` slips or moves the clip, or the other clips of its group that are out of sync with it, by their offsets. Each part acts alone.
    - `linked::others` gives the other clips only for a clip with an offset. Thus the four fixes go with the offset.
    - `linked::fixes` tells which of the four fixes a clip takes. `linked::resync` refuses the others.
  - With `timecode` (Resync Clip), `linked::resync` moves the clip by `move_clips` in overwrite mode. Its linked clips go with it.
    - `linked::timecode_offset` is the source timecode of the first frame, less the timeline timecode of the clip start.
    - `linked::timecode_target` picks the clip that is off: from the selected clips, else from the clips at the playhead on unlocked tracks. The GUI turns Resync Clip on with it. `edit.resync` without `clip` uses it too.
    - Why a move and not a slip: Resolve keeps the source start and the length.
  - `edit.split` with `alone` uses `linked::apart` too. `split_at` gives the part after the cut no link, because the clip has none during the edit.
  - The OpenTimelineIO export writes `linked_at` in the vidcut metadata of each clip, and the import reads it back.
- `clear_range` keeps the link groups of the clips that it cuts:
  - A clip that loses its head keeps its group.
  - The right piece of a middle cut can match a piece on another track: the same media, start and source start. It then takes the group of that piece (`piece_link`).
  - A right piece that matches no piece is alone in its group. `linked::end_lone` then ends that group.
  - Why: an overwrite over the tracks of a linked pair keeps the pieces of the pair together.
- An import looks for media at the path, then by their last parts beside the file (`MediaRef::paths`). Then it looks by name in `search` and the folder of the bundle (`find_media`).
- It looks for the media of a compound clip in the same way.
- `edit.decompose` first takes the media that the compound clip already plays (`otio::same_media`: by path, then by a file name that no other of them has).
- `ops::compound::nest` stores one `Compound` in `Project::compounds` and puts picture and sound blocks that refer to it by `Clip::compound`.
  - `compound::nestable` leaves out the clips on locked tracks. The GUI uses it to grey New Compound Clip.
  - `with_sound` and `build` give the two blocks one link group. Every placement across timelines shares one canonical source of tracks, markers and format.
  - `stack_for` builds and memoizes an OTIO `Stack` on export from `Project::compound_tracks`. It keeps foreign metadata or offline contents in `Compound::kept_otio`.
  - `Compound::tracks` holds all tracks together. `picture_tracks` takes the video tracks, and `sound_tracks` takes the audio tracks.
  - Each track keeps its dissolves. `render::expanded` conforms cross-rate compounds first and plays those tracks (`inner_layout`).
  - `inner_layout` widens the compound clip to reach each dissolve that it shows a part of. `Shown` limits the track to the frames of the compound clip.
    - A stretch widens at its own speed (`at_own_speed`). Thus each stretch has both sides of a dissolve that crosses a speed change.
    - A forward picture stretch counts its reach from the exact source position of its ends. Thus a stretch that starts between two source frames keeps both sides.
  - `expanded` also widens it to reach a transition at its edge ([export](export.md#placed-pictures)).
  - A frozen compound clip on a frame of a transition holds the level of that frame (`held_on`).
    - `Shown::held` is the frame of the layout that each frame of the clip shows.
    - A compound clip on a side of that transition takes the frames and the held frame of the track around it. Thus the side shows on each frame of the frozen clip.
  - `ops::compound::nest_range` cuts every unlocked track at the two marks, and nests what is between them. A locked track stays whole. The lowest track with clips in the range becomes inner V1 or A1.
  - `pool_range` makes a `Compound` on a clone of the project, so the timeline does not change. `remove_pooled` marks it removed while placements still use it.
  - A pooled compound clip is a source of the edits (`Source::compound`), as a media item is.
    - `ops::compound::placeable` refuses a compound clip inside itself, an empty one, and one shorter than a frame of the timeline.
    - `marked` gives the part between its marks, and `host_span` converts that part to the timeline's frames.
    - `length` gives the length of a compound clip: `Compound::frames`, or the end of its timeline while it is open.
      - `marked`, `set_marks`, `compound_context`, `render::compound_tape` and the Source viewer use it.
      - `marked` keeps the marks inside that length. Why: a timeline that grew while open can be cut back before the close.
    - `close_one` keeps the marks of the open timeline in `Compound::marks`. Why: they are the source marks of the compound clip.
    - `ops::make_clip` makes the picture block. `with_sound` adds the sound block on the audio track of the same number, after the edit.
    - Why: then each edit, its ripple and its track rules come from one implementation for files and compound clips.
    - Each edit ends with `compound::landed`. Without `Source::decompose`, it calls `with_sound`.
    - With `Source::decompose`, the edit puts the clips inside, not the compound clip. `compound::spread_blocks` puts them, with `Lay::OnEdit`.
      - `Source::decompose` comes from the preference `editing.decompose_on_edit`, through `Env::decompose_on_edit`.
      - An edit that does not ripple gives the blocks to `spread_blocks` and does not put them on the timeline. Thus a gap inside leaves the clips under it.
      - Insert and Ripple Overwrite on V1 put the block in the space that they open. `landed` then takes the block away and calls `spread_blocks`.
      - `Source::inner_tracks` gives the track of a track inside. The other tracks inside go on the edit's track of their kind plus their number minus 1.
      - Two tracks inside on one track are refused. The empty audio tracks that the edit made go away.
      - A track inside with no clip in the marked part gets no track (`shows`). Thus it makes no empty track and needs no unlocked track.
    - `set_marks` writes the marks to the open sheet when the compound clip is open, else to `Compound::marks`.
  - `edit.copy` and `edit.cut` include transitive compound definitions (`copied_compounds`). `edit.paste` restores missing definitions as removed (`restore_copied`).
  - `ops::conform::clip` keeps conformed compound clips within their compound's frame limit (`fit_compound`).
  - `ops::compound::unnest` takes the blocks off the timeline. `spread` then puts all tracks for tied blocks, or only one part when alone.
    - Each track inside goes by the block of its kind: its track, its span and its parts. Why: the sound block can start or end apart from the picture block.
  - `spread` conforms `Compound::tracks` when needed. `target` gives the track of each inner track, for a compound clip made here and for an imported one.
    - `Lay::InPlace` adds a track where a clip is in the way. `Lay::OnEdit` writes over the clips, as an edit does.
  - `ops::compound::open_clip` and `ops::compound::open_pooled` check out a compound's inner tracks and `Compound::markers` into the editor sheet, refusing an already open sequence id.
    - Inner clips, transitions and markers get unique ids against active sheets and other compounds. An audio-only compound gets an empty V1 track while open.
  - `ops::compound::close` and `ops::compound::close_all` normalize tracks and check edits back into `Project::compounds`. Every placement reads that definition with no copy propagation.
  - `holds_compound`, `check_no_cycle`, `check_clips_no_cycle` and `otio::stack_holds_any` refuse placing, pasting or importing a compound inside itself or an open parent.
  - `Compound::markers` round-trips in OTIO under `metadata.vidcut.markers` so outer clip `Stack.markers` stay separate.
  - `render::expanded` adds each inner track's `volume_db` onto the outer track's `volume_db` (keeping `-100` silent via `validate::fader_silent`) and applies inner `solo`.

Modes:

- `ImportMode` is `new` (the default), `append`, `replace`, `compound` (`otio::as_compound`) or `media`. `flatten` decomposes compound clips.
- `new` makes a timeline named after the file, in the bin of the request, and opens it. A name that a timeline has is refused (`ops::timelines::free_name`).
- An empty timeline takes the start timecode and track settings of the file.
  - It takes the file's rate when it has its own settings, or when the project had no timeline before the import.
  - A timeline that the import makes from the open tracks (`Project::keep_sheet`) counts as no timeline.
  - Else the timeline keeps the frame numbers of the file (`frames_kept`, [spec §3](../spec/media-pool.md#3-media-pool-ch-34-pp-653675)).
    - The start timecode, the clips, the transitions, the markers and the keyframes keep their frames.
    - A clip of a video or sound file, and a compound clip, starts at the same time of its source. Its speed changes by the ratio of the two rates, so each frame shows the picture that the file gives for that frame.
    - A title, a generator and a still get no speed.
  - `at_project_rate` converts by time. The contents of a compound clip use it.
- `new`, `replace` and `project_from_otio` take a file with tracks and no clips, and make its tracks ([spec D40](../spec/interchange.md#decisions)). The other modes refuse it.
- Each audio track of the file stays, also with no clips. Thus an empty A1 stays in a round trip.
- A file that vidcut wrote brings its pool items (`join_pool`) into a bin named after it, with new ids, without proxies.

Kept data:

- `Kept` holds what vidcut does not model: the OTIO JSON as read. Copies share it. It is saved in the `.vidcut` file and written back.

| OTIO | Kept as |
|---|---|
| clip effects in use (`effects::read`) | `Effects` on the picture or `ClipAudio`. Keyframes stay on their source frames (the `from` field of `Effects`, set by `carry`), and fades stay at the clip's ends through splits; the clip volume's level is the gain |
| the `Key Frames` of the clip volume (`effects::gain_keys`) | `ClipAudio::gain_keys`, taken out of the kept effect (`effects::drop_gain_keys`) |
| the sound fades (`effects::sound_fade`) | `ClipAudio::fade_in` and `ClipAudio::fade_out`, taken out of the kept effect (`effects::drop_fades`) |
| the clip pan (`effects::pan`, `effects::pan_on`, `effects::pan_keys`) | `pan`, `pan_on` and `ClipAudio::pan_keys`, taken out of carried effects (`effects::drop_pan`) |
| `Transition` (`in_offset`, `out_offset`) | `Transition` (`before`, `after`), dropped by `transitions::prune` when it does not fit; dissolves, wipes and cross fades play ([spec D50](../spec/dissolves.md#decisions)) |
| `GeneratorReference` | a title when it is vidcut's or Resolve's Text, lower third or Scroll (`otio::titles::read`). A `Generator` when it is a kind that vidcut draws (`otio::generators::read`). Else `Generator::Carried`, a block that plays as a gap |
| nested `Stack` | `Compound` in `Project::compounds`, referenced by `Clip::compound` id; `edit.decompose` breaks it up |
| multicam `Stack`, or a `MissingReference` with no `Media Url` | `Generator::Carried` with a `MissingReference`: a block with no media that plays as a gap (`Clip::is_offline`). It keeps its `channels` (`keep_channels`) and its `Clip::link`. On an audio track, `Clip::is_sound_block` is true |
| `LinearTimeWarp`, `FreezeFrame` | `Speed`, written first among the clip's effects ([spec D48](../spec/editing.md#decisions)) |
| `TimeEffect` with `Key Frames` | `Speed`, a section for each key (`ramp`). It is written back while the sections stay, else made again (`ramp_effect`) |

Which kept transitions play (`otio::transitions`):

- On picture: an `SMPTE_Dissolve` whose editor metadata names no effect but a cross dissolve.
- On picture: an Edge Wipe with its angle, border, feather, color, ease and curve (`transitions::wipe_otio`). vidcut writes its wipes in this form.
- On sound: a cross fade (`AudioTransition`, `transitions::cross_fade_otio`, `transitions::audio_kind_of`) with +3, 0 or −3 dB, or a plain `SMPTE_Dissolve` at 0 dB. `transitions::cross_fade_curves` reads optional independent `fade in` and `fade out` curves.
- A transition plays only where its two clips cover its frames, and no other clip of the track reaches into them. Of two transitions that overlap, the first plays.

## Preferences

The file:

- Preferences are not in the project. They are in `preferences.toml` in the config dir (`preferences::path`).
- The file holds a `Preferences` with these sections: appearance, GPU, player, thumbnails, cache, proxies, render cache, transcripts, services, viewer and keys ([the disk cache limit](analysis.md#the-disk-cache-limit)).
- `ViewerPrefs.guides` (`Guides`, `Framing`) holds the framing aspect and the safe-area lines.
- `ViewerPrefs.scopes` (`Scopes`) holds which scopes of the viewer are on.
- `Preferences.keys` holds the keys in force of each `Action` whose keys are different from the table.
  - An action that is not in the section has its default keys, less the keys that an action of the section has. Why: a new default key of a later version does not make the file fail (spec §11).
  - An action with an empty list has no key.
  - A file that gives one key to two actions of the section fails to load.
- `Preferences.key_set` names the key set that the keys in force come from. It is left out for vidcut's own set (`key_sets::OWN`).
- `Preferences.favorite_effects` holds the starred effect, generator, transition, title and plugin keys of the GUI.
- No key of a service is ever in the file.

Requests:

- `preferences.get`, `preferences.set` and `preferences.reset` are projectless. Thus each door runs them in the same way.
- `preferences::load` leaves out a key that vidcut does not have. `preferences.get` names it in `ignored`, and the next write drops it.
  - The entries of a map, such as the languages of `transcripts.fillers`, are data, not keys. They stay.
- `preferences.reset` keeps the old file under the first free backup name (`preferences.toml.bak`, then `.bak.2` and on), then writes the defaults. Why: a second reset never replaces the backup of the first.
- `preferences.set` takes a `PreferencesPatch`, applies it (`Preferences::patched`), checks it, and replaces the file atomically.
- `keys.set` and `keys.reset` are projectless too. They change `Preferences.keys` through `Bindings`, which refuses a key that another action uses.
- The key set requests are projectless too:
  - `keys.sets` lists the built-in sets (`key_sets::built_in`) and the files in `keys` in the config dir (`key_sets::dir`).
  - The sets of other editors are data files in the `keys` folder of `vidcut-core`, in the same form as a set file. The build puts them in the program.
  - A set file holds one table, `keys`, in the form of `Preferences.keys`.
    - A key of a set file can also name Meta, the Control key of macOS. Why: one file serves all systems, and a preset can use Control on macOS.
    - On the other systems, `key_sets::parse` leaves out a key with Meta.
  - A set file also holds `base`, the built-in set that it changes (`KeySet::base`). The file leaves it out for vidcut's own set.
    - `keys.save` gives the new set the base of the set in its `from`. An import gives the base of the set that the file names.
  - `keys.export` and `keys.import` use the key file of other editors (`key_file`). `key_file::text` writes it, and `key_file::parse` reads it.
    - `key_file::text` names the base, and writes only the commands whose keys differ from the base. Why: the other editor then keeps the keys of that base for the commands that vidcut does not have.
    - `key_file` has a table of the commands of the other editor and the action of each. An action with two commands splits its keys by the default keys of each command.
    - An action that has no command is in a comment line of vidcut. Why: the other editor skips comments, and vidcut keeps all keys of its own files.
    - `key_file::parse` starts from the set that the file names, applies the listed commands, and keeps only the changes from the table.
    - An action with a command and no line keeps the keys of that set, also a key that a line gives to another action. Then the set lists both actions, and `Bindings::conflicts` gives the key.
    - The actions without a command follow the free-key rule of the set. Why: the other editor does not know them, as a later version of vidcut adds actions.
    - A file that names no set starts with no key for each command. Thus an export of a built-in preset gives the same keys as the built-in set.
  - `keys.use` copies the keys of a set into `Preferences.keys` and names the set in `Preferences.key_set`.
  - `keys.save` writes `Bindings::changes` into a set file and puts that set in force.
  - `Bindings::in_set` also resolves the set in force. Thus `Bindings::is_custom` tells a change from the set, and `Bindings::reset` puts back the keys of the set.
  - Why a copy in the preferences: the keys in force do not depend on a file that the user can delete or edit.
- `viewer.guides` changes the same `Guides` (`Guides::applied`). With no fields, it toggles the framing guides.
- `viewer.scopes` changes the same `Scopes` (`ScopesPatch`). With no fields, it tells which scopes are on.
- `effects.favorites` is projectless and adds, removes or toggles entries in `Preferences.favorite_effects` (`preferences::set_favorite_effects`).
- Code reads the file when it needs a value (`preferences::load`).
- A running GUI also watches the file (`Msg::PreferencesChanged`). It follows GPU decoding, the audio device, the memory budget of the player, the theme, the filler words and the render cache. It also follows the viewer guides, the viewer scopes, the favorite effects and the keys.

Reset:

- `reset` (`reset::plan`, `reset::run`) empties the config, cache and state dirs, except the paths that it keeps:
  - presets, themes, looks, `voices.json` and the LUT folder of vidcut (unless `saved`)
  - the downloaded models and kept paid replies (with `keep_downloads`)
  - the folders of playback files set as absolute paths (`PlaybackFiles`)
- It compares the paths after it resolves links (`dirs::canonical`). It does not follow a link to reach a kept path. When it removes a link, the folder that the link names stays.
- It refuses while another GUI runs (the registry). Why: that GUI keeps view settings and folders in memory, and writes them back.
- A folder that the reset cannot read fails the reset. The folder does not pass for empty.
- The GUI that asks for a reset drops its own view state to defaults first (`Workspace::forget_view_state`). Why: nothing that it writes during the delete brings old settings back.
  - When the reset is done, the GUI reads its view state from disk again (`Workspace::after_reset`).
  - When the reset fails or is refused, the GUI puts the old view state back (`Workspace::restore_view_state`).

## Speakers

- `Project::speakers` (`Speakers`) tells who speaks in the transcripts that the project uses.
- The transcripts are kept with the files, and number their own speakers. `Speech::speakers` names the run that numbered them.
- `names` names a person, and `colors` gives a person a color.
- `links` makes the speaker of a file (its voice: media, stream, number) a person other than the person of its run.
- `assigned` gives the words of a file between two times to a person. The last assignment comes first.
- All of these go through the history, as any edit does (`speakers.set`, `speakers.link`, `speakers.assign`, `speakers.match`, `speakers.reset`).
- `speakers.join` makes one person into another person everywhere (`Speakers::join`). The speakers and cues of the first person go to the other person.
- `speakers.match` matches speakers by voice signature (`voices::match_speakers`) against `voices::Library` and across clips, updating `links`, `names`, `colors` and unlocked cues.
- `speakers.reset` clears `names`, `colors`, `links` and `assigned` on `Project::speakers`.
- `voices.list`, `voices.rename` and `voices.remove` are projectless and edit `voices.json` beside `preferences.toml`. `voices.save` enrolls a speaker or media span into `voices.json` (`voices::Library::enroll`).
- A cue names its person by the same key (`Cue::speaker`). `Speakers::key_for` finds the person that a name names.
- Known Voices matched into a project use `voices::known_person` as their person key unless an existing person already has that name.
- Thus a name that is typed, or read from a WebVTT voice, becomes a new person only when no one has it.

## Validation

`validate::violations` lists what breaks the rules of the model:

- unique ids
- tracks named by place, with video before audio, and V1 present
- clips sorted, without overlap, on each track
- no sound and no sound settings on a video track, and a picture on each clip of a video track
- sources inside their media
- known media and bins
- gains in range
- titles on video tracks
- titles, subtitle styles, duckings and motion paths that their requests would refuse

It runs:

- when a file loads: the load fails
- after each edit: the edit fails as a vidcut bug, and nothing is saved
- when an OTIO file opens

## Code

- `crates/vidcut-core/src/model.rs`, `crates/vidcut-core/src/time.rs`, `crates/vidcut-core/src/store.rs`
- `crates/vidcut-core/src/fingerprint.rs`, `crates/vidcut-core/src/validate.rs`, `crates/vidcut-core/src/folder.rs`
- `crates/vidcut-core/src/keyframes.rs`, `crates/vidcut-core/src/place.rs`, `crates/vidcut-core/src/duck.rs`
- `crates/vidcut-core/src/motion.rs`
- `crates/vidcut-core/src/ops/`
- `crates/vidcut-core/src/otio.rs`, `crates/vidcut-core/src/otio/`
- `crates/vidcut-core/src/editor.rs`
- `crates/vidcut-core/src/subtitles.rs`, `crates/vidcut-core/src/subtitles/`
- `crates/vidcut-core/src/preferences.rs`, `crates/vidcut/src/preferences.rs`, `crates/vidcut/src/reset.rs`
- `crates/vidcut/src/bundle.rs`, `crates/vidcut/src/export.rs`, `crates/vidcut/src/env.rs`
