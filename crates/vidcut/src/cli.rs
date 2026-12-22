use std::io::Read;
use std::path::PathBuf;
use std::sync::OnceLock;

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use vidcut_base::{Error, Result};
use vidcut_commands::{Client, ClientKind, Envelope, ProjectCommand, Request};
use vidcut_json::{method_names, protocol_schema, resolve_ref};

const POSITIONAL: &[(&str, &[&str])] = &[
    ("keys.list", &["key"]),
    ("keys.set", &["action", "keys"]),
    ("keys.reset", &["action"]),
    ("keys.use", &["set"]),
    ("keys.save", &["name"]),
    ("keys.delete", &["name"]),
    ("keys.export", &["set", "path"]),
    ("keys.import", &["path"]),
    ("index.layouts.save", &["name"]),
    ("index.layouts.use", &["name"]),
    ("index.layouts.delete", &["name"]),
    ("probe", &["path"]),
    ("schema", &["method"]),
    ("project.create", &["path"]),
    ("project.open", &["path"]),
    ("media.add", &["paths"]),
    ("media.add_folder", &["path"]),
    ("media.get", &["media"]),
    ("media.details", &["media"]),
    ("multicam.layout", &["media"]),
    ("analyze.ducking", &["track"]),
    ("multicam.create", &["media"]),
    ("multicam.clip", &["media"]),
    ("multicam.cut", &["angle"]),
    ("multicam.switch", &["angle"]),
    ("multicam.smart_switch", &[]),
    ("multicam.remove", &["group"]),
    ("multicam.rename", &["group", "name"]),
    ("multicam.move", &["group", "bin"]),
    ("multicam.pick", &["media"]),
    ("multicam.set", &["group"]),
    ("multicam.place", &["group", "media"]),
    ("media.move", &["media"]),
    ("media.remove", &["media"]),
    ("media.relink", &["media", "path"]),
    ("media.rename", &["media", "name"]),
    ("media.subclip", &["media"]),
    ("media.subclip_set", &["media"]),
    ("media.set", &["media"]),
    ("media.marks.set", &["media"]),
    ("media.marks.clear", &["media"]),
    ("media.flags.add", &["color", "media"]),
    ("media.flags.clear", &["media"]),
    ("media.transcripts.list", &["media"]),
    ("media.transcripts.main", &["media", "transcript"]),
    ("media.transcripts.remove", &["media", "transcripts"]),
    ("media.words.set", &["media"]),
    ("models.check", &["model"]),
    ("proxy.generate", &["media"]),
    ("proxy.remove", &["media"]),
    ("cache.delete", &["what", "clips"]),
    ("cache.clear", &["projects"]),
    ("bins.add", &["path"]),
    ("bins.remove", &["path"]),
    ("bins.rename", &["path", "to"]),
    ("timeline.get", &["range"]),
    ("timeline.at", &["at"]),
    ("timeline.import", &["path"]),
    ("timeline.new", &["name"]),
    ("timeline.open", &["timeline"]),
    ("timeline.rename", &["timeline", "name"]),
    ("timeline.duplicate", &["timeline"]),
    ("timeline.delete", &["timeline"]),
    ("compound.open", &["clip"]),
    ("compound.close", &["to"]),
    ("track.add", &["kind"]),
    ("track.remove", &["track"]),
    ("track.move", &["track", "to"]),
    ("track.set", &["track"]),
    ("bus.add", &["format"]),
    ("bus.set", &["bus"]),
    ("bus.remove", &["bus"]),
    ("send.add", &["track", "bus"]),
    ("send.set", &["track", "bus"]),
    ("send.remove", &["track", "bus"]),
    ("insert.add", &["track", "effect"]),
    ("insert.set", &["track", "insert"]),
    ("insert.remove", &["track", "insert"]),
    ("insert.move", &["track", "insert"]),
    ("automation.list", &["track"]),
    ("automation.button", &["on"]),
    ("automation.add", &["track", "param"]),
    ("automation.set", &["track", "param"]),
    ("automation.remove", &["track", "param"]),
    ("automation.trim", &["track", "param"]),
    ("automation.nudge", &["track", "param"]),
    ("automation.draw", &["track", "param"]),
    ("automation.copy", &["track", "param"]),
    ("automation.cut", &["track", "param"]),
    ("automation.paste", &["track"]),
    ("automation.clear", &["track", "mode"]),
    ("automation.record", &[]),
    ("vca.assign", &["strip", "vca"]),
    ("vca.set", &["vca"]),
    ("clip.set", &["clips"]),
    ("clip.paste_attributes", &["clips"]),
    ("clip.remove_attributes", &["clips"]),
    ("registers.list", &[]),
    ("registers.save", &["slot"]),
    ("registers.paste", &["slot", "clips"]),
    ("registers.clear", &["slot"]),
    ("keyframes.list", &["clips"]),
    ("keyframes.add", &["clips"]),
    ("keyframes.add_audio", &["clips"]),
    ("keyframes.set", &["clips"]),
    ("keyframes.move", &["clips"]),
    ("keyframes.remove", &["clips"]),
    ("keyframes.copy", &["clip"]),
    ("keyframes.cut", &["clip"]),
    ("keyframes.reverse", &["clip"]),
    ("keyframes.scale", &["clip"]),
    ("keyframes.step", &["clip"]),
    ("keyframes.loop", &["clip"]),
    ("keyframes.paste", &["clips"]),
    ("markers.move", &["marker"]),
    ("markers.remove", &["marker"]),
    ("markers.set", &["marker"]),
    ("markers.export", &["out"]),
    ("subtitles.list", &["track"]),
    ("subtitles.add", &["text"]),
    ("subtitles.set", &["cue"]),
    ("subtitles.set_word", &["cue", "word"]),
    ("subtitles.move", &["cues"]),
    ("subtitles.remove", &["cues"]),
    ("subtitles.split", &["cue"]),
    ("subtitles.join", &["cues"]),
    ("subtitles.match_speaker", &["cue"]),
    ("speakers.set", &["person"]),
    ("speakers.join", &["person"]),
    ("speakers.match", &["media"]),
    ("voices.rename", &["voice", "name"]),
    ("voices.remove", &["voice"]),
    ("subtitles.import", &["path"]),
    ("subtitles.export", &["out"]),
    ("titles.list", &["track"]),
    ("titles.add", &["text"]),
    ("titles.set", &["clip"]),
    ("generators.list", &["track"]),
    ("generators.add", &["kind"]),
    ("generators.set", &["clip"]),
    ("adjustment.add", &[]),
    ("picture.get", &["clip"]),
    ("picture.set", &["clips"]),
    ("picture.clear", &["clips"]),
    ("picture.stabilize", &["clip"]),
    ("picture.analyze_lens", &["clips"]),
    ("picture.reframe", &["clips"]),
    ("raw.get", &["clip"]),
    ("raw.set", &["clips"]),
    ("raw.reset", &["clips"]),
    ("raw.sidecar", &["action", "clip"]),
    ("grade.get", &["clip"]),
    ("grade.set", &["clips"]),
    ("grade.clear", &["clips"]),
    ("grade.printer", &["color", "clips"]),
    ("grade.auto_color", &["clip"]),
    ("grade.qualifier.pick", &["clip"]),
    ("grade.add", &["add", "clip"]),
    ("grade.effect.add", &["kind", "clip"]),
    ("grade.effect.set", &["clip"]),
    ("grade.effect.key", &["at", "clip"]),
    ("grade.effect.reset", &["clip"]),
    ("grade.effect.remove", &["clip"]),
    ("grade.remove", &["node", "clip"]),
    ("grade.connect", &["node", "clip"]),
    ("grade.input.remove", &["node", "clip"]),
    ("grade.alpha.add", &["clip"]),
    ("grade.alpha.remove", &["clip"]),
    ("grade.copy", &["node", "clip"]),
    ("grade.paste", &["node", "clips"]),
    ("grade.share", &["node", "clip"]),
    ("grade.unshare", &["node", "clip"]),
    ("grade.shared.add", &["shared", "node", "clip"]),
    ("grade.shared.delete", &["shared"]),
    ("grade.apply", &["from", "clips"]),
    ("grade.ripple", &["node", "clip", "clips"]),
    ("grade.append_node", &["node", "clip", "clips"]),
    ("grade.swap", &["node", "with", "clip"]),
    ("grade.cleanup", &["clip"]),
    ("grade.keys.add", &["clip"]),
    ("grade.keys.set", &["clip"]),
    ("grade.keys.move", &["clip"]),
    ("grade.keys.remove", &["clip"]),
    ("grade.sizing.set", &["clip"]),
    ("grade.window.add", &["shape", "clip"]),
    ("grade.window.set", &["window", "clip"]),
    ("grade.window.remove", &["window", "clip"]),
    ("grade.mask.click", &["clip"]),
    ("grade.mask.paint", &["clip"]),
    ("grade.mask.set", &["clip"]),
    ("grade.mask.clear", &["clip"]),
    ("grade.mask.track", &["clip"]),
    ("grade.window.convert", &["window", "clip"]),
    ("grade.window.copy", &["window", "clip"]),
    ("grade.window.paste", &["clip"]),
    ("grade.window.track.set", &["window", "clip"]),
    ("grade.window.track.clear", &["window", "clip"]),
    ("grade.window.track.run", &["window", "clip"]),
    ("grade.window.move.add", &["window", "clip"]),
    ("grade.window.move.remove", &["window", "clip"]),
    ("gallery.remove", &["stills"]),
    ("gallery.move", &["album", "stills"]),
    ("gallery.export", &["path", "stills"]),
    ("gallery.import", &["paths"]),
    ("gallery.album.add", &["name"]),
    ("gallery.album.rename", &["album", "name"]),
    ("gallery.album.remove", &["album"]),
    ("color_group.add", &["clips"]),
    ("color_group.assign", &["group", "clips"]),
    ("color_group.unassign", &["clips"]),
    ("color_group.rename", &["group", "name"]),
    ("color_group.remove", &["group"]),
    ("color_group.collapse", &["clips"]),
    ("color_group.version.add", &["group"]),
    ("color_group.version.load", &["group", "version"]),
    ("color_group.version.rename", &["group", "version", "name"]),
    ("color_group.version.remove", &["group"]),
    ("color_group.version.next", &["group"]),
    ("color_group.version.previous", &["group"]),
    ("grade.version.add", &["clips"]),
    ("grade.version.load", &["clips", "version"]),
    ("grade.version.rename", &["clips", "version", "name"]),
    ("grade.version.set", &["clips", "version"]),
    ("grade.version.remove", &["clips"]),
    ("grade.version.next", &["clips"]),
    ("grade.version.previous", &["clips"]),
    ("grade.version.remove_unused", &["clips"]),
    ("grade.version.to_local", &["clips"]),
    ("grade.version.use", &["kind"]),
    ("grade.version.copy", &["to"]),
    ("gallery.apply", &["still", "clips"]),
    ("gallery.append", &["still", "clips"]),
    ("gallery.label", &["still", "label"]),
    ("gallery.memory.load", &["memory", "clips"]),
    ("gallery.memory.apply", &["memory", "clips"]),
    ("gallery.memory.copy", &["still", "memory"]),
    ("gallery.memory.to_still", &["memory", "album"]),
    ("gallery.memory.clear", &["memory"]),
    ("effects.add", &["clips", "kind"]),
    ("comp.add", &["clip", "tool"]),
    ("comp.set", &["clip", "node"]),
    ("comp.connect", &["clip", "node"]),
    ("comp.rename", &["clip", "node", "to"]),
    ("comp.remove", &["clip", "node"]),
    ("comp.paste", &["clip", "node"]),
    ("comp.key", &["clip", "node"]),
    ("comp.reset", &["clip", "node"]),
    ("comp.loop", &["clip"]),
    ("effects.set", &["clip", "effect"]),
    ("effects.key", &["clip", "effect"]),
    ("effects.reset", &["clip", "effect"]),
    ("effects.remove", &["clip", "effect"]),
    ("effects.move", &["clip", "effect", "to"]),
    ("plugins.params", &["plugin"]),
    ("plugins.add", &["clips", "plugin"]),
    ("plugins.set", &["clip", "plugin"]),
    ("plugins.reset", &["clip", "plugin"]),
    ("plugins.remove", &["clip", "plugin"]),
    ("plugins.move", &["clip", "plugin", "to"]),
    ("motion.add", &["clip", "node"]),
    ("motion.set", &["clip", "node"]),
    ("motion.remove", &["clip", "node"]),
    ("motion.find", &["clip", "node"]),
    ("motion.track", &["clip", "node"]),
    ("edit.append", &["media"]),
    ("edit.smart_insert", &["media"]),
    ("edit.insert", &["media"]),
    ("edit.overwrite", &["media"]),
    ("edit.ripple_overwrite", &["media"]),
    ("edit.fit_to_fill", &["media"]),
    ("edit.replace_clip", &["media"]),
    ("edit.place_on_top", &["media"]),
    ("edit.source_overwrite", &["media"]),
    ("edit.delete", &["clips"]),
    ("edit.delete_range", &["range"]),
    ("edit.delete_ranges", &["ranges"]),
    ("edit.move", &["clips"]),
    ("edit.nudge", &["clips"]),
    ("edit.replace", &["clip"]),
    ("edit.raise", &["clip"]),
    ("edit.trim", &["clip"]),
    ("edit.roll", &["clip"]),
    ("edit.slip", &["clip"]),
    ("take.create", &["clip"]),
    ("take.add", &["clip", "media"]),
    ("take.select", &["clip", "take"]),
    ("take.remove", &["clip", "take"]),
    ("take.slip", &["clip"]),
    ("take.ripple", &["clip"]),
    ("take.finalize", &["clip"]),
    ("edit.slide", &["clips"]),
    ("edit.audio_roll", &["clip"]),
    ("edit.resync", &["clip"]),
    ("clip.link", &["clips"]),
    ("clip.unlink", &["clips"]),
    ("edit.ripple_delete_silence", &["clips"]),
    ("edit.detect_scene_cuts", &["clips"]),
    ("edit.compound", &["clips"]),
    ("media.compound_remove", &["compound"]),
    ("edit.copy", &["clips"]),
    ("edit.copy_ranges", &["ranges"]),
    ("edit.cut", &["clips"]),
    ("edit.change_duration", &["clips"]),
    ("edit.change_speed", &["clips"]),
    ("edit.rate_stretch", &["clip", "edge", "to"]),
    ("speed.set", &["clips"]),
    ("speed.freeze", &["clips"]),
    ("speed.reverse", &["clips"]),
    ("speed.ease", &["clips"]),
    ("speed.move", &["clips"]),
    ("speed.clear", &["clips"]),
    ("export.start", &["output"]),
    ("export.plan", &["output"]),
    ("render.add", &["output"]),
    ("render.update", &["job", "output"]),
    ("render.start", &["jobs"]),
    ("render.remove", &["jobs"]),
    ("render.move", &["job", "to"]),
    ("render.rename", &["job", "name"]),
    ("render.clear_status", &["jobs"]),
    ("render.ended", &["job"]),
    ("jobs.get", &["job"]),
    ("jobs.wait", &["job"]),
    ("jobs.cancel", &["job"]),
    ("jobs.pause", &["job"]),
    ("jobs.resume", &["job"]),
    ("jobs.rewind", &["job", "to"]),
    ("presets.get", &["name"]),
    ("presets.save", &["name"]),
    ("presets.delete", &["name"]),
    ("presets.export", &["name", "path"]),
    ("presets.import", &["path"]),
    ("history.undo", &["steps"]),
    ("history.redo", &["steps"]),
    ("history.go", &["step"]),
    ("history.mark", &["name"]),
    ("history.unmark", &["step"]),
    ("history.restore", &["branch"]),
    ("viewer.set", &["mode"]),
    ("viewer.load", &["media"]),
    ("viewer.match_frame", &["clip"]),
    ("frame.scope", &["scope"]),
    ("player.seek", &["at"]),
    ("player.step", &["frames"]),
    ("player.mute", &["mute"]),
    ("player.stats", &["show"]),
    ("player.audio_scrubbing", &["on"]),
    ("player.post_roll", &["on"]),
    ("player.loop", &["on"]),
    ("player.bounds", &["from", "to"]),
    ("mixer.preview", &["strip", "volume_db"]),
    ("gui.show", &["panel"]),
    ("gui.close", &["panel"]),
    ("gui.viewer_overlay", &["on"]),
    ("gui.automation", &[]),
    ("gui.mixer", &[]),
    ("gui.elastic_view", &["clip"]),
    ("gui.page", &["page"]),
    ("gui.nodes", &["nodes"]),
    ("gui.grade_nodes", &["nodes"]),
    ("gui.viewers", &["left", "right"]),
    ("gui.page_time", &["at"]),
    ("gui.target", &["track"]),
    ("gui.stacked_timelines", &["action"]),
    ("gui.layout.lock", &["locked"]),
    ("gui.layout.save", &["name"]),
    ("gui.layout.load", &["name"]),
    ("gui.layout.delete", &["name"]),
    ("gui.inspector.pin", &["clip"]),
    ("gui.trim_editor", &["at"]),
];

const GROUPS: &[(&str, &str)] = &[
    ("adjustment", "Adjustment clips on video tracks"),
    (
        "analyze",
        "Measure media or clips: silences, shots, black, loudness, ducking, the words said",
    ),
    ("bins", "Bins of the Media tab"),
    (
        "cache",
        "The render cache: what it renders, Render and Delete",
    ),
    ("clip", "Clip properties"),
    (
        "comp",
        "The nodes of a clip's composition: tools and masks on its own picture, before its transform",
    ),
    ("decoders", "Hardware decoders that work here"),
    ("dynamics", "Audio Dynamics settings and presets"),
    (
        "dynamics.presets",
        "Built-in and user presets for audio Dynamics",
    ),
    ("edit", "Edit the timeline"),
    (
        "effects",
        "Effects on clips' pictures, in their order: Gaussian Blur, Mosaic Blur, Glow, Film Grain, Vignette, Sharpen, Color Space Transform",
    ),
    ("encoders", "Hardware encoders that work here"),
    (
        "export",
        "Export the timeline: a video, audio, frames per clip, or OpenTimelineIO",
    ),
    ("frame", "Single frames as PNG"),
    (
        "gallery",
        "Stills of the Color page: pictures of frames, with their grades",
    ),
    (
        "gallery.album",
        "The still and PowerGrade albums of the Gallery",
    ),
    (
        "color_group",
        "Color groups: clips that share a Pre-Clip and a Post-Clip grade",
    ),
    (
        "color_group.version",
        "Versions of the grades of a color group: add, load, rename and delete",
    ),
    (
        "gallery.memory",
        "The memories of the Gallery: stills in slots A to Z",
    ),
    ("generators", "Pictures made with no file"),
    ("index", "Edit Index settings and saved column layouts"),
    (
        "index.layouts",
        "Saved Edit Index column layouts: list, save, use and delete",
    ),
    (
        "grade",
        "The grades of clips and of the timeline: nodes of primary corrections and mixers",
    ),
    (
        "grade.alpha",
        "The Alpha Output of a clip grade: the alpha of the clip",
    ),
    ("grade.effect", "Effects inside the correctors of a grade"),
    ("grade.input", "Inputs of the mixers of a grade"),
    (
        "grade.qualifier",
        "The qualifier of a corrector: its picker",
    ),
    (
        "grade.keys",
        "Keyframes of the correctors and key mixers of a grade, and of the Input Sizing",
    ),
    (
        "grade.mask",
        "The Magic Mask of a corrector: the clicks that pick its subjects",
    ),
    (
        "grade.shared",
        "Shared nodes: correctors with copies in clip grades",
    ),
    (
        "grade.sizing",
        "The Input Sizing of a clip: its pan, tilt, zoom and rotation",
    ),
    (
        "grade.version",
        "Versions of a clip's grade: add, load, rename and delete",
    ),
    (
        "take",
        "Take selectors: clips that hold takes and show one of them",
    ),
    ("grade.window", "Windows of the correctors of a grade"),
    (
        "gui.inspector",
        "Lock or unlock the active clip target of the Inspector",
    ),
    (
        "gui.layout",
        "Lock panels and save, load, delete, or reset workspace layout presets",
    ),
    (
        "grade.window.track",
        "Tracks of windows: where the picture under a window moves",
    ),
    (
        "grade.window.move",
        "Frame mode keyframes of windows: changes on one frame that blend",
    ),
    (
        "gui",
        "The running GUI: its window, command log, screenshots, panels, target track and timeline view",
    ),
    ("history", "Undo and redo, across runs"),
    (
        "jobs",
        "Export, proxy and transcription jobs of the running GUI",
    ),
    ("keyframes", "Volume, picture and effect keyframes"),
    ("keys", "Keyboard shortcuts"),
    (
        "looks",
        "Looks: named styles for subtitle tracks and titles, built-in and your own",
    ),
    (
        "loudness",
        "The loudness meter of the mix (running GUI): read, start, pause, reset",
    ),
    (
        "luts",
        "LUTs: the .cube, .vlt, .clf and .xml files in vidcut's LUT folder and in the folders of the preferences",
    ),
    (
        "plugins",
        "Audio plugins (VST3, Audio Units, CLAP): scan, list parameters, and apply to audio clips",
    ),
    ("markers", "Timeline markers"),
    ("marks", "Timeline In and Out marks"),
    ("multicam", "Angles of one moment, lined up"),
    (
        "viewer.marks",
        "The In and Out marks of the Multi Source viewer",
    ),
    ("media", "The media of the project"),
    ("media.flags", "Colored flags on media and on their clips"),
    ("media.marks", "A media item's source In and Out marks"),
    ("media.transcripts", "A media item's kept transcripts"),
    (
        "media.words",
        "The words a project takes from the transcripts",
    ),
    ("mixer", "The Mixer"),
    (
        "models",
        "The AI models and speech services: their files, limits and prices",
    ),
    (
        "motion",
        "The motion paths of the patterns of trackers: where things in the picture are",
    ),
    (
        "picture",
        "A clip's picture over the frame: moved, zoomed, turned, flipped, cropped, faded",
    ),
    ("player", "The viewer's playback (running GUI)"),
    ("pool", "The GUI's Media tab"),
    (
        "preferences",
        "Application preferences (~/.config/vidcut/preferences.toml; on Windows in %APPDATA%\\vidcut, on macOS in ~/Library/Application Support/vidcut)",
    ),
    ("presets", "Export presets: built-in and your own"),
    ("project", "Project files and settings"),
    (
        "registers",
        "Saved clip attribute presets in project or global slots 1 to 5",
    ),
    (
        "proxy",
        "Playback proxies: smaller copies the preview plays",
    ),
    (
        "raw",
        "Camera Raw: CinemaDNG and Blackmagic RAW decode settings and sidecar files",
    ),
    (
        "render",
        "The render queue of the Export page: exports that wait for a render",
    ),
    (
        "selection",
        "The GUI's selection: timeline clips, subtitle cues, pool media and an edit point",
    ),
    ("services", "The paid speech services' keys: xAI and Google"),
    (
        "speakers",
        "Who speaks: names, colors, voice matching, joined speakers, words reassigned, reset",
    ),
    (
        "voices",
        "Known Voices: saved voice signatures recognized across projects",
    ),
    ("speed", "Speed: sections of a clip at their own speeds"),
    ("storyboard", "Storyboards: a labeled picture of every shot"),
    (
        "subtitles",
        "Subtitle cues: transcribe the speech, import SRT, SRTX, WebVTT and TTML, export SRT, WebVTT and TTML, add and change cues",
    ),
    ("tape", "The Source Tape"),
    ("tape.marks", "The Source Tape's In and Out marks"),
    (
        "titles",
        "Titles: text over the picture, as clips on the video tracks",
    ),
    (
        "timeline",
        "The timeline: clips and gaps, edit points, the Boring Detector, OTIO import",
    ),
    ("compound", "Open, close and configure compound clips"),
    ("track", "Tracks: their header and mixer settings"),
    (
        "bus",
        "Buses of the open timeline: what the tracks output to",
    ),
    (
        "send",
        "Bus Sends: the sound of an audio track to more buses, each at its own level and pan",
    ),
    (
        "insert",
        "Effect inserts: Noise Reduction, Reverb and audio plugins on the Mixer strip of an audio track",
    ),
    (
        "vca",
        "VCAs: one fader, mute and solo for many tracks, buses and VCAs",
    ),
    (
        "automation",
        "Automation: the fader, pan and mute of an audio track over time",
    ),
    (
        "viewer",
        "What the viewer shows. Framing guides and scopes are preferences; the mode needs a running GUI",
    ),
];

const EXAMPLES: &[(&str, &str)] = &[
    (
        "",
        "vidcut project create talk.vidcut --fps 25 --width 1920 --height 1080\n  \
         vidcut -p talk.vidcut media add cam.mp4 screen.mkv\n  \
         vidcut -p talk.vidcut edit append m1 --range 10s..2m\n  \
         vidcut -p talk.vidcut edit split --at 1m,1m30s\n  \
         vidcut -p talk.vidcut edit delete-range 2m..2m04s\n  \
         vidcut -p talk.vidcut timeline get --json",
    ),
    (
        "project.create",
        "vidcut project create talk.vidcut\n  \
         vidcut project create talk.vidcut --fps 30000/1001 --width 1920 --height 1080\n  \
         vidcut project create cut.vidcut --from cut.otio",
    ),
    (
        "project.set",
        "vidcut project set --ripple-on false\n  vidcut project set --use-proxies true\n  vidcut project set --still-duration 3s",
    ),
    (
        "media.add",
        "vidcut media add cam.mp4 screen.mkv --bin Interviews\n  vidcut media add renders/frame_000001.png --sequence --fps 60\n  vidcut media add key.mov --matte '{\"of\":\"m1\"}'\n  vidcut media add grain.mov --matte '{}'",
    ),
    (
        "media.add_folder",
        "vidcut media add-folder ~/footage/shoot\n  vidcut media add-folder renders --bin VFX --sequence --fps 24",
    ),
    (
        "models.check",
        "vidcut models check parakeet-ultra\n  vidcut models check nemotron --download",
    ),
    (
        "media.marks.set",
        "vidcut media marks set m1 --in 5s --out 10s",
    ),
    (
        "viewer.guides",
        "vidcut viewer guides\n  \
         vidcut viewer guides --enabled true --framing social_9_16\n  \
         vidcut viewer guides --center true\n  \
         vidcut preferences set viewer.guides.action=false",
    ),
    (
        "viewer.scopes",
        "vidcut viewer scopes\n  \
         vidcut viewer scopes --waveform true --vectorscope true\n  \
         vidcut viewer scopes --scale percent --video-levels true\n  \
         vidcut viewer scopes --waveform-mode rgb --waveform-blue false --parade-mode yrgb\n  \
         vidcut viewer scopes --skin-tone true\n  \
         vidcut viewer scopes --histogram true --histogram-mode yrgb\n  \
         vidcut viewer scopes --chromaticity true --chromaticity-mode uv\n  \
         vidcut preferences set viewer.scopes.parade=false",
    ),
    ("media.set", "vidcut media set m1 m2 --color teal"),
    (
        "clip.set",
        "vidcut clip set c4 --color pink\n  vidcut clip set c4 --color \"\"\n  vidcut clip set c4 --voice-isolation 75 --download\n  vidcut clip set c4 --voice-isolation-on false\n  vidcut clip set c4 --pan -50\n  vidcut clip set c4 --equalizer '{\"bands\":[{\"band\":2,\"gain\":-6}]}'\n  vidcut clip set c4 --dialogue-leveler '{\"lift_soft\":true}'\n  vidcut clip set c4 --channel 2",
    ),
    (
        "keyframes.add",
        "vidcut keyframes add c4 --at 10s\n  vidcut keyframes add c4 --at 12s --value -20 --ease ease_in\n  \
         vidcut keyframes add c4 --at 2s --param '{\"effect\": 0, \"value\": \"strength\"}' --value 0.7\n  \
         vidcut keyframes list c4",
    ),
    (
        "keyframes.add_audio",
        "vidcut keyframes add-audio
  vidcut keyframes add-audio c4 c7 --at 10s",
    ),
    (
        "proxy.generate",
        "vidcut proxy generate\n  vidcut proxy generate m1 m2 --width 1280\n  vidcut proxy generate --auto\n  vidcut project set --use-proxies true",
    ),
    (
        "edit.append",
        "vidcut edit append m1\n  vidcut edit append m1 --range 10s..+20s --track V2\n  \
         vidcut edit append --generator solid_color --color '#204060'",
    ),
    ("edit.split", "vidcut edit split --at 1m,1m30s"),
    (
        "edit.join",
        "vidcut edit join --at 1m
  vidcut edit join --clips c3,c4,c5",
    ),
    (
        "edit.dissolve",
        "vidcut edit dissolve\n  vidcut edit dissolve --at 1m --length 12f --align start\n  vidcut edit dissolve --at 1m --before 10f --after 17f\n  vidcut edit dissolve --track A1 --at 1m --picture false --audio-transition '{\"type\":\"cross_fade\",\"curve\":\"minus_3_db\"}'\n  vidcut edit dissolve --clips c3,c4\n  vidcut edit dissolve --all",
    ),
    (
        "edit.transition",
        "vidcut edit transition --at 1m --transition '{\"type\":\"wipe\",\"angle\":90}'\n  \
         vidcut edit transition --at 1m --transition '{\"type\":\"push\",\"preset\":\"up\",\"border\":0.02}'\n  \
         vidcut edit transition --at 1m --transition '{\"type\":\"dissolve\"}'\n  \
         vidcut edit transition --track A1 --at 1m --audio-transition '{\"type\":\"cross_fade\",\"curve\":\"plus_3_db\",\"fade_in\":\"zero_db\",\"fade_out\":\"minus_3_db\"}'",
    ),
    (
        "edit.remove_transition",
        "vidcut edit remove-transition --at 1m\n  vidcut edit remove-transition --all",
    ),
    (
        "edit.trim",
        "vidcut edit trim c3 --edge tail --by -12f\n  vidcut edit trim c3 --edge head --to 1m --ripple false",
    ),
    (
        "edit.move",
        "vidcut edit move c7 --to 2m --track V2 --mode overwrite",
    ),
    (
        "edit.ripple_delete_silence",
        "vidcut edit ripple-delete-silence c1 --dry-run\n  vidcut edit ripple-delete-silence c1 c2 --threshold-db -35 --pre-head 0.2s --post-tail 0.2s\n  vidcut edit ripple-delete-silence c1 --detect speech --speech-threshold 0.6",
    ),
    (
        "edit.paste",
        "vidcut edit copy c3 --json > clips.json\n  vidcut edit paste --clips @clips.json --at 1m",
    ),
    (
        "track.set",
        "vidcut track set A1 --volume-db -6 --name Music\n  vidcut track set V2 --locked true\n  vidcut track set A2 --solo true\n  vidcut track set A2 --solo true --exclusive\n  \
         vidcut track set A3 --solo-safe true\n  vidcut track set A1 --voice-isolation 75\n  \
         vidcut track set A2 --duck '{}' --download\n  \
         vidcut track set A2 --duck '{\"sources\":[\"A1\"],\"amount_db\":6,\"detect\":\"level\"}'\n  \
         vidcut track set A2 --duck '{\"all_other_tracks\":true}'\n  \
         vidcut track set A2 --duck '{\"on\":false}'\n  \
         vidcut track set A2 --duck null\n  \
         vidcut track set A1 --equalizer '{\"type\":\"fire\",\"bands\":[{\"band\":3,\"gain\":4}]}'\n  \
         vidcut track set A1 --dynamics '{\"compressor\":{\"on\":true,\"ratio\":3},\"makeup_db\":2}'\n  \
         vidcut track set A1 --pan -50\n  \
         vidcut track set A1 --pan-on false\n  \
         vidcut track set A1 --format 5.1\n  \
         vidcut track set A2 --outputs B1,B2\n  \
         vidcut track set A2 --outputs ''",
    ),
    (
        "bus.set",
        "vidcut bus add stereo --name Music\n  vidcut bus set B2 --volume-db -6 --outputs B1\n  \
         vidcut bus set B2 --muted true",
    ),
    (
        "send.set",
        "vidcut send add A1 B2 --level-db -6\n  vidcut send set A1 B2 --pre true --pan -50\n  \
         vidcut send set A1 B2 --mute true\n  vidcut send remove A1 B2",
    ),
    (
        "insert.add",
        "vidcut insert add A1 reverb\n  \
         vidcut insert add A1 noise_reduction --at 1\n  \
         vidcut insert add A1 plugin --plugin LoudMax\n  \
         vidcut insert set A1 2 --reverb '{\"dry_wet\":40}'\n  \
         vidcut insert set A1 3 --plugin '{\"params\":{\"0\":0.75}}'\n  \
         vidcut insert set A1 1 --on false\n  \
         vidcut insert move A1 2 --to-track A2 --copy\n  \
         vidcut insert remove A1 1\n  \
         vidcut track set A1 --effects-in false",
    ),
    (
        "plugins.list",
        "vidcut plugins list\n  \
         vidcut plugins list --format vst3 --all\n  \
         vidcut plugins params LoudMax\n  \
         vidcut plugins rescan --clear-failed\n  \
         vidcut plugins add c1 LoudMax\n  \
         vidcut plugins set c1 0 --params '{\"0\":0.75}'\n  \
         vidcut plugins reset c1 0\n  \
         vidcut plugins remove c1 0",
    ),
    (
        "automation.add",
        "vidcut automation button true\n  \
         vidcut automation add A1 fader --at 2s --value -12\n  \
         vidcut automation add A1 pan --at 4s --value -100\n  \
         vidcut automation add A2 mute --at 6s --value 1\n  \
         vidcut automation set A1 fader --at 2s --to 3s\n  \
         vidcut automation remove A1 fader --at 3s\n  \
         vidcut automation trim A1 fader --range 4s..8s --by -6\n  \
         vidcut automation remove A1 fader --range 4s..8s\n  \
         vidcut automation draw A1 pan --points '[{\"frame\":0,\"value\":-100},{\"frame\":48,\"value\":100}]'\n  \
         vidcut automation clear A1 hold --at 5s\n  \
         vidcut automation button false --at 5s",
    ),
    (
        "automation.record",
        "vidcut project set --automation-touch latch --automation-on-stop return\n  \
         vidcut track set A1 --automation-armed true\n  \
         vidcut automation record --stop 96f --moves '[{\"track\":\"A1\",\"param\":\"fader\",\
         \"points\":[{\"frame\":24,\"value\":-6},{\"frame\":48,\"value\":-12}],\"release\":48}]'\n  \
         vidcut preferences set editing.automation_glide_ms=500",
    ),
    (
        "vca.set",
        "vidcut vca assign A1 VCA1\n  vidcut vca assign B2 VCA1\n  vidcut vca set VCA1 --volume-db -6\n  \
         vidcut vca set VCA1 --muted true\n  vidcut vca assign A1",
    ),
    (
        "titles.add",
        "vidcut titles add \"Opening night\" --at 10s\n  \
         vidcut titles add \"Ada Lovelace\" --kind lower_third --align right --at 1m --duration 4s\n  \
         vidcut titles add \"The end\" --at 2m --position 0.5,0.8 --style '{\"color\":\"yellow\",\"size\":0.1}'\n  \
         vidcut titles add \"Notes\" --at 3m --align left --anchor bottom_left --position 0.1,0.9",
    ),
    (
        "titles.set",
        "vidcut titles set c4 --text \"Opening night\"\n  \
         vidcut titles set V2@10s --kind lower_third --align middle\n  \
         vidcut titles set c4 --position 0.5,0.2",
    ),
    (
        "generators.add",
        "vidcut generators add solid_color --color '#204060' --at 10s --duration 4s",
    ),
    ("generators.set", "vidcut generators set c4 --color yellow"),
    (
        "adjustment.add",
        "vidcut adjustment add\n  vidcut adjustment add --at 10s --duration 4s --track V2",
    ),
    (
        "picture.set",
        "vidcut picture set c3 --zoom 0.33 --position 0.8,0.2\n  \
         vidcut picture set c3 --zoom 1.5,1 --rotation 10 --flip-horizontal true\n  \
         vidcut picture set c3 --anchor 0.75,0.5 --rotation 15\n  \
         vidcut picture set V2@10s --crop-left 0.25 --crop-right 0.25 --crop-softness 20\n  \
         vidcut picture set c3 --opacity 0.5\n  \
         vidcut picture set c3 --composite-mode multiply\n  \
         vidcut picture set c3 --dynamic-zoom '{}'\n  \
         vidcut picture set c3 --dynamic-zoom '{\"end\":{\"center\":[0.3,0.4],\"size\":0.5},\"ease\":\"ease_in_out\"}'\n  \
         vidcut picture set c3 --dynamic-zoom null\n  \
         vidcut picture set c3 --stabilization '{\"on\":false}'\n  \
         vidcut picture set c4 --follow '{\"clip\":\"c1\",\"node\":\"Tracker1\",\"pattern\":1,\"offset\":[0,-0.15]}'\n  \
         vidcut picture set c4 --follow null",
    ),
    (
        "picture.clear",
        "vidcut picture clear c3\n  vidcut picture clear c3 --tool crop\n  \
         vidcut picture clear c3 --tool dynamic_zoom\n  vidcut picture clear c3 --tool composite\n  \
         vidcut picture clear c3 --tool stabilization\n  \
         vidcut picture clear c3 --tool lens_correction",
    ),
    (
        "picture.stabilize",
        "vidcut picture stabilize c3\n  \
         vidcut picture stabilize c3 --mode translation\n  \
         vidcut picture stabilize V1@10s --camera-lock true\n  \
         vidcut picture stabilize c3 --smooth 1 --strength 0.5 --zoom false",
    ),
    (
        "picture.analyze_lens",
        "vidcut picture analyze_lens c3\n  \
         vidcut picture analyze_lens c3 --at 5s\n  \
         vidcut picture analyze_lens c3,c4",
    ),
    (
        "picture.reframe",
        "vidcut picture reframe c3 --download\n  \
         vidcut picture reframe c3,c4 --mode pan\n  \
         vidcut picture reframe c3 --subject face --smooth 1\n  \
         vidcut picture reframe c3 --at 2s --reference '{\"center\":[0.6,0.4],\"size\":[0.2,0.5]}'",
    ),
    (
        "effects.add",
        "vidcut effects add c3 gaussian_blur\n  vidcut effects add V2@10s gaussian_blur\n  \
         vidcut effects add c3 mosaic_blur\n  vidcut effects add c3 vignette\n  \
         vidcut effects add c3 sharpen\n  vidcut effects add c3 glow\n  \
         vidcut effects add c3 film_grain",
    ),
    (
        "effects.set",
        "vidcut effects set c3 0 --strength 0.6\n  \
         vidcut effects set c3 0 --split true --strength 0.2 --vertical-strength 0.7\n  \
         vidcut effects set c3 0 --horizontal-channels 1,1,2,1 --border wrap_around\n  \
         vidcut effects set V2@10s 1 --blend 0.5 --use-alpha false\n  \
         vidcut effects set c3 0 --on false\n  \
         vidcut effects set c3 1 --pixel-frequency 25 --cell-shape hexagon --aliasing 0.5\n  \
         vidcut effects set c3 1 --position 0.25,0.75 --aspect 2 --antialias true\n  \
         vidcut effects set c3 2 --size 0.7 --softness 0.25 --color 0.1,0,0.2\n  \
         vidcut effects set c3 2 --operating-mode advanced --border-shape hexagon --rotation 30\n  \
         vidcut effects set c3 2 --center 0.25,0.75 --transparency 0.5 --composite-type screen\n  \
         vidcut effects set c3 3 --sharpen-amount 2.5 --fine-detail-size 0.03\n  \
         vidcut effects set c3 3 --fine-details 2 --large-details 3 --sharpen-chroma 1.5\n  \
         vidcut effects set c3 0 --strength 0.6 --at 2s\n  \
         vidcut effects set c3 0 --mask '{\"shape\":\"polygon\",\"follow\":{\"clip\":\"c3\",\"node\":\"Tracker1\",\"pattern\":1}}'\n  \
         vidcut effects set c3 0 --mask null",
    ),
    (
        "comp.add",
        "vidcut comp add c3 blur --after MediaIn1
  vidcut comp add c3 ellipse --after Blur1
  vidcut comp add c3 tracker --after MediaIn1
           vidcut comp add c3 gaussian_blur --after Blur1
  vidcut comp add V2@10s rectangle",
    ),
    (
        "comp.set",
        "vidcut comp set c3 Blur1 --size 5
           vidcut comp set c3 Blur1 --filter box --lock-xy false --y-size 2
           vidcut comp set c3 Ellipse1 --center 0.4,0.6 --width 0.2 --height 0.3 --soft-edge 0.05
           vidcut comp set c3 Rectangle1 --corner-radius 0.3 --angle 15 --invert true
           vidcut comp set c3 Polygon1 --points '[[0,0.2],[-0.1,-0.1],[0.1,-0.1]]'
           vidcut comp set c3 GaussianBlur1 --strength 0.6 --blend 0.5
           vidcut comp set c3 Blur1 --pass-through true
           vidcut comp set c3 Blur1 --size 8 --frame 60
           vidcut comp set c3 Tracker1 --add-pattern
           vidcut comp set c3 Tracker1 --add-point
           vidcut comp set c3 Tracker1 --pattern 2 --search-width 0.2 --pattern-channel green
           vidcut comp set c3 Tracker1 --adaptive-mode best_match --match-tolerance 0.3
           vidcut comp set c3 Tracker1 --pattern 2 --pattern-center 0.3,0.6 --pattern-offset 0,0.05
           vidcut comp set c3 Tracker1 --operation match_move --merge fg_only --reference-time end
           vidcut comp set c3 Ellipse1 --connect '{\"tracker\":\"Tracker1\",\"pattern\":1,\"size\":true}'",
    ),
    (
        "comp.connect",
        "vidcut comp connect c3 MediaOut1 --from Blur1
           vidcut comp connect c3 Blur1 --input effect_mask --from Ellipse1
           vidcut comp connect c3 Blur1 --input effect_mask",
    ),
    (
        "comp.paste",
        "vidcut comp paste c3 Blur1 --after Blur1
  vidcut comp paste c4 Blur1 --from c3 --after MediaIn1
  vidcut comp paste c3 Blur1 --place 2,3
  vidcut comp paste c3 Blur1 --replace GaussianBlur1",
    ),
    (
        "comp.key",
        "vidcut comp key c3 Ellipse1 --frame 60
  vidcut comp key c3 Ellipse1 --frame 60 --value soft_edge
  vidcut comp key c3 Ellipse1 --frame 60 --ease ease_in_out",
    ),
    (
        "effects.key",
        "vidcut effects key c3 0 --at 2s\n  vidcut effects key c3 0 --at 2s --ease ease_in_out",
    ),
    (
        "grade.keys.add",
        "vidcut grade keys add c3 --at 1s\n  vidcut grade keys add c3 --at 3s --node 2 --kind static\n  \
         vidcut grade keys add c3 --at 2s --node 1 --window 0\n  \
         vidcut grade set c3 --at 3s --contrast 1.4",
    ),
    (
        "motion.list",
        "vidcut motion list\n  vidcut motion list --clips c3 --at 2s\n  \
         vidcut motion list --clips c3 --samples",
    ),
    (
        "motion.add",
        "vidcut motion add c3 Tracker1 --name \"Face 1\" --samples \
         '[{\"frame\":0,\"center\":[0.4,0.3],\"size\":[0.1,0.2]},\
         {\"frame\":48,\"center\":[0.6,0.35],\"size\":[0.1,0.2]}]'\n  \
         vidcut motion add V2@10s Tracker1 --samples @path.json",
    ),
    (
        "motion.set",
        "vidcut motion set c3 Tracker1 --clear 20,30\n  \
         vidcut motion set c3 Tracker1 --pattern 2 --clear 48,100000 --samples @rest.json",
    ),
    (
        "motion.remove",
        "vidcut motion remove c3 Tracker1\n  vidcut motion remove c3 Tracker1 --patterns 1,2",
    ),
    (
        "motion.find",
        "vidcut motion find c3 Tracker1 --download\n  vidcut motion find V1@10s Tracker1 --subject face\n  \
         vidcut motion find c3 Tracker1 --model slow --download\n  \
         vidcut motion find c3 Tracker1 --subject text --download\n  \
         vidcut motion find c3 Tracker1 --subject person --download\n  \
         vidcut motion find c3 Tracker1 --subject vehicle\n  vidcut motion find c3 Tracker1 --replace\n  \
         vidcut motion find c3 Tracker1 --subject vehicle --size 1920 --replace\n  \
         vidcut motion find c3 Tracker1 --subject person --shortest 0.5 --steady 0.6 --replace",
    ),
    (
        "motion.track",
        "vidcut motion track c3 Tracker1 --download\n  \
         vidcut motion track c3 Tracker1 --pattern 2 --frame 40 --way forward",
    ),
    (
        "render.add",
        "vidcut render add out.mp4 --preset youtube-1080p --range in..out\n  vidcut render start",
    ),
    (
        "export.start",
        "vidcut export start out.mp4\n  vidcut export start out.mp4 --preset youtube-1080p --encoder nvenc\n  \
         vidcut export start cut.mov --range 1m..2m --set video.quality=14\n  \
         vidcut export start clips/ --per-clip --preset prores-422hq\n  \
         vidcut export start voice.wav --audio-only\n  vidcut export start cut.otio\n  vidcut export start cut.otioz\n  \
         vidcut export start out.mp4 --background && vidcut jobs wait j1",
    ),
    (
        "timeline.import",
        "vidcut -p cut.vidcut timeline import their-cut.otio\n  \
         vidcut -p cut.vidcut timeline import cut.otio --mode replace --search /mnt/footage\n  \
         vidcut -p cut.vidcut timeline import cut.otioz --unpack /mnt/fast/cut-media\n  \
         vidcut -p cut.vidcut timeline import their-cut.otio --mode append",
    ),
    (
        "timeline.new",
        "vidcut timeline new \"Rough Cut\"\n  \
         vidcut timeline new Vertical --own '{\"width\": 1080, \"height\": 1920}'",
    ),
    (
        "timeline.set",
        "vidcut timeline set --start-tc 00:00:00:00\n  \
         vidcut timeline set --timeline t2 --own '{\"fps\": \"25\"}'",
    ),
    (
        "compound.open",
        "vidcut compound open c1\n  \
         vidcut compound open --compound k1",
    ),
    (
        "compound.close",
        "vidcut compound close\n  \
         vidcut compound close 0",
    ),
    (
        "compound.set",
        "vidcut compound set --start-tc 01:00:00:00\n  \
         vidcut compound set --compound k1 --start-tc 01:02:03:04\n  \
         vidcut compound set --compound k1 --name Interview",
    ),
    (
        "storyboard.render",
        "vidcut storyboard render --out board.png\n  vidcut storyboard render --out board.png --every 10s --columns 6 --width 240",
    ),
    (
        "frame.render",
        "vidcut frame render --at 1m --out f.png --width 640",
    ),
    (
        "frame.scope",
        "vidcut frame scope waveform --at 1m --out w.png\n  \
         vidcut frame scope vectorscope --at 1m --out v.png --width 400\n  \
         vidcut frame scope histogram --at 1m --out h.png\n  \
         vidcut frame scope chromaticity --at 1m --out c.png",
    ),
    (
        "presets.save",
        "vidcut presets save web --from youtube-1080p --set video.quality=22 --quick-export\n  \
         vidcut presets save master --settings @settings.json --title \"Our master\"",
    ),
    (
        "preferences.set",
        "vidcut preferences set cache.percent=5\n  \
         vidcut preferences set cache.limit=gb cache.gb=50   # a fixed size\n  \
         vidcut preferences set thumbnails.disk_cache=false   # also deletes those kept\n  \
         vidcut preferences set proxies.codec=auto\n  \
         vidcut preferences set playback_files.folder=\"$HOME/vidcut\"   # one folder for every project",
    ),
    (
        "player.seek",
        "vidcut player seek 10s\n  vidcut player seek -2s",
    ),
    (
        "keys.set",
        "vidcut keys set mark_in Ctrl+M F5\n  vidcut keys set help   # leaves Help with no key",
    ),
    (
        "keys.reset",
        "vidcut keys reset mark_in\n  vidcut keys reset   # every action",
    ),
    ("keys.use", "vidcut keys use \"My Keys\"\n  vidcut keys use vidcut"),
    (
        "keys.save",
        "vidcut keys save \"My Keys\"\n  vidcut keys save \"My Keys\" --overwrite",
    ),
    ("keys.export", "vidcut keys export \"My Keys\" \"My Keys.txt\""),
    (
        "keys.import",
        "vidcut keys import \"My Keys.txt\"\n  vidcut keys import \"My Keys.txt\" --name Laptop",
    ),
    (
        "mixer.preview",
        "vidcut mixer preview A1 -12\n  vidcut mixer preview B2 -6",
    ),
    ("mcp", "claude mcp add vidcut -- vidcut mcp -p talk.vidcut"),
];

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Flag,
    Bool,
    Int,
    Float,
    Text,
    Choice(Vec<String>),
    List(Box<Kind>),
    Json,
    NameOrJson,
}

#[derive(Debug, Clone)]
struct Param {
    name: String,
    kind: Kind,
    scalar: bool,
    required: bool,
    help: String,
    position: Option<usize>,
}

#[derive(Debug, Clone)]
struct Method {
    name: String,
    description: String,
    params: Vec<Param>,
}

const CUSTOM: &[&str] = &["apply", "preferences.set"];

fn methods() -> &'static [Method] {
    static METHODS: OnceLock<Vec<Method>> = OnceLock::new();
    METHODS.get_or_init(|| {
        let root = protocol_schema();
        let empty = Map::new();
        let defs = root["$defs"].as_object().unwrap_or(&empty);
        let mut out = Vec::new();
        for variant in root["oneOf"].as_array().into_iter().flatten() {
            let Some(&name) = method_names(variant).first() else {
                continue;
            };
            let positional = POSITIONAL
                .iter()
                .find(|(m, _)| *m == name)
                .map_or(&[][..], |(_, p)| *p);
            let params_schema = resolve_ref(
                variant["properties"].get("params").unwrap_or(&Value::Null),
                defs,
            );
            let required: Vec<&str> = params_schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut params: Vec<Param> = params_schema["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(p, schema)| Param {
                    name: p.clone(),
                    kind: kind(schema, defs),
                    scalar: number_or_tuple(schema, defs),
                    required: required.contains(&p.as_str()),
                    help: help(schema),
                    position: positional.iter().position(|x| x == p),
                })
                .collect();
            params.sort_by_key(|p| (p.position.is_none(), p.position));
            out.push(Method {
                name: name.to_string(),
                description: variant["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                params,
            });
        }
        out
    })
}

fn method(name: &str) -> Option<&'static Method> {
    methods().iter().find(|m| m.name == name)
}

fn not_null(schema: &Value) -> Value {
    if let Some(types) = schema["type"].as_array() {
        let rest: Vec<&Value> = types.iter().filter(|t| *t != "null").collect();
        if rest.len() == 1 {
            let mut s = schema.clone();
            s["type"] = rest[0].clone();
            return s;
        }
    }
    if let Some(any) = schema["anyOf"].as_array() {
        let rest: Vec<&Value> = any.iter().filter(|a| a["type"] != "null").collect();
        if rest.len() == 1 && rest.len() < any.len() {
            return rest[0].clone();
        }
    }
    schema.clone()
}

fn nullable(schema: &Value) -> bool {
    schema["type"]
        .as_array()
        .is_some_and(|t| t.iter().any(|t| t == "null"))
        || schema["anyOf"]
            .as_array()
            .is_some_and(|a| a.iter().any(|a| a["type"] == "null"))
}

fn kind(schema: &Value, defs: &Map<String, Value>) -> Kind {
    let may_be_unset = nullable(schema) || schema.get("default") == Some(&Value::Null);
    let base = not_null(schema);
    let s = resolve_ref(&base, defs);
    match s["type"].as_str() {
        Some("boolean") => {
            if !may_be_unset && s["default"] != true && schema["default"] != true {
                Kind::Flag
            } else {
                Kind::Bool
            }
        }
        Some("integer") => Kind::Int,
        Some("number") => Kind::Float,
        Some("string") => match choices(s) {
            Some(c) => Kind::Choice(c),
            None => Kind::Text,
        },
        Some("array") => match kind(&s["items"], defs) {
            k @ (Kind::Text | Kind::Int | Kind::Float | Kind::Choice(_)) => Kind::List(Box::new(k)),
            _ => Kind::Json,
        },
        Some(_) => Kind::Json,
        None => {
            if let Some(c) = choices(s) {
                return Kind::Choice(c);
            }
            let alts: Vec<&Value> = s["anyOf"]
                .as_array()
                .or_else(|| s["oneOf"].as_array())
                .into_iter()
                .flatten()
                .map(|a| resolve_ref(a, defs))
                .collect();
            if let Some(list) = alts.iter().find(|a| a["type"] == "array") {
                return match kind(list, defs) {
                    Kind::List(k) => Kind::List(k),
                    _ => Kind::Json,
                };
            }
            if !alts.is_empty()
                && alts
                    .iter()
                    .all(|a| matches!(a["type"].as_str(), Some("string" | "integer" | "number")))
            {
                return Kind::Text;
            }
            if alts.iter().any(|a| a["type"] == "string") {
                return Kind::NameOrJson;
            }
            Kind::Json
        }
    }
}

fn number_or_tuple(schema: &Value, defs: &Map<String, Value>) -> bool {
    let base = not_null(schema);
    let alts: Vec<&Value> = resolve_ref(&base, defs)["anyOf"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| resolve_ref(a, defs))
        .collect();
    alts.iter().any(|a| a["type"] == "number")
        && alts
            .iter()
            .any(|a| a["minItems"].as_u64().is_some_and(|n| n > 1))
}

fn choices(s: &Value) -> Option<Vec<String>> {
    if let Some(e) = s["enum"].as_array() {
        return Some(
            e.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
        );
    }
    let alts = s["oneOf"].as_array()?;
    let mut out = Vec::new();
    for a in alts {
        if let Some(c) = a["const"].as_str() {
            out.push(c.to_string());
            continue;
        }
        let e = a["enum"].as_array()?;
        out.extend(e.iter().filter_map(|v| v.as_str().map(String::from)));
    }
    Some(out)
}

fn help(schema: &Value) -> String {
    let mut h = schema["description"]
        .as_str()
        .unwrap_or_default()
        .replace('\n', " ");
    match &schema["default"] {
        Value::Null | Value::Bool(false) => {}
        Value::String(s) if s.is_empty() => {}
        Value::Array(a) if a.is_empty() => {}
        Value::String(s) => h.push_str(&format!(" [default: {s}]")),
        d => h.push_str(&format!(" [default: {d}]")),
    }
    h
}

fn cli_name(s: &str) -> String {
    s.replace('_', "-")
}

pub(crate) fn command() -> Command {
    let mut root = Command::new("vidcut")
        .version(format!(
            "{} (FFmpeg {})",
            vidcut_engine::system::build(),
            vidcut_media::ffmpeg_version()
        ))
        .about("A simple, fully scriptable video cutting tool.")
        .long_about(
            "A simple, fully scriptable video cutting tool. Without a command, the GUI starts.\n\n\
             Every command is a request method of the protocol: `vidcut edit split` is `edit.split` \
             (see `vidcut schema`), and its flags are the method's parameters.\n\
             Times: 450f (frames), 15s, 1m30s, 250ms, HH:MM:SS:FF (timecode), HH:MM:SS.mmm, start, end, in, out.\n\
             Ranges are half-open: A..B (B excluded) or A..+D. Clips: c17, or V1@<time> for the clip under a frame.\n\
             With --json, output is the response object.",
        )
        .after_help(format!("Examples:\n  {}", examples("").unwrap_or_default()))
        .subcommand_required(false)
        .arg(
            Arg::new("project")
                .help_heading("Global options")
                .short('p')
                .long("project")
                .global(true)
                .env("VIDCUT_PROJECT")
                .value_parser(clap::value_parser!(PathBuf))
                .help("Project file"),
        )
        .arg(
            Arg::new("json")
                .help_heading("Global options")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue)
                .help("Print the response as JSON (errors too, on stdout)"),
        )
        .arg(
            Arg::new("dry_run")
                .help_heading("Global options")
                .long("dry-run")
                .global(true)
                .action(ArgAction::SetTrue)
                .help("Report what would change without changing anything"),
        )
        .arg(
            Arg::new("if_rev")
                .help_heading("Global options")
                .long("if-rev")
                .global(true)
                .value_name("REV")
                .value_parser(clap::value_parser!(u64))
                .help("Fail unless the project is at this revision"),
        )
        .arg(
            Arg::new("headless")
                .help_heading("Global options")
                .long("headless")
                .global(true)
                .action(ArgAction::SetTrue)
                .conflicts_with("instance")
                .help("Run here without a GUI (refused if a GUI has the project open)"),
        )
        .arg(
            Arg::new("instance")
                .help_heading("Global options")
                .long("instance")
                .global(true)
                .env("VIDCUT_SOCKET")
                .value_name("PID|SOCKET")
                .help("Send to this running GUI instead of choosing one"),
        )
        .arg(
            Arg::new("client")
                .help_heading("Global options")
                .long("client")
                .global(true)
                .env("VIDCUT_CLIENT")
                .value_name("NAME")
                .help("Who the undo history says made the change, like an agent's or a script's name"),
        );
    let mut groups: Vec<(String, Vec<&Method>)> = Vec::new();
    for m in methods() {
        let first = m.name.split('.').next().unwrap_or_default().to_string();
        match groups.iter_mut().find(|(g, _)| *g == first) {
            Some((_, list)) => list.push(m),
            None => groups.push((first, vec![m])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0));
    for (group, list) in groups {
        root = root.subcommand(subtree(&group, &list, 1));
    }
    root.subcommand(
        Command::new("instances")
            .about("List running GUIs (commands for their projects go to them)"),
    )
    .subcommand(
        Command::new("mcp")
            .about(
                "Serve the Model Context Protocol on stdin/stdout, so AI agents can use vidcut \
                     as tools (one per request method, routed like these commands)",
            )
            .after_help(format!(
                "Example (Claude Code):\n  {}",
                examples("mcp").unwrap_or_default()
            )),
    )
    .subcommand(
        Command::new("rpc")
            .about("Send one raw request: `vidcut rpc edit.split '{\"at\": \"1m\"}'`")
            .arg(Arg::new("method").required(true))
            .arg(Arg::new("params").help("The params as JSON")),
    )
}

fn subtree(prefix: &str, list: &[&Method], depth: usize) -> Command {
    let last = prefix.rsplit('.').next().unwrap_or(prefix);
    if let [m] = list
        && m.name == prefix
    {
        return leaf(last, m);
    }
    let about = GROUPS
        .iter()
        .find(|(g, _)| *g == prefix)
        .map_or(String::new(), |(_, a)| a.to_string());
    let mut cmd = Command::new(cli_name(last))
        .about(about)
        .subcommand_required(true)
        .arg_required_else_help(true);
    let mut children: Vec<(String, Vec<&Method>)> = Vec::new();
    for m in list {
        let parts: Vec<&str> = m.name.split('.').collect();
        let Some(next) = parts.get(depth) else {
            continue;
        };
        let child = parts[..=depth].join(".");
        debug_assert!(!next.is_empty());
        match children.iter_mut().find(|(c, _)| *c == child) {
            Some((_, l)) => l.push(m),
            None => children.push((child, vec![*m])),
        }
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));
    for (child, l) in children {
        cmd = cmd.subcommand(subtree(&child, &l, depth + 1));
    }
    cmd
}

fn leaf(name: &str, m: &Method) -> Command {
    let first = m
        .description
        .split("\n\n")
        .next()
        .unwrap_or_default()
        .replace('\n', " ");
    let mut cmd = Command::new(cli_name(name))
        .about(first)
        .long_about(m.description.clone());
    if let Some(e) = examples(&m.name) {
        cmd = cmd.after_help(format!("Examples:\n  {e}"));
    }
    match m.name.as_str() {
        "apply" => {
            return cmd
                .arg(
                    Arg::new("file")
                        .required(true)
                        .help("Requests as JSON Lines or one JSON array; - for stdin"),
                )
                .arg(Arg::new("label").long("label").help("The undo step's name"));
        }
        "preferences.set" => {
            return cmd.arg(
                Arg::new("values")
                    .value_name("KEY=VALUE")
                    .required(true)
                    .num_args(1..)
                    .help("Preferences to change, like cache.percent=5"),
            );
        }
        _ => {}
    }
    let last = m.params.iter().filter_map(|p| p.position).max();
    for p in &m.params {
        cmd = cmd.arg(arg(p, p.position < last));
    }
    cmd
}

fn arg(p: &Param, followed: bool) -> Arg {
    let mut a = Arg::new(p.name.clone()).help(p.help.clone());
    a = match p.position {
        Some(i) => a.index(i + 1),
        None => a.long(cli_name(&p.name)),
    }
    .value_name(p.name.to_uppercase());
    if p.required && p.kind != Kind::Flag {
        a = a.required(true);
    }
    let one = |a: Arg, k: &Kind, hyphen: bool| match k {
        Kind::Int => a
            .value_parser(clap::value_parser!(i64))
            .allow_negative_numbers(true)
            .allow_hyphen_values(hyphen),
        Kind::Float => a
            .value_parser(clap::value_parser!(f64))
            .allow_negative_numbers(true)
            .allow_hyphen_values(hyphen),
        Kind::Choice(c) => a.value_parser(clap::builder::PossibleValuesParser::new(c.clone())),
        _ => a.allow_hyphen_values(hyphen),
    };
    match &p.kind {
        Kind::Flag => a.action(ArgAction::SetTrue),
        Kind::Bool => a
            .value_parser(clap::value_parser!(bool))
            .value_name("true|false"),
        Kind::List(item) if followed && p.position.is_some() => one(a, item, false)
            .value_delimiter(',')
            .action(ArgAction::Set),
        Kind::List(item) => one(a, item, false)
            .num_args(1..)
            .value_delimiter(',')
            .action(ArgAction::Append),
        Kind::Json => a.value_name("JSON|@FILE|-").allow_hyphen_values(true),
        Kind::NameOrJson => a.value_name("NAME|JSON|@FILE|-").allow_hyphen_values(true),
        k => one(a, k, true),
    }
}

fn examples(method: &str) -> Option<&'static str> {
    EXAMPLES.iter().find(|(m, _)| *m == method).map(|(_, e)| *e)
}

pub enum Action {
    Mcp,
    Run(Box<Envelope>),
    Gui { project: Option<PathBuf> },
    Instances,
}

pub struct Cli {
    pub project: Option<PathBuf>,
    pub json: bool,
    pub dry_run: bool,
    pub if_rev: Option<u64>,
    pub headless: bool,
    pub instance: Option<String>,
    pub client: Option<String>,
    chosen: Option<(Vec<String>, ArgMatches)>,
}

impl Cli {
    pub fn parse() -> Self {
        Self::from_matches(command().get_matches())
    }

    #[cfg(test)]
    fn try_parse_from<I, T>(args: I) -> std::result::Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        Ok(Self::from_matches(command().try_get_matches_from(args)?))
    }

    fn from_matches(m: ArgMatches) -> Self {
        let mut names = Vec::new();
        let mut leaf = &m;
        while let Some((name, sub)) = leaf.subcommand() {
            names.push(name.to_string());
            leaf = sub;
        }
        Cli {
            project: m.get_one::<PathBuf>("project").cloned(),
            json: m.get_flag("json"),
            dry_run: m.get_flag("dry_run"),
            if_rev: m.get_one::<u64>("if_rev").copied(),
            headless: m.get_flag("headless"),
            instance: m.get_one::<String>("instance").cloned(),
            client: m.get_one::<String>("client").cloned(),
            chosen: (!names.is_empty()).then(|| (names, leaf.clone())),
        }
    }

    pub fn action(&self) -> Result<Option<Action>> {
        let Some((names, m)) = &self.chosen else {
            return Ok(None);
        };
        let request = match names.join(" ").as_str() {
            "instances" => return Ok(Some(Action::Instances)),
            "mcp" => return Ok(Some(Action::Mcp)),
            "rpc" => {
                let method = m.get_one::<String>("method").expect("required");
                let params = m.get_one::<String>("params");
                if let Some(p) = params {
                    serde_json::from_str::<&RawValue>(p)
                        .map_err(|e| Error::usage(format!("params: {e}")))?;
                }
                let mut env = vidcut_json::envelope_from_rpc(method, params.map(String::as_str))?;
                env.if_rev = env.if_rev.or(self.if_rev);
                env.dry_run |= self.dry_run;
                env.client.get_or_insert_with(|| self.client());
                return Ok(Some(Action::Run(Box::new(env))));
            }
            "apply" => {
                let file = m.get_one::<String>("file").expect("required");
                Request::Project(ProjectCommand::Apply {
                    commands: read_batch(file)?,
                    label: Some(
                        m.get_one::<String>("label")
                            .cloned()
                            .unwrap_or_else(|| format!("apply {file}")),
                    ),
                })
            }
            "preferences set" => {
                let values: Vec<String> = m
                    .get_many::<String>("values")
                    .into_iter()
                    .flatten()
                    .cloned()
                    .collect();
                let patch = vidcut_settings::preferences::PreferencesPatch::from_pairs(&values)?;
                vidcut_json::request_from_parts("preferences.set", Some(json!(patch)))?
            }
            _ => {
                let name = names
                    .iter()
                    .map(|n| n.replace('-', "_"))
                    .collect::<Vec<_>>()
                    .join(".");
                let method = method(&name)
                    .ok_or_else(|| Error::usage(format!("unknown command {}", names.join(" "))))?;
                let mut params = Map::new();
                for p in &method.params {
                    if let Some(v) = value(m, p)? {
                        params.insert(p.name.clone(), v);
                    }
                }
                if method.name == "services.set_key" && !params.contains_key("key") {
                    let mut key = String::new();
                    std::io::stdin()
                        .read_line(&mut key)
                        .map_err(|e| Error::usage(format!("stdin: {e}")))?;
                    params.insert("key".into(), Value::String(key.trim().to_string()));
                }
                if method.name == "timeline.import"
                    && let Some(Value::String(otio)) = params.get("otio").cloned()
                {
                    params.insert("otio".into(), Value::String(read_text_arg(&otio)?));
                }
                vidcut_json::request_from_parts(&method.name, Some(Value::Object(params)))?
            }
        };
        Ok(Some(Action::Run(Box::new(self.envelope(request)?))))
    }

    fn envelope(&self, mut request: Request) -> Result<Envelope> {
        for p in request.paths_mut() {
            *p = std::path::absolute(&*p)
                .map_err(|e| Error::usage(format!("{}: {e}", p.display())))?;
        }
        Ok(Envelope {
            request,
            if_rev: self.if_rev,
            dry_run: self.dry_run,
            client: Some(self.client()),
        })
    }

    fn client(&self) -> Client {
        Client::new(ClientKind::Cli, self.client.clone())
    }
}

fn value(m: &ArgMatches, p: &Param) -> Result<Option<Value>> {
    let id = p.name.as_str();
    let v = match &p.kind {
        Kind::Flag => m.get_flag(id).then_some(Value::Bool(true)),
        Kind::Bool => m.get_one::<bool>(id).map(|b| json!(b)),
        Kind::Int => m.get_one::<i64>(id).map(|n| json!(n)),
        Kind::Float => m.get_one::<f64>(id).map(|n| json!(n)),
        Kind::Text | Kind::Choice(_) => m.get_one::<String>(id).map(|s| json!(s)),
        Kind::List(item) => match **item {
            Kind::Int => m
                .get_many::<i64>(id)
                .map(|v| json!(v.copied().collect::<Vec<_>>())),
            Kind::Float => m
                .get_many::<f64>(id)
                .map(|v| json!(v.copied().collect::<Vec<_>>())),
            _ => m
                .get_many::<String>(id)
                .map(|v| json!(v.filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>())),
        },
        Kind::Json => match m.get_one::<String>(id) {
            Some(text) => Some(read_json_arg(text)?),
            None => None,
        },
        Kind::NameOrJson => match m.get_one::<String>(id) {
            Some(text) if is_name(text) => Some(json!(text)),
            Some(text) => Some(read_json_arg(text)?),
            None => None,
        },
    };
    Ok(match v {
        Some(Value::Array(mut a)) if p.scalar && a.len() == 1 => a.pop(),
        v => v,
    })
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./:=@,".contains(c))
        && !s.is_empty()
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub(crate) fn rpc_command(project: Option<&std::path::Path>, request: &Request) -> String {
    let method = request.method();
    let mut params = serde_json::to_value(request)
        .ok()
        .and_then(|mut v| v.as_object_mut().and_then(|o| o.remove("params")))
        .unwrap_or_else(|| Value::Object(Default::default()));
    if let Some(obj) = params.as_object_mut()
        && method == "export.start"
        && obj.get("background") == Some(&Value::Bool(false))
    {
        obj.remove("background");
    }
    let project = (!request.is_projectless()).then_some(project).flatten();
    let params = shell_quote(&params.to_string());
    match project {
        Some(p) => format!(
            "vidcut -p {} rpc {method} {params}",
            shell_quote(&p.display().to_string())
        ),
        None => format!("vidcut rpc {method} {params}"),
    }
}

pub(crate) fn command_line(project: &std::path::Path, request: &Request) -> Option<String> {
    let method = request.method();
    if CUSTOM.contains(&method.as_str()) {
        return None;
    }
    let m = self::method(&method)?;
    let params = serde_json::to_value(request)
        .ok()
        .and_then(|mut v| v.as_object_mut()?.remove("params"))
        .unwrap_or(Value::Null);
    let mut words: Vec<String> = vec!["vidcut".into(), "-p".into(), project.display().to_string()];
    words.extend(m.name.split('.').map(cli_name));
    let mut flags = Vec::new();
    for p in &m.params {
        let v = &params[&p.name];
        if v.is_null() {
            continue;
        }
        let text = |v: &Value| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let values: Vec<String> = match (&p.kind, v) {
            (Kind::Flag, Value::Bool(true)) => vec![],
            (Kind::Flag, _) => continue,
            (Kind::List(_), Value::Array(a)) => a.iter().map(text).collect(),
            (Kind::Json, v) => vec![v.to_string()],
            (Kind::NameOrJson, Value::String(s)) => vec![s.clone()],
            (Kind::NameOrJson, v) => vec![v.to_string()],
            (_, v) => vec![text(v)],
        };
        match p.position {
            Some(_) => words.extend(values),
            None if p.kind == Kind::Flag => flags.push(format!("--{}", cli_name(&p.name))),
            None => {
                for value in values {
                    flags.push(format!("--{}", cli_name(&p.name)));
                    flags.push(value);
                }
            }
        }
    }
    words.extend(flags);
    shlex::try_join(words.iter().map(String::as_str)).ok()
}

fn is_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn read_text_arg(arg: &str) -> Result<String> {
    if arg == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| Error::usage(format!("stdin: {e}")))?;
        Ok(s)
    } else if let Some(file) = arg.strip_prefix('@') {
        std::fs::read_to_string(file).map_err(|e| Error::usage(format!("{file}: {e}")))
    } else {
        Ok(arg.to_string())
    }
}

fn read_json_arg(arg: &str) -> Result<Value> {
    let text = read_text_arg(arg)?;
    serde_json::from_str(&text).map_err(|e| Error::usage(format!("not JSON: {e}")))
}

fn read_batch(file: &str) -> Result<Vec<Request>> {
    let text = if file == "-" {
        let mut s = String::new();
        std::io::stdin()
            .read_to_string(&mut s)
            .map_err(|e| Error::usage(format!("stdin: {e}")))?;
        s
    } else {
        std::fs::read_to_string(file).map_err(|e| Error::usage(format!("{file}: {e}")))?
    };
    let values: Vec<(usize, Box<RawValue>)> = if text.trim_start().starts_with('[') {
        let v: Vec<Box<RawValue>> =
            serde_json::from_str(&text).map_err(|e| Error::usage(format!("{file}: {e}")))?;
        v.into_iter().enumerate().collect()
    } else {
        text.lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with("//"))
            .map(|(i, l)| {
                serde_json::from_str::<Box<RawValue>>(l)
                    .map(|v| (i, v))
                    .map_err(|e| Error::usage(format!("{file}:{}: {e}", i + 1)))
            })
            .collect::<Result<_>>()?
    };
    values
        .into_iter()
        .map(|(i, raw)| {
            let e = vidcut_json::envelope_from_str(raw.get()).map_err(|e| {
                Error::new(e.code, format!("{file} entry {}: {}", i + 1, e.message))
            })?;
            if e.if_rev.is_some() || e.dry_run {
                return Err(Error::usage(format!(
                    "{file} entry {}: put --if-rev/--dry-run on the command line",
                    i + 1
                )));
            }
            Ok(e.request)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_commands::{
        CueRef, SoundCommand, StripRef, SubtitlesCommand, TimelineCommand, WindowCommand,
    };
    use vidcut_project::model::NextIds;

    #[test]
    fn every_command_group_says_what_it_is_for() {
        fn unexplained(cmd: &Command, out: &mut Vec<String>) {
            for sub in cmd.get_subcommands() {
                if sub.has_subcommands() && sub.get_about().is_none_or(|a| a.to_string().is_empty())
                {
                    out.push(sub.get_name().to_string());
                }
                unexplained(sub, out);
            }
        }
        let mut out = Vec::new();
        unexplained(&command(), &mut out);
        assert_eq!(out, Vec::<String>::new());
    }

    #[test]
    fn the_command_line_is_valid() {
        command().debug_assert();
    }

    #[test]
    fn rpc_command_omits_project_flag_for_projectless_requests() {
        let project = std::path::Path::new("show.vidcut");
        assert_eq!(
            rpc_command(
                Some(project),
                &Request::Project(vidcut_commands::ProjectCommand::PreferencesSet(
                    Default::default()
                )),
            ),
            "vidcut rpc preferences.set '{}'"
        );
        assert_eq!(
            rpc_command(
                Some(project),
                &Request::Window(vidcut_commands::WindowCommand::PlayerToggle { viewer: None }),
            ),
            r#"vidcut -p show.vidcut rpc player.toggle '{"viewer":null}'"#
        );
        let req: Request = serde_json::from_value(serde_json::json!({
            "method": "proxy.generate",
            "params": { "media": "m1" }
        }))
        .unwrap();
        assert_eq!(
            rpc_command(Some(std::path::Path::new("my talk.vidcut")), &req),
            r#"vidcut -p 'my talk.vidcut' rpc proxy.generate '{"auto":false,"media":"m1"}'"#
        );
    }

    #[test]
    fn mixer_preview_takes_a_bus_as_its_strip() {
        let cli = Cli::try_parse_from(["vidcut", "mixer", "preview", "B2", "-6"]).unwrap();
        let Some(Action::Run(env)) = cli.action().unwrap() else {
            panic!("mixer preview runs a request");
        };
        let b2 = vidcut_project::model::Bus::next_id(&[vidcut_project::model::Bus::first()]);
        assert_eq!(
            env.request,
            Request::Sound(SoundCommand::MixerPreview {
                strip: StripRef::from(b2),
                volume_db: -6.0,
            })
        );
    }

    #[test]
    fn an_empty_list_value_gives_an_empty_list() {
        let cli = Cli::try_parse_from(["vidcut", "track", "set", "A1", "--outputs", ""]).unwrap();
        let Some(Action::Run(env)) = cli.action().unwrap() else {
            panic!("a track command runs a request");
        };
        let Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
            outputs, ..
        })) = env.request
        else {
            panic!("track set is a track.set request");
        };
        assert_eq!(outputs, Some(Vec::<vidcut_project::model::BusId>::new()));
    }

    #[test]
    fn subtitles_set_word_style_matches_the_request() {
        use vidcut_project::model::SubtitleStyle;

        let cli = Cli::try_parse_from([
            "vidcut",
            "subtitles",
            "set-word",
            "q1",
            "1",
            "--style",
            r##"{"color":"#ff0000"}"##,
        ])
        .unwrap();
        let Some(Action::Run(env)) = cli.action().unwrap() else {
            panic!("a subtitle command runs a request");
        };
        assert_eq!(
            env.request,
            Request::Subtitles(SubtitlesCommand::SubtitlesSetWord {
                cue: CueRef::Id(NextIds::first().alloc_cue()),
                word: 1,
                style: SubtitleStyle {
                    color: Some("#ff0000".into()),
                    ..SubtitleStyle::default()
                },
            })
        );
    }

    #[test]
    fn subtitles_set_style_matches_the_request() {
        use vidcut_project::model::{SubtitleAlign, SubtitleStyle};

        let cli = Cli::try_parse_from([
            "vidcut",
            "subtitles",
            "set",
            "q1",
            "--style",
            r#"{"align":"left","position":[0.25,0.4]}"#,
        ])
        .unwrap();
        let Some(Action::Run(env)) = cli.action().unwrap() else {
            panic!("a subtitle command runs a request");
        };
        assert_eq!(
            env.request,
            Request::Subtitles(SubtitlesCommand::SubtitlesSet(
                vidcut_commands::SubtitlesSet {
                    cue: CueRef::Id(NextIds::first().alloc_cue()),
                    text: None,
                    start: None,
                    end: None,
                    place: None,
                    words: None,
                    speaker: None,
                    color: None,
                    style: Some(SubtitleStyle {
                        align: Some(SubtitleAlign::Left),
                        position: Some([0.25, 0.4]),
                        ..SubtitleStyle::default()
                    }),
                }
            ))
        );
    }

    #[test]
    fn cli_exposes_every_schema_method_without_editor_names() {
        let root = command();
        let forbidden = concat!("Re", "solve");
        for m in methods() {
            let mut cur = &root;
            for seg in m.name.split('.') {
                let cli_seg = cli_name(seg);
                cur = cur
                    .find_subcommand(&cli_seg)
                    .unwrap_or_else(|| panic!("CLI missing subcommand for {}", m.name));
            }
            if let Some(about) = cur.get_about() {
                assert!(
                    !about.to_string().contains(forbidden),
                    "CLI help for {} mentions forbidden name",
                    m.name
                );
            }
        }
    }

    #[test]
    fn cli_gui_layout_lock_supports_toggle_and_explicit_booleans() {
        let toggle = Cli::try_parse_from(["vidcut", "gui", "layout", "lock"]).unwrap();
        let Some(Action::Run(env)) = toggle.action().unwrap() else {
            panic!("run");
        };
        assert_eq!(
            env.request,
            Request::Window(WindowCommand::GuiLayoutLock { locked: None })
        );

        let on = Cli::try_parse_from(["vidcut", "gui", "layout", "lock", "true"]).unwrap();
        let Some(Action::Run(env)) = on.action().unwrap() else {
            panic!("run");
        };
        assert_eq!(
            env.request,
            Request::Window(WindowCommand::GuiLayoutLock { locked: Some(true) })
        );

        let off = Cli::try_parse_from(["vidcut", "gui", "layout", "lock", "false"]).unwrap();
        let Some(Action::Run(env)) = off.action().unwrap() else {
            panic!("run");
        };
        assert_eq!(
            env.request,
            Request::Window(WindowCommand::GuiLayoutLock {
                locked: Some(false)
            })
        );
    }
}
