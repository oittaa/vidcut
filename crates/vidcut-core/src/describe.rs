use serde_json::Value;
use vidcut_project::model::SheetId;

use vidcut_commands::{ClipRef, HolderRef};
use vidcut_project::lookup;
use vidcut_project::model::{
    ClipId, Compound, GeneratorKind, MarkerId, Media, Project, TimelineId,
};
use vidcut_project::time::{DurationSpec, Keyword, RangeSpec, TimeSpec};

mod set;

pub fn describe(
    sheet_id: &SheetId,
    method: &str,
    params: &Value,
    project: Option<&Project>,
) -> String {
    describe_at(sheet_id, method, params, project, None)
}

pub(crate) fn describe_at(
    sheet_id: &SheetId,
    method: &str,
    params: &Value,
    project: Option<&Project>,
    playhead: Option<i64>,
) -> String {
    let d = Words {
        params,
        project,
        playhead,
    };
    match method {
        "project.set" => d.project_set(),
        "project.open" => format!("Open {}", d.file("path")),
        "project.create" => format!("Create {}", d.file("path")),
        "media.add" => format!("Import {}", d.files("paths")),
        "media.add_folder" => format!("Import folder {}", d.file("path")),
        "media.remove" => format!("Remove {}", d.media("media")),
        "media.relink" if d.params.get("path").is_some_and(|v| !v.is_null()) => {
            format!("Relink {} to {}", d.media("media"), d.file("path"))
        }
        "media.relink" => format!(
            "Relink {} from {}",
            d.media_or("media", "missing media"),
            d.files("search")
        ),
        "media.rename" => format!("Rename {} to {}", d.media("media"), d.text("name")),
        "services.set_key" => format!("Keep the key of {}", d.text("service")),
        "media.subclip" => format!("Create subclip {} of {}", d.text("name"), d.media("media")),
        "media.subclip_set" => format!("Change the limits of subclip {}", d.media("media")),
        "media.set" => d.media_set(),
        "media.marks.set" if params["compound"].is_string() => {
            let k = d.pooled_compound();
            d.marks_set(
                sheet_id,
                format!("Source marks of {}", d.source_name()),
                k.map(|k| k.contents().marks),
                None,
            )
        }
        "media.marks.set" if params["timeline"].is_string() => {
            let marks = params["timeline"].as_str().and_then(|q| {
                let p = project?;
                let id = lookup::timelines::find(p, q).ok()?;
                p.timeline_contents()
                    .find(|(t, _)| t.id == id)
                    .map(|(_, s)| s.marks)
            });
            d.marks_set(
                sheet_id,
                format!("Source marks of {}", d.source_name()),
                marks,
                None,
            )
        }
        "media.marks.clear" if params["compound"].is_string() || params["timeline"].is_string() => {
            format!("Clear the source marks of {}", d.source_name())
        }
        "media.marks.set" => {
            let media = set::source_media(project, &d.list("media"));
            d.marks_set(
                sheet_id,
                format!("Source marks of {}", d.media("media")),
                media.map(|m| &m.marks),
                media,
            )
        }
        "speakers.set" => d.speaker_set(),
        "speakers.join" => "Join speakers".into(),
        "speakers.link" => "Link speaker".into(),
        "speakers.assign" => "Assign words to speaker".into(),
        "speakers.match" => "Match speakers by voice".into(),
        "speakers.reset" => "Reset speaker data".into(),
        "media.marks.clear" => format!("Clear the source marks of {}", d.media("media")),
        "media.flags.add" => format!("Flag {} {}", d.flagged(sheet_id), d.text("color")),
        "media.flags.clear" if d.params["color"].is_string() => {
            format!(
                "Clear the {} flag of {}",
                d.text("color"),
                d.flagged(sheet_id)
            )
        }
        "media.flags.clear" => format!("Clear the flags of {}", d.flagged(sheet_id)),
        "tape.marks.set" => format!("Source Tape marks: {}", d.in_out(sheet_id)),
        "tape.marks.clear" => "Clear the Source Tape marks".into(),
        "media.move" => format!("Move {} to bin {}", d.media("media"), d.bin("bin")),
        "multicam.create" => format!("Sync {}", d.media("media")),
        "multicam.clip" => format!("New multicam clip of {}", d.media("media")),
        "multicam.cut" => format!("Cut to Angle {}", d.text("angle")),
        "multicam.switch" => match d.text("angle").as_str() {
            "next" => "Next Angle".to_string(),
            "previous" => "Previous Angle".to_string(),
            n => format!("Switch to Angle {n}"),
        },
        "multicam.smart_switch" => "Multicam SmartSwitch".into(),
        "multicam.remove" => format!("Remove synced group {}", d.text("group")),
        "multicam.rename" => format!(
            "Rename synced group {} to {}",
            d.text("group"),
            d.text("name")
        ),
        "viewer.marks.set" => format!("Multi Source marks: {}", d.in_out(sheet_id)),
        "viewer.marks.clear" => "Clear the Multi Source marks".to_string(),
        "multicam.pick" => format!("Choose camera {}", d.text("media")),
        "multicam.set" => format!("Set the places in synced group {}", d.text("group")),
        "multicam.place" => format!(
            "Move {} in synced group {}",
            d.media("media"),
            d.text("group")
        ),
        "multicam.move" => format!(
            "Move synced group {} to bin {}",
            d.text("group"),
            d.bin("bin")
        ),
        "proxy.generate" if d.flag("auto") => format!(
            "Make proxies by themselves: {}",
            d.media_or("media", "the pool")
        ),
        "proxy.generate" => format!("Make proxies: {}", d.media_or("media", "every video")),
        "proxy.remove" => format!("Remove proxies: {}", d.media_or("media", "all")),
        "bins.add" => format!("New bin {}", d.text("path")),
        "bins.remove" => format!("Delete bin {}", d.text("path")),
        "bins.rename" => format!("Rename bin {} to {}", d.text("path"), d.text("to")),
        "timeline.new" => match d.text("name").as_str() {
            "" => "New timeline".to_string(),
            name => format!("New timeline {name}"),
        },
        "timeline.open" => format!("Set {} as Current Timeline", d.timeline("timeline")),
        "timeline.rename" => format!(
            "Rename timeline {} to {}",
            d.timeline("timeline"),
            d.text("name")
        ),
        "timeline.duplicate" => match d.text("timeline").as_str() {
            "" => "Duplicate the timeline".to_string(),
            _ => format!("Duplicate timeline {}", d.timeline("timeline")),
        },
        "timeline.delete" => format!("Delete timeline {}", d.timeline("timeline")),
        "timeline.set" if params.as_object().is_some_and(|o| o.len() == 1) => {
            match params["render"].as_str() {
                Some("entire") => "Render Entire Timeline".to_string(),
                Some(_) => "Render In/Out Range".to_string(),
                None if params["clip_filter"].is_object() => "Filter the clips".to_string(),
                None if params["monitor"].is_string() => format!("Monitor {}", d.text("monitor")),
                None if params["offline_ref"].as_str() == Some("") => {
                    "Unlink offline reference clip".to_string()
                }
                None if params["offline_ref"].is_string() => {
                    "Link offline reference clip".to_string()
                }
                None if params["offline_offset"].is_i64() => {
                    "Change offline reference offset".to_string()
                }
                None if params["offline_offset_locked"].is_boolean() => {
                    "Toggle offline reference offset lock".to_string()
                }
                None => "Change the timeline settings".to_string(),
            }
        }
        "timeline.set" => match params["timeline"].is_null() {
            true => "Change the timeline settings".to_string(),
            false => format!("Change the settings of timeline {}", d.timeline("timeline")),
        },
        "timeline.import" => match d.text("mode").as_str() {
            "append" => format!("Import timeline {} after the last clip", d.file("path")),
            "replace" => format!("Import timeline {}, replacing the timeline", d.file("path")),
            "compound" => format!("Import timeline {} as a compound clip", d.file("path")),
            "media" => format!("Import the media of {}", d.file("path")),
            _ => format!("Import timeline {}", d.file("path")),
        },
        "edit.append" => format!("Append {}", d.source()),
        "edit.smart_insert" => format!("Smart Insert {}", d.source()),
        "edit.insert" => format!("Insert {} at {}", d.source(), d.time(sheet_id, "at")),
        "edit.overwrite" => format!("Overwrite {} at {}", d.source(), d.time(sheet_id, "at")),
        "edit.ripple_overwrite" => format!("Ripple Overwrite {}", d.source()),
        "edit.fit_to_fill" => format!("Fit to Fill {}", d.source()),
        "edit.replace_clip" => format!("Replace {} at {}", d.source(), d.time(sheet_id, "at")),
        "edit.place_on_top" => format!("Place On Top {} at {}", d.source(), d.time(sheet_id, "at")),
        "edit.close_up" => format!("Close Up at {}", d.time(sheet_id, "at")),
        "edit.source_overwrite" => format!("Source Overwrite {}", d.source()),
        "edit.split" => d.split(sheet_id),
        "edit.join" if d.list("clips").len() > 1 => format!("Join {}", d.clips(sheet_id, "clips")),
        "edit.join" => format!("Join the clips at {}", d.time(sheet_id, "at")),
        "edit.dissolve" if d.flag("all") => format!("Add {} to all edits", asked(&d).1),
        "edit.dissolve" if !d.list("clips").is_empty() => {
            format!("Add {} to {}", asked(&d).1, d.clips(sheet_id, "clips"))
        }
        "edit.dissolve" => format!(
            "Add {} at {}{}",
            asked(&d).0,
            d.time(sheet_id, "at"),
            d.track_or_v1()
        ),
        "edit.transition" => format!(
            "Make the transition at {}{} {}",
            d.time(sheet_id, "at"),
            d.track_or(
                if !d.params["audio_transition"].is_null() && d.params["transition"].is_null() {
                    "A1"
                } else {
                    "V1"
                }
            ),
            asked(&d).0
        ),
        "edit.remove_transition" if d.flag("all") => {
            "Clear the transitions from all edits".to_string()
        }
        "edit.remove_transition" => {
            format!(
                "Make the edit at {}{} a cut",
                d.time(sheet_id, "at"),
                d.track_or_v1()
            )
        }
        "edit.delete" if d.flag("lift") => format!(
            "Delete {}{}, leaving a gap",
            d.clips(sheet_id, "clips"),
            d.place(sheet_id, "clips", None)
        ),
        "edit.delete" => format!(
            "Delete {}{}",
            d.clips(sheet_id, "clips"),
            d.place(sheet_id, "clips", None)
        ),
        "edit.delete_range" => format!("Delete {}", d.range(sheet_id, "range")),
        "edit.delete_ranges" => "Delete selected ranges".into(),
        "edit.close_gap" => format!("Close the gap at {}", d.time(sheet_id, "at")),
        "edit.delete_gaps" => "Delete Gaps".into(),
        "edit.move" => format!(
            "Move {} to {}{}",
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "to"),
            d.on_track()
                .or_else(|| d.track_of(sheet_id, "clips"))
                .unwrap_or_default()
        ),
        "edit.nudge" => format!("Nudge {} {}", d.clips(sheet_id, "clips"), d.by(sheet_id)),
        "edit.replace" => format!(
            "Replace {} with {}",
            d.clips(sheet_id, "onto"),
            d.clips(sheet_id, "clip")
        ),
        "edit.raise" if d.flag("keep_row") => {
            format!("Move {} on Its Layer", d.clips(sheet_id, "clip"))
        }
        "edit.raise" => format!("Put {} on Top", d.clips(sheet_id, "clip")),
        "edit.flatten_layers" => "Flatten Audio Track Layers".into(),
        "edit.trim" => format!(
            "Trim the {} of {} {}{}",
            d.edge(),
            d.clips(sheet_id, "clip"),
            d.by(sheet_id),
            d.place(sheet_id, "clip", d.params["edge"].as_str())
        ),
        "edit.roll" => format!(
            "Roll the cut {} {} {}{}",
            match d.params["edge"].as_str() {
                Some("head") => "before",
                _ => "after",
            },
            d.clips(sheet_id, "clip"),
            d.by(sheet_id),
            d.place(sheet_id, "clip", d.params["edge"].as_str())
        ),
        "edit.slip" => format!(
            "Slip {} {}{}",
            d.clips(sheet_id, "clip"),
            d.by(sheet_id),
            d.place(sheet_id, "clip", None)
        ),
        "edit.compound" => format!("New Compound Clip of {}", d.clips(sheet_id, "clips")),
        "take.create" => format!("Take Selector on {}", d.clips(sheet_id, "clip")),
        "take.add" => format!("Add a take to {}", d.clips(sheet_id, "clip")),
        "take.select" => format!(
            "Use take {} of {}",
            d.text("take"),
            d.clips(sheet_id, "clip")
        ),
        "take.remove" => format!(
            "Delete take {} of {}",
            d.text("take"),
            d.clips(sheet_id, "clip")
        ),
        "take.slip" => format!(
            "Slip a take of {} {}",
            d.clips(sheet_id, "clip"),
            d.by(sheet_id)
        ),
        "take.ripple" => match d.params["on"].as_bool() {
            Some(true) => format!("Ripple Take on for {}", d.clips(sheet_id, "clip")),
            _ => format!("Ripple Take off for {}", d.clips(sheet_id, "clip")),
        },
        "take.finalize" => format!("Finalize Take of {}", d.clips(sheet_id, "clip")),
        "edit.compound_range" => "New Compound Clip of In to Out".to_string(),
        "media.compound" => "Create Compound Clip of In to Out".to_string(),
        "media.compound_remove" => "Delete Compound Clip".to_string(),
        "edit.decompose" => format!("Decompose {}", d.clips(sheet_id, "clips")),
        "compound.open" => match d.text("compound").as_str() {
            "" => format!("Open Compound Clip {}", d.clips(sheet_id, "clip")),
            id => format!("Open Compound Clip {id}"),
        },
        "compound.close" => "Close Compound Clip".to_string(),
        "compound.set" => match d.params["name"].as_str() {
            Some(name) => format!("Rename Compound Clip to {name}"),
            None => "Set Compound Clip Starting Timecode".to_string(),
        },
        "edit.slide" => format!(
            "Slide {} {}{}",
            d.clips(sheet_id, "clips"),
            d.by(sheet_id),
            d.place(sheet_id, "clips", None)
        ),
        "edit.ripple_gap" => format!(
            "Ripple the {} of the gap on {} {}",
            d.edge(),
            d.text("track"),
            d.by(sheet_id)
        ),
        "edit.audio_roll" => format!(
            "Move the audio cut at the {} of {} {}{}",
            d.edge(),
            d.clips(sheet_id, "clip"),
            d.by(sheet_id),
            d.place(sheet_id, "clip", d.params["edge"].as_str())
        ),
        "edit.ripple_delete_silence" => {
            format!("Ripple Delete Silence in {}", d.clips(sheet_id, "clips"))
        }
        "edit.detect_scene_cuts" => format!("Detect Scene Cuts in {}", d.clips(sheet_id, "clips")),
        "edit.trim_to_playhead" => format!(
            "Trim the {} of {} to the playhead",
            d.edge(),
            d.clips(sheet_id, "clips")
        ),
        "edit.roll_to_playhead" => format!(
            "Roll the {} of {} to the playhead",
            d.edge(),
            d.clips(sheet_id, "clips")
        ),
        "edit.change_duration" => format!(
            "Change the duration of {} to {}",
            d.clips(sheet_id, "clips"),
            d.length(sheet_id, "duration")
        ),
        "edit.change_speed" => format!(
            "Change the speed of {} to {}",
            d.clips(sheet_id, "clips"),
            match d.params["speed"].as_f64() {
                Some(0.0) => "a freeze frame".to_string(),
                Some(x) => format!("{}%", vidcut_project::model::Speed::percent(x)),
                None => "?".to_string(),
            }
        ),
        "edit.rate_stretch" => format!("Rate stretch {}", d.clips(sheet_id, "clip")),
        "speed.set" => format!(
            "Speed of {} at {} to {}",
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "at"),
            match d.params["speed"].as_f64() {
                Some(x) if vidcut_project::model::Speed::freezes(x) => "a freeze frame".to_string(),
                Some(x) => format!("{}%", vidcut_project::model::Speed::percent(x)),
                None => "?".to_string(),
            }
        ),
        "speed.freeze" => format!(
            "Freeze frame in {} at {}",
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "at")
        ),
        "speed.reverse" => format!(
            "Play {} {} at {}",
            d.clips(sheet_id, "clips"),
            if d.params["backward"] == false {
                "forward"
            } else {
                "backward"
            },
            d.time(sheet_id, "at")
        ),
        "speed.ease" => format!(
            "Ease of {} at {} to {}",
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "at"),
            match d.params["ease"].as_str() {
                Some("ease_in") => "Ease In",
                Some("ease_out") => "Ease Out",
                Some("ease_in_out") => "Ease In and Out",
                _ => "Linear",
            }
        ),
        "speed.move" => format!(
            "{} speed of {} at {} to {}",
            if d.params["slide"] == true {
                "Slide"
            } else {
                "Move"
            },
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "at"),
            d.time(sheet_id, "to")
        ),
        "speed.clear" => format!("Clear Timing Points of {}", d.clips(sheet_id, "clips")),
        "edit.copy" if !params["cues"].is_null() => format!("Copy {}", d.cues(sheet_id, "cues")),
        "edit.copy" => format!("Copy {}", d.clips(sheet_id, "clips")),
        "edit.copy_ranges" => "Copy selected ranges".into(),
        "edit.cut" if d.params["range"].is_string() => {
            format!("Cut {}", d.range(sheet_id, "range"))
        }
        "edit.cut" if !params["ranges"].is_null() => "Cut selected ranges".into(),
        "edit.cut" if !params["cues"].is_null() => format!("Cut {}", d.cues(sheet_id, "cues")),
        "edit.cut" => format!("Cut {}", d.clips(sheet_id, "clips")),
        "edit.paste" => format!("Paste at {}", d.time(sheet_id, "at")),
        "track.add" => {
            let n = params["count"].as_u64().unwrap_or(1);
            let kind = d.text("kind");
            if n == 1 {
                format!("Add a {kind} track")
            } else {
                format!("Add {n} {kind} tracks")
            }
        }
        "track.remove" => format!("Remove track {}", d.text("track")),
        "track.move" => format!("Move track {} to {}", d.text("track"), d.text("to")),
        "track.set" => d.track_set(sheet_id),
        "bus.add" => format!("Add Bus {}", d.text("format")),
        "bus.set" => d.bus_set(),
        "bus.remove" => format!("Delete Bus {}", d.text("bus")),
        "send.add" => {
            let target = match params.get("bus") {
                Some(Value::Array(list)) => list
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" + "),
                _ => d.text("bus"),
            };
            format!("Add Bus Send {} to {target}", d.text("track"))
        }
        "send.set" => format!("Bus Send {} to {}", d.text("track"), d.text("bus")),
        "send.remove" => format!("Delete Bus Send {} to {}", d.text("track"), d.text("bus")),
        "insert.add" => format!(
            "Add {} to {}",
            effect_title(&params["effect"]),
            d.text("track")
        ),
        "insert.set" => {
            let (n, track) = (d.text("insert"), d.text("track"));
            match (params["on"].as_bool(), params.get("effect")) {
                (_, Some(e)) => format!("Replace Effect {n} on {track} with {}", effect_title(e)),
                (Some(true), None) => format!("Enable Effect {n} on {track}"),
                (Some(false), None) => format!("Disable Effect {n} on {track}"),
                (None, None) => format!("Effect {n} on {track}"),
            }
        }
        "insert.remove" => format!("Delete Effect {} on {}", d.text("insert"), d.text("track")),
        "insert.move" => {
            let (n, track) = (d.text("insert"), d.text("track"));
            let verb = if d.flag("copy") { "Copy" } else { "Move" };
            match params["to_track"].as_str().filter(|to| *to != track) {
                Some(to) => format!("{verb} Effect {n} of {track} to {to}"),
                None => format!("{verb} Effect {n} on {track}"),
            }
        }
        "automation.button" => match params["on"].as_bool() {
            Some(true) => "Automation On".into(),
            Some(false) => "Automation Off".into(),
            None => "Toggle Automation".into(),
        },
        "automation.add" => format!("Add {} Point on {}", param_title(params), d.text("track")),
        "automation.set" => {
            let given = |k: &str| params.get(k).is_some_and(|t| !t.is_null());
            let what = match (given("to"), given("shift")) {
                (true, _) => "Move {} Point",
                (false, true) => "Move {} Points",
                (false, false) => "Change {} Points",
            };
            format!(
                "{} on {}",
                what.replace("{}", param_title(params)),
                d.text("track")
            )
        }
        "automation.remove" => {
            format!(
                "Remove {} Points on {}",
                param_title(params),
                d.text("track")
            )
        }
        "automation.trim" => format!("Trim {} Range on {}", param_title(params), d.text("track")),
        "automation.nudge" => format!("Nudge {} Range on {}", param_title(params), d.text("track")),
        "automation.draw" => format!("Draw {} Points on {}", param_title(params), d.text("track")),
        "automation.cut" => format!("Cut {} Points on {}", param_title(params), d.text("track")),
        "automation.paste" => format!("Paste Automation on {}", d.text("track")),
        "automation.clear" => format!("Clear Track Automation of {}", d.text("track")),
        "automation.record" => "Record Automation".into(),
        "vca.assign" => match params["vca"].as_str() {
            Some(vca) => format!("Assign {} to {vca}", d.text("strip")),
            None => format!("No VCA for {}", d.text("strip")),
        },
        "vca.set" => d.vca_set(),
        "clip.set" => d.clip_set(sheet_id),
        "clip.normalize" => format!(
            "Normalize the audio levels of {}",
            d.clips(sheet_id, "clips")
        ),
        "clip.link" => format!("Link {}", d.clips(sheet_id, "clips")),
        "clip.unlink" => format!("Unlink {}", d.clips(sheet_id, "clips")),
        "edit.resync" => match d.text("how").as_str() {
            "slip" => format!("Slip {} into place", d.clips(sheet_id, "clip")),
            "move" => format!("Move {} into place", d.clips(sheet_id, "clip")),
            "slip_others" => format!(
                "Slip the clips linked to {} into place",
                d.clips(sheet_id, "clip")
            ),
            "timecode" if d.ids(sheet_id, "clip").is_empty() => "Resync Clip".to_string(),
            "timecode" => format!("Resync {}", d.clips(sheet_id, "clip")),
            _ => format!(
                "Move the clips linked to {} into place",
                d.clips(sheet_id, "clip")
            ),
        },
        "clip.fade_to_playhead" if d.text("fade") == "out" => {
            format!("Fade Out to Playhead on {}", d.clips(sheet_id, "clips"))
        }
        "clip.fade_to_playhead" => format!("Fade In to Playhead on {}", d.clips(sheet_id, "clips")),
        "clip.batch_fades" => format!("Batch Fades on {}", d.clips(sheet_id, "clips")),
        "clip.paste_attributes" => format!("Paste Attributes to {}", d.clips(sheet_id, "clips")),
        "clip.remove_attributes" => format!("Remove Attributes of {}", d.clips(sheet_id, "clips")),
        "keyframes.add" => format!(
            "{} keyframe on {} at {}{}",
            set::title_case(&d.key_param()),
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "at"),
            match &d.params["value"] {
                Value::Null => String::new(),
                v => format!(", {}", d.key_value(v)),
            }
        ),
        "keyframes.add_audio" => format!("Add Audio Keyframe at {}", d.time(sheet_id, "at")),
        "keyframes.set" => format!(
            "Change {} of {}: {}",
            d.keyframes(sheet_id),
            d.clips(sheet_id, "clips"),
            d.key_change()
        ),
        "keyframes.move" => format!(
            "Move {} of {} {}",
            d.keyframes(sheet_id),
            d.clips(sheet_id, "clips"),
            d.by(sheet_id)
        ),
        "keyframes.remove" => format!(
            "Remove {} of {}",
            d.keyframes(sheet_id),
            d.clips(sheet_id, "clips")
        ),
        "keyframes.cut" => format!("Cut keyframes of {}", d.clips(sheet_id, "clip")),
        "keyframes.reverse" => format!("Reverse keyframes of {}", d.clips(sheet_id, "clip")),
        "keyframes.scale" if d.params.get("skew").is_some() => {
            format!("Skew keyframes of {}", d.clips(sheet_id, "clip"))
        }
        "keyframes.scale" => format!("Scale keyframes of {}", d.clips(sheet_id, "clip")),
        "keyframes.step" => format!("Step keyframes of {}", d.clips(sheet_id, "clip")),
        "keyframes.loop" => format!("Loop keyframes of {}", d.clips(sheet_id, "clip")),
        "keyframes.paste" => format!(
            "Paste keyframes on {} at {}",
            d.clips(sheet_id, "clips"),
            d.time(sheet_id, "at")
        ),
        "marks.set" => d.marks_set(
            sheet_id,
            "Timeline marks".into(),
            project.map(|p| p.marks(sheet_id)),
            None,
        ),
        "marks.clear" => "Clear the timeline marks".into(),
        "marks.clip" => "Mark Clip".into(),
        "markers.add" if d.params["media"].is_string() => format!(
            "Marker on {} at {}{}",
            d.media("media"),
            d.on_media(
                sheet_id,
                project.and_then(|p| media_named(p, &d.text("media"))),
                "at"
            ),
            d.named()
        ),
        "markers.add" if d.params["clip"].is_string() => format!(
            "Marker on {} at {}{}",
            d.clips(sheet_id, "clip"),
            d.time(sheet_id, "at"),
            d.named()
        ),
        "markers.add" => format!("Marker at {}{}", d.time(sheet_id, "at"), d.named()),
        "markers.move" => format!(
            "Move marker {} to {}",
            d.text("marker"),
            d.on_media(sheet_id, d.marker_media(&d.text("marker")), "to")
        ),
        "markers.set" => d.marker_set(sheet_id),
        "markers.remove" => format!("Remove marker {}", d.text("marker")),
        "subtitles.add" => format!(
            "Subtitle {} at {}",
            quoted(&d.text("text")),
            d.time(sheet_id, "at")
        ),
        "subtitles.set" => d.cue_set(sheet_id),
        "subtitles.set_word" => format!(
            "Style word {} of {}",
            d.params["word"].as_u64().unwrap_or(0) + 1,
            d.cues(sheet_id, "cue")
        ),
        "subtitles.move" if d.params["track"].is_string() => {
            format!("Move {} to {}", d.cues(sheet_id, "cues"), d.text("track"))
        }
        "subtitles.move" => format!("Move {} {}", d.cues(sheet_id, "cues"), d.by(sheet_id)),
        "subtitles.remove" => format!("Remove {}", d.cues(sheet_id, "cues")),
        "subtitles.split" => format!(
            "Split {} at {}",
            d.cues(sheet_id, "cue"),
            d.time(sheet_id, "at")
        ),
        "subtitles.join" => format!("Join {}", d.cues(sheet_id, "cues")),
        "subtitles.match_speaker" => {
            format!("Match the speaker's cues to {}", d.cues(sheet_id, "cue"))
        }
        "titles.add" => format!(
            "Title {} at {}",
            quoted(&d.text("text")),
            d.time(sheet_id, "at")
        ),
        "titles.set" => d.title_set(sheet_id),
        "generators.add" => format!("Generator at {}", d.time(sheet_id, "at")),
        "generators.set" => format!("Change generator {}", d.clips(sheet_id, "clip")),
        "adjustment.add" => format!("Adjustment clip at {}", d.time(sheet_id, "at")),
        "grade.mask.retrack" => "Track the red frames of the Magic Masks".into(),
        "picture.set" => d.picture_set(sheet_id),
        "effects.add" => format!("Add {} to {}", d.effect_name(), d.clips(sheet_id, "clips")),
        "effects.set" => format!(
            "Change effect {} of {}",
            d.effect(),
            d.clips(sheet_id, "clip")
        ),
        "effects.key" => format!("Key effect {} of {}", d.effect(), d.clips(sheet_id, "clip")),
        "effects.reset" => format!(
            "Reset effect {} of {}",
            d.effect(),
            d.clips(sheet_id, "clip")
        ),
        "effects.remove" => format!(
            "Remove effect {} of {}",
            d.effect(),
            d.clips(sheet_id, "clip")
        ),
        "effects.move" => format!(
            "Move effect {} of {} to {}",
            d.effect(),
            d.clips(sheet_id, "clip"),
            d.params["to"].as_u64().unwrap_or(0) + 1
        ),
        "comp.add" => format!(
            "Add {} to the composition of {}",
            d.text("tool").replace('_', " "),
            d.clips(sheet_id, "clip")
        ),
        "comp.set" => format!("Change {} of {}", d.text("node"), d.clips(sheet_id, "clip")),
        "comp.connect" => match d.params["from"].as_str() {
            Some(from) => format!(
                "Join {from} to {} of {}",
                d.text("node"),
                d.clips(sheet_id, "clip")
            ),
            None => format!(
                "Part an input of {} of {}",
                d.text("node"),
                d.clips(sheet_id, "clip")
            ),
        },
        "comp.rename" => format!(
            "Rename {} of {} to {}",
            d.text("node"),
            d.clips(sheet_id, "clip"),
            d.text("to")
        ),
        "comp.remove" => format!("Remove {} of {}", d.text("node"), d.clips(sheet_id, "clip")),
        "comp.paste" => {
            let copies = d.params["copy"].as_array().map_or(0, Vec::len);
            let what = match (d.params["node"].as_str(), copies) {
                (Some(n), _) => n.to_string(),
                (None, 1) => d.params["copy"][0]["name"]
                    .as_str()
                    .unwrap_or("a node")
                    .to_string(),
                (None, n) if n > 1 => format!("{n} nodes"),
                _ => "a node".to_string(),
            };
            format!("Paste {what} into {}", d.clips(sheet_id, "clip"))
        }
        "comp.key" => match d.params["value"].as_str() {
            Some(v) => format!(
                "Key {} of {} of {}",
                v.replace('_', " "),
                d.text("node"),
                d.clips(sheet_id, "clip")
            ),
            None => format!("Key {} of {}", d.text("node"), d.clips(sheet_id, "clip")),
        },
        "comp.reset" => format!("Reset {} of {}", d.text("node"), d.clips(sheet_id, "clip")),
        "comp.loop" => match (d.params["on"].as_bool(), d.params["ping_pong"].as_bool()) {
            (Some(false), _) => format!("Turn off the loop of {}", d.clips(sheet_id, "clip")),
            (_, Some(true)) => format!("Loop {} with Ping Pong", d.clips(sheet_id, "clip")),
            (_, Some(false)) => format!("Loop {} without Ping Pong", d.clips(sheet_id, "clip")),
            (Some(true), None) => format!("Loop {}", d.clips(sheet_id, "clip")),
            (None, None) => format!("Turn the loop of {} on or off", d.clips(sheet_id, "clip")),
        },
        "motion.add" => format!(
            "Add a motion path to {} of {}",
            d.params["node"].as_str().unwrap_or("a tracker"),
            d.clips(sheet_id, "clip")
        ),
        "motion.set" => format!(
            "Change the motion path of pattern {} of {} of {}",
            d.params["pattern"].as_u64().unwrap_or(1),
            d.params["node"].as_str().unwrap_or("a tracker"),
            d.clips(sheet_id, "clip")
        ),
        "motion.remove" => format!(
            "Remove motion paths of {} of {}",
            d.params["node"].as_str().unwrap_or("a tracker"),
            d.clips(sheet_id, "clip")
        ),
        "motion.find" => format!(
            "Find {} paths in {} of {}",
            d.params["subject"].as_str().unwrap_or("face"),
            d.params["node"].as_str().unwrap_or("a tracker"),
            d.clips(sheet_id, "clip")
        ),
        "motion.track" => format!(
            "Track {} of {}",
            d.params["node"].as_str().unwrap_or("a mask"),
            d.clips(sheet_id, "clip")
        ),
        "picture.stabilize" => format!("Stabilize {}", d.clips(sheet_id, "clip")),
        "picture.reframe" => format!("Smart Reframe {}", d.clips(sheet_id, "clips")),
        "picture.analyze_lens" => {
            format!("Analyze lens distortion of {}", d.clips(sheet_id, "clips"))
        }
        "picture.clear" => match d.params["tool"].as_str() {
            Some("crop") => format!("Reset the crop of {}", d.clips(sheet_id, "clips")),
            Some("lens_correction") => {
                format!(
                    "Reset the lens correction of {}",
                    d.clips(sheet_id, "clips")
                )
            }
            Some("dynamic_zoom") => {
                format!("Reset the Dynamic Zoom of {}", d.clips(sheet_id, "clips"))
            }
            Some("composite") => format!("Reset the composite of {}", d.clips(sheet_id, "clips")),
            Some("composition") => {
                format!("Remove the composition of {}", d.clips(sheet_id, "clips"))
            }
            Some("stabilization") => {
                format!("Reset the stabilization of {}", d.clips(sheet_id, "clips"))
            }
            Some(_) => format!("Reset the transform of {}", d.clips(sheet_id, "clips")),
            None => format!("Reset the picture of {}", d.clips(sheet_id, "clips")),
        },
        "grade.set" if d.flag("timeline") => "Change the timeline grade".into(),
        "grade.set" if group_grade(&d).is_some() => format!(
            "Change the {} grade of the color group of {}",
            group_grade(&d).unwrap_or_default(),
            d.clips(sheet_id, "clips")
        ),
        "grade.sizing.set" => format!("Change the Input Sizing of {}", d.clips(sheet_id, "clip")),
        "grade.keys.add" if d.flag("sizing") => {
            format!(
                "Add an Input Sizing keyframe to {}",
                d.clips(sheet_id, "clip")
            )
        }
        "grade.keys.set" if d.flag("sizing") => {
            format!(
                "Change Input Sizing keyframes of {}",
                d.clips(sheet_id, "clip")
            )
        }
        "grade.keys.move" if d.flag("sizing") => {
            format!(
                "Move Input Sizing keyframes of {}",
                d.clips(sheet_id, "clip")
            )
        }
        "grade.keys.remove" if d.flag("sizing") => {
            format!(
                "Remove Input Sizing keyframes of {}",
                d.clips(sheet_id, "clip")
            )
        }
        "grade.clear" if d.params["palette"] == "sizing" => {
            format!("Reset the Input Sizing of {}", d.clips(sheet_id, "clips"))
        }
        "grade.clear" if d.params["palette"] == "camera_raw" => {
            format!("Reset Camera Raw of {}", d.clips(sheet_id, "clips"))
        }
        "grade.clear" if d.params["palette"] == "effects" && d.flag("timeline") => {
            "Reset the effect of the timeline grade".into()
        }
        "grade.clear" if d.params["palette"] == "effects" && group_grade(&d).is_some() => format!(
            "Reset the effect of the {} grade of the color group of {}",
            group_grade(&d).unwrap_or_default(),
            d.clips(sheet_id, "clips")
        ),
        "grade.clear" if d.params["palette"] == "effects" => {
            format!("Reset the effect of {}", d.clips(sheet_id, "clips"))
        }
        "raw.set" => format!("Change Camera Raw of {}", d.clips(sheet_id, "clips")),
        "raw.reset" => format!("Reset Camera Raw of {}", d.clips(sheet_id, "clips")),
        "raw.sidecar" if d.params["action"] == "save" => {
            format!("Update Sidecar of {}", d.clips(sheet_id, "clip"))
        }
        "raw.sidecar" => format!("Reload Sidecar of {}", d.clips(sheet_id, "clip")),
        "grade.set" => format!("Change the grade of {}", d.clips(sheet_id, "clips")),
        "grade.clear" if d.flag("auto_color") => {
            format!("Reset the Auto Color of {}", d.clips(sheet_id, "clips"))
        }
        "grade.clear" if d.flag("all_layers") => {
            format!(
                "Reset all node stack layers of {}",
                d.clips(sheet_id, "clips")
            )
        }
        "grade.clear" if d.flag("timeline") => "Reset the timeline grade".into(),
        "grade.clear" if group_grade(&d).is_some() => format!(
            "Reset the {} grade of the color group of {}",
            group_grade(&d).unwrap_or_default(),
            d.clips(sheet_id, "clips")
        ),
        "grade.clear" => format!("Reset the grade of {}", d.clips(sheet_id, "clips")),
        "grade.auto_color" => format!("Auto Color on {}", d.clips(sheet_id, "clip")),
        "grade.qualifier.pick" => {
            format!("Pick the qualifier range of {}", d.clips(sheet_id, "clip"))
        }
        "gallery.grab" if d.params["memory"].is_string() => {
            format!(
                "Save Memory {} at {}",
                d.text("memory"),
                d.time(sheet_id, "at")
            )
        }
        "gallery.grab" => format!("Grab Still at {}", d.time(sheet_id, "at")),
        "gallery.label" => format!("Change the label of still {}", d.text("still")),
        "gallery.memory.copy" => format!(
            "Copy still {} to memory {}",
            d.text("still"),
            d.text("memory")
        ),
        "gallery.memory.to_still" => format!("Copy memory {} to Gallery", d.text("memory")),
        "gallery.memory.clear" => format!("Clear memory {}", d.text("memory")),
        "gallery.memory.load" if d.text("grade") == "timeline" => {
            format!("Load the timeline grade of memory {}", d.text("memory"))
        }
        "gallery.memory.load" => {
            format!(
                "Load Memory {} to {}",
                d.text("memory"),
                d.clips(sheet_id, "clips")
            )
        }
        "gallery.memory.apply" if d.text("grade") == "timeline" => {
            format!("Apply the timeline grade of memory {}", d.text("memory"))
        }
        "gallery.memory.apply" if !d.params["layer"].is_null() => format!(
            "Apply layer {} of memory {} to {}",
            d.text("layer"),
            d.text("memory"),
            d.clips(sheet_id, "clips")
        ),
        "gallery.memory.apply" => format!(
            "Apply the grade of memory {} to {}",
            d.text("memory"),
            d.clips(sheet_id, "clips")
        ),
        "gallery.move" => match d.list("stills").as_slice() {
            [one] => format!("Move still {one} to album {}", d.text("album")),
            many => format!("Move {} stills to album {}", many.len(), d.text("album")),
        },
        "gallery.import" => match d.list("paths").as_slice() {
            [_] => "Import still".into(),
            many => format!("Import {} stills", many.len()),
        },
        "gallery.export" => "Export stills".into(),
        "gallery.album.add" if d.text("kind") == "powergrade" => "Add PowerGrade Album".into(),
        "gallery.album.add" => "Add Still Album".into(),
        "color_group.add" => format!("Add {} into a new color group", d.clips(sheet_id, "clips")),
        "color_group.assign" => {
            format!(
                "Assign {} to color group {}",
                d.clips(sheet_id, "clips"),
                d.text("group")
            )
        }
        "color_group.unassign" => {
            format!("Remove {} from its color group", d.clips(sheet_id, "clips"))
        }
        "color_group.rename" => format!("Rename color group {}", d.text("group")),
        "color_group.remove" => format!("Delete color group {}", d.text("group")),
        "color_group.collapse" => format!(
            "Collapse the group grades of {}",
            d.clips(sheet_id, "clips")
        ),
        "color_group.version.add" => format!("Add a version to color group {}", d.text("group")),
        "color_group.version.load" => format!(
            "Load version {} of color group {}",
            d.text("version"),
            d.text("group")
        ),
        "color_group.version.rename" => format!(
            "Rename version {} of color group {}",
            d.text("version"),
            d.text("group")
        ),
        "color_group.version.remove" => match d.params["version"].as_u64() {
            None => format!(
                "Delete the other versions of color group {}",
                d.text("group")
            ),
            Some(n) => format!("Delete version {n} of color group {}", d.text("group")),
        },
        "color_group.version.next" => {
            format!("Load the next version of color group {}", d.text("group"))
        }
        "color_group.version.previous" => {
            format!(
                "Load the previous version of color group {}",
                d.text("group")
            )
        }
        "grade.version.add" => format!(
            "Add a {}grade version to {}",
            kind_word(&d),
            d.clips(sheet_id, "clips")
        ),
        "grade.version.load" => format!(
            "Load {}grade version {} of {}",
            kind_word(&d),
            d.text("version"),
            d.clips(sheet_id, "clips")
        ),
        "grade.version.rename" => format!(
            "Rename {}grade version {} of {}",
            kind_word(&d),
            d.text("version"),
            d.clips(sheet_id, "clips")
        ),
        "grade.version.set" => format!(
            "Set the render flags of {}grade version {} of {}",
            kind_word(&d),
            d.text("version"),
            d.clips(sheet_id, "clips")
        ),
        "grade.version.remove" => match d.params["version"].as_u64() {
            None => format!(
                "Delete the other {}grade versions of {}",
                kind_word(&d),
                d.clips(sheet_id, "clips")
            ),
            Some(n) => format!(
                "Delete {}grade version {n} of {}",
                kind_word(&d),
                d.clips(sheet_id, "clips")
            ),
        },
        "grade.version.next" => format!(
            "Load the next grade version of {}",
            d.clips(sheet_id, "clips")
        ),
        "grade.version.previous" => {
            format!(
                "Load the previous grade version of {}",
                d.clips(sheet_id, "clips")
            )
        }
        "grade.version.remove_unused" => {
            format!(
                "Delete the unused grade versions of {}",
                d.clips(sheet_id, "clips")
            )
        }
        "grade.version.to_local" => format!(
            "Copy a remote grade version of {} to local",
            d.clips(sheet_id, "clips")
        ),
        "grade.version.use" => match d.text("kind").as_str() {
            "remote" => "Use remote grades".to_string(),
            _ => "Use local grades".to_string(),
        },
        "grade.version.copy" => match d.text("to").as_str() {
            "remote" => "Copy local grades to remote".to_string(),
            _ => "Copy remote grades to local".to_string(),
        },
        "gallery.album.rename" => format!("Rename album {}", d.text("album")),
        "gallery.album.remove" => format!("Remove album {}", d.text("album")),
        "gallery.remove" => match d.list("stills").as_slice() {
            [one] => format!("Delete still {one}"),
            many => format!("Delete {} stills", many.len()),
        },
        "gallery.apply" if d.text("grade") == "timeline" => {
            format!("Apply the timeline grade of still {}", d.text("still"))
        }
        "gallery.apply" if !d.params["layer"].is_null() => format!(
            "Apply layer {} of still {} to {}",
            d.text("layer"),
            d.text("still"),
            d.clips(sheet_id, "clips")
        ),
        "gallery.apply" => format!(
            "Apply the grade of still {} to {}",
            d.text("still"),
            d.clips(sheet_id, "clips")
        ),
        "gallery.append" if d.text("grade") == "timeline" => format!(
            "Append the nodes of still {} to the timeline grade",
            d.text("still")
        ),
        "gallery.append" if d.flag("compound") => format!(
            "Append still {} as a compound node to {}",
            d.text("still"),
            d.clips(sheet_id, "clips")
        ),
        "gallery.append" => format!(
            "Append the nodes of still {} to {}",
            d.text("still"),
            d.clips(sheet_id, "clips")
        ),
        "grade.paste" if d.flag("timeline") => "Paste a node into the timeline grade".into(),
        "grade.paste" => format!(
            "Paste a node into the grade of {}",
            d.clips(sheet_id, "clips")
        ),
        "grade.share" => format!(
            "Save a node of {} as a shared node",
            d.clips(sheet_id, "clip")
        ),
        "grade.unshare" => format!(
            "Convert a shared node of {} to a corrector",
            d.clips(sheet_id, "clip")
        ),
        "grade.shared.add" => format!(
            "Add shared node {} to {}",
            d.text("shared"),
            d.clips(sheet_id, "clip")
        ),
        "grade.shared.delete" => format!("Delete shared node {}", d.text("shared")),
        "grade.ripple" if d.flag("group") => "Ripple Node Changes to Current Group".into(),
        "grade.ripple" => format!("Ripple Node Changes to {}", d.clips(sheet_id, "clips")),
        "grade.append_node" => format!("Append Node to {}", d.clips(sheet_id, "clips")),
        "grade.apply" if d.params["prior"] == 1 => "Apply Grade From One Clip Prior".into(),
        "grade.apply" if d.params["prior"] == 2 => "Apply Grade From Two Clips Prior".into(),
        "grade.apply" if d.params["clips"].is_null() => "Apply Grade".into(),
        "grade.apply" => format!("Apply Grade to {}", d.clips(sheet_id, "clips")),
        "grade.add"
        | "grade.remove"
        | "grade.connect"
        | "grade.input.remove"
        | "grade.alpha.add"
        | "grade.alpha.remove"
        | "grade.swap"
        | "grade.cleanup"
        | "grade.keys.add"
        | "grade.keys.set"
        | "grade.keys.move"
        | "grade.keys.remove"
        | "grade.window.add"
        | "grade.window.set"
        | "grade.window.remove"
        | "grade.window.convert"
        | "grade.window.paste"
        | "grade.window.track.set"
        | "grade.window.track.clear"
        | "grade.window.track.run"
        | "grade.window.move.add"
        | "grade.window.move.remove"
        | "grade.mask.click"
        | "grade.mask.paint"
        | "grade.mask.set"
        | "grade.mask.clear"
        | "grade.mask.track"
        | "grade.effect.add"
        | "grade.effect.set"
        | "grade.effect.key"
        | "grade.effect.reset"
        | "grade.effect.remove" => format!(
            "{} {}",
            match method {
                "grade.keys.add" if d.flag("edl") => "Add EDL marks to",
                "grade.keys.remove" if d.flag("edl") => "Remove the EDL marks of",
                "grade.add" => "Add a node to",
                "grade.remove" => "Remove a node from",
                "grade.input.remove" => "Remove a mixer input from",
                "grade.alpha.add" => "Add an Alpha Output to",
                "grade.alpha.remove" => "Remove the Alpha Output of",
                "grade.swap" => "Swap two nodes of",
                "grade.cleanup" => "Clean up the nodes of",
                "grade.keys.add" if d.params.get("window").is_some() =>
                    "Add a keyframe to a window of",
                "grade.keys.set" if d.params.get("window").is_some() =>
                    "Change keyframes of a window of",
                "grade.keys.move" if d.params.get("window").is_some() =>
                    "Move keyframes of a window of",
                "grade.keys.remove" if d.params.get("window").is_some() =>
                    "Remove keyframes of a window of",
                "grade.keys.add" => "Add a keyframe to",
                "grade.keys.set" => "Change keyframes of",
                "grade.keys.move" => "Move keyframes of",
                "grade.keys.remove" => "Remove keyframes of",
                "grade.window.add" => "Add a window to",
                "grade.window.set" if d.flag("frame_mode") => "Change a window on one frame of",
                "grade.window.set" => "Change a window of",
                "grade.window.move.add" => "Add a Frame mode keyframe to a window of",
                "grade.window.move.remove" => "Delete a Frame mode keyframe of a window of",
                "grade.window.remove" => "Remove a window from",
                "grade.window.convert" => "Turn a window into a curve in",
                "grade.window.paste" => "Paste a window into",
                "grade.window.track.set" => "Track a window of",
                "grade.window.track.clear" if d.params.get("frames").is_some() =>
                    "Clear frames of the track of a window of",
                "grade.window.track.clear" => "Clear the track of a window of",
                "grade.window.track.run" => "Run the tracker on a window of",
                "grade.mask.click" if d.flag("negative") =>
                    "Take a part away from the Magic Mask of",
                "grade.mask.click" => "Add to the Magic Mask of",
                "grade.mask.paint" if d.flag("subtract") =>
                    "Paint a part away from the Magic Mask of",
                "grade.mask.paint" => "Paint on the Magic Mask of",
                "grade.mask.set" if d.flag("reset") => "Reset the Mask Settings of",
                "grade.mask.set" => "Change the Magic Mask of",
                "grade.mask.clear" if d.params.get("click").is_some() =>
                    "Delete a Magic Mask click of",
                "grade.mask.clear" if d.params.get("at").is_some() =>
                    "Delete the Magic Mask clicks and strokes of a frame of",
                "grade.mask.clear" => "Clear the Magic Mask of",
                "grade.mask.track" => "Track the Magic Mask of",
                "grade.effect.add" => "Add an effect to",
                "grade.effect.set" => "Change an effect of",
                "grade.effect.key" => "Change an effect keyframe of",
                "grade.effect.reset" => "Reset an effect of",
                "grade.effect.remove" => "Remove an effect from",
                _ => "Link the nodes of",
            },
            match d.flag("timeline") {
                true => "the timeline grade".into(),
                false => format!("the grade of {}", d.clips(sheet_id, "clip")),
            }
        ),
        "grade.printer" => format!(
            "Printer points {} {:+} on {}",
            d.text("color"),
            d.params["points"].as_f64().unwrap_or(0.0),
            match d.flag("timeline") {
                true => "the timeline grade".into(),
                false => d.clips(sheet_id, "clips"),
            }
        ),
        "subtitles.import" if d.params["media"].is_string() => {
            format!("Insert subtitles {}", d.media("media"))
        }
        "subtitles.import" => format!("Import subtitles {}", d.file("path")),
        "subtitles.export" => format!("Export subtitles to {}", d.file("out")),
        "analyze.words" if d.params["range"].is_string() => {
            format!("Words in {}", d.range(sheet_id, "range"))
        }
        "analyze.words" => "Words in the speech".into(),
        "media.transcribe" => format!("Transcribe {}", d.media("media")),
        "media.transcripts.main" => {
            format!("Take the words of {} from a transcript", d.media("media"))
        }
        "media.words.set" if d.params["text"].is_string() => {
            format!("Correct words of {}", d.media("media"))
        }
        "media.words.set" if d.params["back"].as_bool() == Some(true) => {
            format!("Bring back words of {}", d.media("media"))
        }
        "media.words.set" => format!("Take words of {} from a transcript", d.media("media")),
        "media.leave_out" => format!(
            "{} {} word(s) of {}",
            if d.params["back"].as_bool() == Some(true) {
                "Bring back"
            } else {
                "Leave out"
            },
            d.params["words"].as_array().map_or(0, Vec::len),
            d.media("media")
        ),
        "edit.ripple_delete_words" => match d.params["words"].as_array().map(Vec::as_slice) {
            Some([one]) if one["text"].as_str().is_some_and(|t| !t.trim().is_empty()) => {
                format!(
                    "Ripple Delete {}",
                    quoted(one["text"].as_str().unwrap_or_default())
                )
            }
            words => format!("Ripple Delete {} word(s)", words.map_or(0, <[Value]>::len)),
        },
        "subtitles.transcribe" if d.params["range"].is_string() => {
            format!(
                "Create Subtitles from Audio in {}",
                d.range(sheet_id, "range")
            )
        }
        "subtitles.transcribe" => "Create Subtitles from Audio".into(),
        "subtitles.retime" if d.params["track"].is_string() => {
            format!("Re-time {} to the speech", d.text("track"))
        }
        "subtitles.retime" => "Re-time subtitles to the speech".into(),
        "subtitles.time_words" if !d.list("cues").is_empty() => {
            format!("Update Word Timings on {}", d.cues(sheet_id, "cues"))
        }
        "subtitles.time_words" if d.params["track"].is_string() => {
            format!("Synchronize Word Timings on {}", d.text("track"))
        }
        "subtitles.time_words" => "Synchronize Word Timings".into(),
        "export.start" => format!("Export {}", d.file("output")),
        "export.plan" => format!("Plan an export to {}", d.file("output")),
        "frame.render" => format!("Render the frame at {}", d.time(sheet_id, "at")),
        "frame.scope" => format!(
            "Render the {} of the frame at {}",
            params["scope"].as_str().unwrap_or("scope"),
            d.time(sheet_id, "at")
        ),
        "storyboard.render" => format!("Storyboard {}", d.file("out")),
        "presets.save" => format!("Save preset {}", d.text("name")),
        "presets.delete" => format!("Delete preset {}", d.text("name")),
        "preferences.set" => format!("Preferences: {}", compact(params)),
        "keys.set" => format!("Keys: {}", compact(params)),
        "keys.reset" => match params["action"].as_str() {
            Some(action) => format!("Default keys of {action}"),
            None => "Default keys".into(),
        },
        "history.undo" => "Undo".into(),
        "history.redo" => "Redo".into(),
        "history.mark" => match params["step"].as_u64() {
            Some(n) => format!("Name step {n} \u{201c}{}\u{201d}", d.text("name")),
            None => format!("Name this version \u{201c}{}\u{201d}", d.text("name")),
        },
        "history.unmark" => match params["step"].as_u64() {
            Some(n) => format!("Take the name off step {n}"),
            None => "Take the name off this version".into(),
        },
        "history.restore" => format!("Restore version {}", d.text("branch")),
        "history.revert" => format!("Revert step {}", d.text("step")),
        "history.go" => match params["step"].as_u64() {
            Some(0) => "Go back to the start of the undo history".into(),
            Some(n) => format!("Go to step {n} of the undo history"),
            None => "Go to a step of the undo history".into(),
        },
        "apply" => match params["label"].as_str() {
            Some(l) => l.to_string(),
            None => format!(
                "{} commands as one",
                params["commands"].as_array().map_or(0, Vec::len)
            ),
        },
        "viewer.set" => format!("Viewer: {}", d.viewer()),
        "viewer.guides" => match params["enabled"].as_bool() {
            Some(true) => "Framing guides on".into(),
            Some(false) => "Framing guides off".into(),
            None if params.as_object().is_some_and(|o| o.is_empty()) => {
                "Framing guides on or off".into()
            }
            None => format!("Viewer guides: {}", compact(params)),
        },
        "viewer.scopes" => format!("Viewer scopes: {}", compact(params)),
        "viewer.load" => format!("Show {} in the viewer", d.source_name()),
        "viewer.match_frame" => "Match Frame".into(),
        "viewer.swap" => "Swap Timeline and Source Viewer".into(),
        "player.play" => "Play".into(),
        "player.pause" => "Pause".into(),
        "player.toggle" => "Play or pause".into(),
        "player.seek" => format!("Go to {}", d.time(sheet_id, "at")),
        "player.step" => match params["frames"].as_i64() {
            Some(n) => format!("Step {}", frames(n)),
            None => format!("Step {} frames", params["frames"]),
        },
        "player.mute" => match params["mute"].as_bool() {
            Some(true) => "Mute the viewer".into(),
            Some(false) => "Unmute the viewer".into(),
            None => "Mute or unmute the viewer".into(),
        },
        "player.stats" => match params["show"].as_bool() {
            Some(true) => "Show stats for nerds".into(),
            Some(false) => "Hide stats for nerds".into(),
            None => "Show or hide stats for nerds".into(),
        },
        "player.audio_scrubbing" => match params["on"].as_bool() {
            Some(true) => "Audio scrubbing on".into(),
            Some(false) => "Audio scrubbing off".into(),
            None => "Audio scrubbing on or off".into(),
        },
        "player.post_roll" => match params["on"].as_bool() {
            Some(true) => "Playback post-roll on".into(),
            Some(false) => "Playback post-roll off".into(),
            None => "Playback post-roll on or off".into(),
        },
        "player.loop" => match params["on"].as_bool() {
            Some(true) => "Loop playback on".into(),
            Some(false) => "Loop playback off".into(),
            None => "Loop playback on or off".into(),
        },
        "player.bounds" if params["from"].is_null() => "Play without bounds".into(),
        "player.bounds" => format!("Play bounds: {}", compact(params)),
        "mixer.preview" => format!(
            "{} fader at {} (heard, not kept)",
            d.text("strip"),
            db(&params["volume_db"])
        ),
        "loudness.get" => "Read the loudness meter".into(),
        "loudness.reset" => "Reset the loudness meter".into(),
        "loudness.set" => {
            let mut parts = Vec::new();
            match params["running"].as_bool() {
                Some(true) => parts.push("start"),
                Some(false) => parts.push("pause"),
                None => {}
            }
            match params["absolute"].as_bool() {
                Some(true) => parts.push("show LUFS"),
                Some(false) => parts.push("show LU"),
                None => {}
            }
            match parts.is_empty() {
                true => "Loudness meter".into(),
                false => format!("Loudness meter: {}", parts.join(", ")),
            }
        }
        "pool.set" => format!("Media: {}", compact(params)),
        "selection.set" if !params["edit"].is_null() => format!(
            "{} {} nearest {} on {}",
            if params["add"] == true {
                "Add or take out"
            } else {
                "Select"
            },
            edit_side(&params["side"]),
            d.time(sheet_id, "edit"),
            params["track"].as_str().unwrap_or("V1")
        ),
        "selection.set" if !params["side"].is_null() => {
            format!("Select {}", edit_side(&params["side"]))
        }
        "selection.set"
            if !params["thumbnails"].is_null()
                && ["clips", "cues", "media", "stills"]
                    .iter()
                    .all(|k| params[*k].is_null()) =>
        {
            match d.list("thumbnails").is_empty() {
                true => "Select only the current thumbnail".into(),
                false => format!("Select thumbnails {}", d.clips(sheet_id, "thumbnails")),
            }
        }
        "selection.set"
            if !params["stills"].is_null()
                && ["clips", "cues", "media", "thumbnails"]
                    .iter()
                    .all(|k| params[*k].is_null()) =>
        {
            match d.list("stills").as_slice() {
                [] => "Deselect the stills".into(),
                ids => format!("Select stills {}", ids.join(", ")),
            }
        }
        "selection.set" => {
            let clips = d.list("clips");
            let cues = d.list("cues");
            let media = d.list("media");
            let has_ranges = params["ranges"].as_array().is_some();
            match (
                clips.is_empty(),
                cues.is_empty(),
                media.is_empty(),
                has_ranges,
            ) {
                (true, true, true, true) => {
                    let count = params["ranges"].as_array().map_or(0, Vec::len);
                    match count {
                        0 => "Clear selected ranges".into(),
                        1 => "Select 1 range".into(),
                        n => format!("Select {n} ranges"),
                    }
                }
                (true, true, true, false) => "Select nothing".into(),
                (false, _, _, _) => format!("Select {}", d.clips(sheet_id, "clips")),
                (true, false, _, _) => format!("Select {}", d.cues(sheet_id, "cues")),
                (true, true, false, _) => format!("Select {}", d.media("media")),
            }
        }
        "gui.show" => format!("Show {}", d.text("panel")),
        "gui.close" => format!("Close {}", d.text("panel")),
        "gui.viewer_overlay" => match params["on"].as_bool() {
            Some(true) => "Viewer overlay on".into(),
            Some(false) => "Viewer overlay off".into(),
            None => "Viewer overlay on or off".into(),
        },
        "gui.page" => format!("Show the {} page", d.text("page")),
        "gui.nodes" => match d.list("nodes") {
            n if n.is_empty() => "Select no nodes".into(),
            n => format!("Select nodes {}", n.join(", ")),
        },
        "gui.viewers" => format!("Viewers: {}", compact(params)),
        "gui.page_time" => format!("Effects page playhead: {}", compact(params)),
        "gui.target" => format!("Target track {}", d.text("track")),
        "gui.timeline" => format!("Timeline view: {}", compact(params)),
        "gui.stacked_timelines" => format!("Stacked timelines: {}", compact(params)),
        "gui.audio_zoom" => format!("Audio Track zoom: {} s", d.text("seconds")),
        "gui.workspace" => format!("Edit page layout: {}", compact(params)),
        "gui.screenshot" => "Screenshot".into(),
        "jobs.cancel" => format!("Cancel job {}", d.text("job")),
        "jobs.pause" => format!("Pause job {}", d.text("job")),
        "jobs.resume" => format!("Resume job {}", d.text("job")),
        "jobs.rewind" => format!("Rewind job {} to {}", d.text("job"), d.time(sheet_id, "to")),
        "render.add" => format!("Add {} to the render queue", d.file("output")),
        "render.update" => format!("Update render job {}", d.text("job")),
        "render.remove" => format!("Delete render jobs {}", d.list("jobs").join(", ")),
        "render.move" => format!("Move render job {} to {}", d.text("job"), d.text("to")),
        "render.rename" => format!("Rename render job {} to {}", d.text("job"), d.text("name")),
        "render.clear" if d.flag("all") => "Clear the render queue".into(),
        "render.clear" => "Clear the rendered jobs".into(),
        "render.clear_status" => match d.list("jobs").as_slice() {
            [] => "Clear the status of the render jobs".into(),
            jobs => format!("Clear the status of render jobs {}", jobs.join(", ")),
        },
        _ => {
            let p = compact(params);
            if p.is_empty() {
                method.to_string()
            } else {
                format!("{method} {p}")
            }
        }
    }
}

fn asked(d: &Words) -> (&'static str, &'static str) {
    if d.params["audio_transition"]["type"].as_str() == Some("cross_fade")
        && d.params["transition"].is_null()
    {
        return ("a cross fade", "cross fades");
    }
    match d.params["transition"]["type"].as_str() {
        Some("wipe") => ("a wipe", "wipes"),
        Some("push") => ("a push", "pushes"),
        Some("slide") => ("a slide", "slides"),
        Some("smooth_cut") => ("a smooth cut", "smooth cuts"),
        _ => ("a dissolve", "dissolves"),
    }
}

fn group_grade(d: &Words) -> Option<&'static str> {
    match d.text("group").as_str() {
        "pre" => Some("Pre-Clip"),
        "post" => Some("Post-Clip"),
        _ => None,
    }
}

fn kind_word(d: &Words) -> &'static str {
    match d.params["kind"].as_str() {
        Some("local") => "local ",
        Some("remote") => "remote ",
        _ => "",
    }
}

fn edit_side(side: &Value) -> &'static str {
    match side.as_str() {
        Some("out") => "the Out of the edit",
        Some("in") => "the In of the edit",
        Some("audio") => "the audio edit",
        _ => "the edit",
    }
}

fn compact(params: &Value) -> String {
    let Some(o) = params.as_object() else {
        return String::new();
    };
    o.iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| match v {
            Value::String(s) => format!("{k} {s}"),
            other => format!("{k} {other}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn clip_of(r: &HolderRef) -> Option<ClipId> {
    match r {
        HolderRef::Clip(ClipRef::Id(id)) => Some(*id),
        _ => None,
    }
}

fn quoted(text: &str) -> String {
    let plain = vidcut_project::cue_text::plain(text).replace('\n', " ");
    let short: String = plain.chars().take(40).collect();
    if short.len() < plain.len() {
        format!("\u{201c}{}\u{2026}\u{201d}", short.trim_end())
    } else {
        format!("\u{201c}{short}\u{201d}")
    }
}

fn db(v: &Value) -> String {
    v.as_f64().map_or("?".into(), |d| format!("{d:+.1} dB"))
}

fn frames(n: i64) -> String {
    if n.abs() == 1 {
        format!("{n} frame")
    } else {
        format!("{n} frames")
    }
}

struct Words<'a> {
    params: &'a Value,
    project: Option<&'a Project>,
    playhead: Option<i64>,
}

impl Words<'_> {
    fn text(&self, key: &str) -> String {
        match &self.params[key] {
            Value::String(s) => s.clone(),
            Value::Null => "?".into(),
            other => other.to_string(),
        }
    }

    fn flag(&self, key: &str) -> bool {
        self.params[key] == true
    }

    fn list(&self, key: &str) -> Vec<String> {
        match &self.params[key] {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn time(&self, sheet_id: &SheetId, key: &str) -> String {
        let one = |v: &Value| match v {
            Value::Number(n) => match (n.as_i64(), self.project) {
                (Some(f), Some(p)) => p.timecode(f),
                (Some(f), None) => format!("{f}f"),
                _ => n.to_string(),
            },
            Value::String(s) => match (TimeSpec::parse(s), self.project) {
                (Ok(t), Some(p)) => p
                    .time_context(sheet_id, self.playhead)
                    .resolve(&t)
                    .map_or_else(|_| self.unresolved(s), |f| p.timecode(f)),
                _ => self.unresolved(s),
            },
            _ => match (self.playhead, self.project) {
                (Some(f), Some(p)) => p.timecode(f),
                _ => "the playhead".into(),
            },
        };
        match &self.params[key] {
            Value::Array(a) if !a.is_empty() => a.iter().map(one).collect::<Vec<_>>().join(", "),
            v => one(v),
        }
    }

    fn length(&self, sheet_id: &SheetId, key: &str) -> String {
        let frames = match (&self.params[key], self.project) {
            (Value::Number(n), _) => n.as_i64(),
            (Value::String(s), Some(p)) => TimeSpec::parse(s)
                .ok()
                .and_then(|t| p.time_context(sheet_id, None).duration(&t).ok()),
            _ => None,
        };
        match (frames, self.project) {
            (Some(f), Some(p)) => p.length_timecode(f),
            _ => self.text(key),
        }
    }

    fn range(&self, sheet_id: &SheetId, key: &str) -> String {
        match (&self.params[key], self.project) {
            (Value::String(s), Some(p)) => RangeSpec::parse(s)
                .ok()
                .and_then(|r| p.time_context(sheet_id, None).range(&r).ok())
                .map_or_else(
                    || s.clone(),
                    |(a, b)| format!("{}\u{2013}{}", p.timecode(a), p.timecode(b)),
                ),
            (Value::String(s), None) => s.clone(),
            (Value::Null, _) => "the timeline marks".into(),
            (other, _) => other.to_string(),
        }
    }

    fn source_range(&self) -> Option<String> {
        let s = self.params["range"].as_str()?;
        let p = self.project?;
        let media = media_named(p, self.list("media").first()?)?;
        let (a, b) = crate::editor::media_context(p, media, None)
            .range(&RangeSpec::parse(s).ok()?)
            .ok()?;
        Some(format!(
            "{}\u{2013}{}",
            p.clip_timecode(media, a),
            p.clip_timecode(media, b)
        ))
    }

    fn media(&self, key: &str) -> String {
        let ids = self.list(key);
        if ids.is_empty() {
            return "?".into();
        }
        let name = |id: &String| {
            let p = self.project;
            (p.and_then(|p| media_named(p, id)).map(|m| m.name.clone()))
                .or_else(|| {
                    let t = p.zip(id.parse().ok()).and_then(|(p, t)| p.find_timeline(t));
                    t.map(|t| t.name.clone())
                })
                .unwrap_or_else(|| id.clone())
        };
        match ids.len() {
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    fn flagged(&self, sheet_id: &SheetId) -> String {
        match self.list("media").is_empty() {
            true => self.clips(sheet_id, "clips"),
            false => self.media("media"),
        }
    }

    fn timeline(&self, key: &str) -> String {
        let ids = self.list(key);
        let name = |id: &String| {
            (self.project)
                .and_then(|p| {
                    lookup::timelines::find(p, id)
                        .ok()
                        .and_then(|t| p.find_timeline(t).map(|t| t.name.clone()))
                })
                .unwrap_or_else(|| id.clone())
        };
        match ids.len() {
            0 => "?".into(),
            1..=3 => ids.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} and {} more", name(&ids[0]), n - 1),
        }
    }

    fn media_or(&self, key: &str, all: &str) -> String {
        if self.list(key).is_empty() {
            all.into()
        } else {
            self.media(key)
        }
    }

    fn ids(&self, sheet_id: &SheetId, key: &str) -> Vec<HolderRef> {
        let refs = self.list(key).into_iter().filter_map(|r| r.parse().ok());
        refs.map(|r| match (self.project, r) {
            (Some(p), HolderRef::Clip(r @ ClipRef::At(_))) => HolderRef::Clip(
                crate::editor::resolve_clip(p, sheet_id, &r, None).map_or(r, ClipRef::Id),
            ),
            (_, r) => r,
        })
        .collect()
    }

    fn clip_name(&self, sheet_id: &SheetId, id: &HolderRef) -> String {
        let Some(p) = self.project else {
            return id.to_string();
        };
        let cue = match id {
            HolderRef::Cue(q) => p.cue(sheet_id, *q),
            HolderRef::Clip(_) => None,
        };
        match clip_of(id).and_then(|c| p.any_clip(sheet_id, c)) {
            Some(c) => match (&c.name, &c.title()) {
                (Some(n), _) if !n.is_empty() => n.clone(),
                (_, Some(t)) => quoted(&t.label()),
                _ => p.clip_name(&c).unwrap_or_else(|| id.to_string()),
            },
            None => cue.map_or_else(
                || id.to_string(),
                |q| quoted(&vidcut_project::cue_text::plain(&q.text).replace('\n', " ")),
            ),
        }
    }

    fn names_of(&self, sheet_id: &SheetId, ids: &[HolderRef]) -> String {
        match ids {
            [] => "the selected clips".into(),
            [one] => self.clip_name(sheet_id, one),
            [a, b] if self.clip_name(sheet_id, a) != self.clip_name(sheet_id, b) => {
                format!(
                    "{} and {}",
                    self.clip_name(sheet_id, a),
                    self.clip_name(sheet_id, b)
                )
            }
            _ => format!("{} clips", ids.len()),
        }
    }

    fn clips(&self, sheet_id: &SheetId, key: &str) -> String {
        self.names_of(sheet_id, &self.ids(sheet_id, key))
    }

    fn place(&self, sheet_id: &SheetId, key: &str, edge: Option<&str>) -> String {
        let ids = self.ids(sheet_id, key);
        let (Some(p), [id]) = (self.project, ids.as_slice()) else {
            return String::new();
        };
        let Some((t, c)) = clip_of(id).and_then(|id| p.find_clip(sheet_id, id)) else {
            return String::new();
        };
        let clip = p.tracks(sheet_id).at(t).clips.at(c);
        let at = match edge {
            Some("tail") => clip.end(),
            _ => clip.start,
        };
        format!(
            " at {} on {}",
            p.timecode(at),
            p.tracks(sheet_id).at(t).place()
        )
    }

    fn track_of(&self, sheet_id: &SheetId, key: &str) -> Option<String> {
        let p = self.project?;
        let ids = self.ids(sheet_id, key);
        let (t, _) = p.find_clip(sheet_id, clip_of(ids.first()?)?)?;
        Some(format!(" on {}", p.tracks(sheet_id).at(t).place()))
    }

    fn track_or_v1(&self) -> String {
        self.track_or("V1")
    }

    fn track_or(&self, default: &str) -> String {
        format!(" on {}", self.params["track"].as_str().unwrap_or(default))
    }

    fn on_media(&self, sheet_id: &SheetId, media: Option<&Media>, key: &str) -> String {
        let (Some(m), Some(p)) = (media, self.project) else {
            return self.time(sheet_id, key);
        };
        match &self.params[key] {
            Value::Number(n) => n
                .as_i64()
                .map_or_else(|| n.to_string(), |f| p.clip_timecode(m, f)),
            Value::String(s) => match TimeSpec::parse(s) {
                Ok(t) => crate::editor::media_context(p, m, None)
                    .resolve(&t)
                    .map_or_else(|_| self.unresolved(s), |f| p.clip_timecode(m, f)),
                Err(_) => self.unresolved(s),
            },
            _ => self.time(sheet_id, key),
        }
    }

    fn marker_media(&self, id: &str) -> Option<&Media> {
        let id: MarkerId = id.parse().ok()?;
        self.project?
            .media
            .iter()
            .find(|m| m.markers.iter().any(|k| k.id == id))
    }

    fn unresolved(&self, s: &str) -> String {
        match TimeSpec::parse(s) {
            Ok(TimeSpec::Keyword(Keyword::Playhead)) => "the playhead".into(),
            _ => s.to_string(),
        }
    }

    fn frame(&self, sheet_id: &SheetId, v: &Value) -> Option<i64> {
        match v {
            Value::Number(n) => n.as_i64(),
            Value::String(s) => self
                .project?
                .time_context(sheet_id, self.playhead)
                .resolve(&TimeSpec::parse(s).ok()?)
                .ok(),
            Value::Null => self.playhead,
            _ => None,
        }
    }

    fn split(&self, sheet_id: &SheetId) -> String {
        let at = self.time(sheet_id, "at");
        let only = self.ids(sheet_id, "clips");
        let frames: Option<Vec<i64>> = match &self.params["at"] {
            Value::Array(a) => a.iter().map(|v| self.frame(sheet_id, v)).collect(),
            v => self.frame(sheet_id, v).map(|f| vec![f]),
        };
        let (Some(p), Some(frames)) = (self.project, frames) else {
            return match only.as_slice() {
                [] => format!("Split at {at}"),
                ids => format!("Split {} at {at}", self.names_of(sheet_id, ids)),
            };
        };
        let mut groups = std::collections::HashSet::new();
        let cut: Vec<(HolderRef, String)> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| !only.is_empty() || !t.locked)
            .flat_map(|t| t.every_clip().map(move |c| (c, t)))
            .filter(|(c, t)| match only.is_empty() {
                true => t.clip(c.id).is_some(),
                false => only.iter().any(|r| clip_of(r) == Some(c.id)),
            })
            .filter(|(c, _)| frames.iter().any(|&f| c.start < f && f < c.end()))
            .filter(|(c, _)| c.link.is_none_or(|l| groups.insert(l)))
            .map(|(c, t)| (HolderRef::Clip(ClipRef::Id(c.id)), t.place()))
            .collect();
        match cut.as_slice() {
            [] => format!("Split at {at}"),
            [(id, track)] => format!("Split {} at {at} on {track}", self.clip_name(sheet_id, id)),
            _ => {
                let ids: Vec<HolderRef> = cut.iter().map(|(id, _)| id.clone()).collect();
                format!("Split {} at {at}", self.names_of(sheet_id, &ids))
            }
        }
    }

    fn on_track(&self) -> Option<String> {
        self.params["track"].as_str().map(|t| format!(" on {t}"))
    }

    fn files(&self, key: &str) -> String {
        let paths = self.list(key);
        let name = |p: &String| {
            std::path::Path::new(p)
                .file_name()
                .map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned())
        };
        match paths.len() {
            0 => "?".into(),
            1..=3 => paths.iter().map(name).collect::<Vec<_>>().join(", "),
            n => format!("{} files", n),
        }
    }

    fn file(&self, key: &str) -> String {
        match self.params[key].as_str() {
            Some(p) => std::path::Path::new(p)
                .file_name()
                .map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned()),
            None => "?".into(),
        }
    }

    fn bin(&self, key: &str) -> String {
        match self.params[key].as_str() {
            Some("") | None => "Master".into(),
            Some(b) => b.to_string(),
        }
    }

    fn pooled_compound(&self) -> Option<&Compound> {
        let p = self.project?;
        let id =
            vidcut_edit::ops::compound::pooled_id(p, self.params["compound"].as_str()?).ok()?;
        p.pooled_compound(id)
    }

    fn source_name(&self) -> String {
        if self.params["adjustment"].as_bool() == Some(true) {
            return vidcut_project::model::Clip::ADJUSTMENT_CLIP.to_string();
        }
        if let Some(q) = self.params["timeline"].as_str() {
            let id = q.parse::<TimelineId>().ok();
            return self
                .project
                .and_then(|p| {
                    p.timelines
                        .iter()
                        .find(|t| Some(t.id) == id || t.name.eq_ignore_ascii_case(q))
                })
                .map_or_else(|| q.to_string(), |t| t.name.clone());
        }
        if let Some(q) = self.params["compound"].as_str() {
            return self
                .pooled_compound()
                .map_or(q.to_string(), |k| k.name.clone());
        }
        let made = serde_json::from_value::<GeneratorKind>(self.params["generator"].clone())
            .ok()
            .and_then(|kind| vidcut_edit::ops::generators::made(kind, &Default::default()).ok());
        match made {
            Some(g) => vidcut_project::generators::name(&g).to_string(),
            None => self.media("media"),
        }
    }

    fn source(&self) -> String {
        let what = if self.flag("tape") {
            "the Source Tape span".to_string()
        } else {
            let range = match (self.source_range(), self.params["range"].as_str()) {
                (Some(r), _) => format!(" {r}"),
                (None, Some(r)) => format!(" {r}"),
                (None, None) => String::new(),
            };
            format!("{}{range}", self.source_name())
        };
        let only = if self.flag("audio_only") {
            " (audio only)"
        } else if self.flag("video_only") {
            " (video only)"
        } else {
            ""
        };
        format!("{what}{only}{}", self.on_track().unwrap_or_default())
    }

    fn in_out(&self, sheet_id: &SheetId) -> String {
        let part = |key: &str, label: &str| match &self.params[key] {
            Value::Null => None,
            _ => Some(format!("{label} {}", self.time(sheet_id, key))),
        };
        let duration = match &self.params["duration"] {
            Value::Null => None,
            _ => Some(format!("Duration {}", self.marked_duration(sheet_id, None))),
        };
        let parts: Vec<String> = [part("in", "In"), part("out", "Out"), duration]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            "unchanged".into()
        } else {
            parts.join(", ")
        }
    }

    fn marked_duration(&self, sheet_id: &SheetId, media: Option<&Media>) -> String {
        let spec = match &self.params["duration"] {
            Value::Number(n) => n.as_i64().map(|n| DurationSpec(TimeSpec::Frames(n))),
            Value::String(s) => DurationSpec::parse(s).ok(),
            _ => None,
        };
        let (Some(DurationSpec(spec)), Some(p)) = (spec, self.project) else {
            return self.text("duration");
        };
        let context = match media {
            Some(m) => crate::editor::media_context(p, m, None),
            None => p.time_context(sheet_id, None),
        };
        match context.duration(&spec) {
            Ok(n) if spec.is_relative() && n > 0 => format!("+{}", frames(n)),
            Ok(n) if spec.is_relative() => frames(n),
            Ok(n) => match media {
                Some(m) => p.clip_timecode(m, n),
                None => p.length_timecode(n),
            },
            Err(_) => self.text("duration"),
        }
    }

    fn edge(&self) -> String {
        match self.params["edge"].as_str() {
            Some("head") => "start".into(),
            Some("tail") => "end".into(),
            Some(e) => e.to_string(),
            None => "edge".into(),
        }
    }

    fn by(&self, sheet_id: &SheetId) -> String {
        let n = match &self.params["by"] {
            Value::String(s) => match (vidcut_project::time::TimeSpec::parse(s), self.project) {
                (Ok(t), Some(p)) => p.time_context(sheet_id, None).duration(&t).ok(),
                _ => return format!("by {s}"),
            },
            v => v.as_i64(),
        };
        match n {
            Some(n) if n > 0 => format!("by +{}", frames(n)),
            Some(n) => format!("by {}", frames(n)),
            None => format!("to {}", self.time(sheet_id, "to")),
        }
    }

    fn effect_name(&self) -> &'static str {
        serde_json::from_value::<vidcut_project::model::EffectType>(self.params["kind"].clone())
            .map_or("an effect", vidcut_project::model::EffectType::name)
    }

    fn effect(&self) -> u64 {
        self.params["effect"].as_u64().unwrap_or(0) + 1
    }

    fn keyframes(&self, sheet_id: &SheetId) -> String {
        let count = |key: &str| match &self.params[key] {
            Value::Array(a) => a.len(),
            Value::Null => 0,
            _ => 1,
        };
        let name = self.key_param();
        match (count("frames") + count("at"), count("at")) {
            (0, _) => format!("the {name} keyframes"),
            (1, 1) => format!("the {name} keyframe at {}", self.time(sheet_id, "at")),
            (1, _) => format!("a {name} keyframe"),
            (n, _) => format!("{n} {name} keyframes"),
        }
    }

    fn key_param(&self) -> String {
        let param = &self.params["param"];
        param["value"]
            .as_str()
            .or(param.as_str())
            .unwrap_or("volume")
            .replace('_', " ")
    }

    fn key_value(&self, v: &Value) -> String {
        match &self.params["param"] {
            Value::Null => db(v),
            Value::String(s) if s == "volume" => db(v),
            _ => v.to_string(),
        }
    }

    fn key_change(&self) -> String {
        let p = self.params;
        let mut parts = Vec::new();
        if !p["value"].is_null() {
            parts.push(self.key_value(&p["value"]));
        }
        if !p["by"].is_null() {
            parts.push(format!("by {}", self.key_value(&p["by"])));
        }
        if let Some(e) = p["ease"].as_str() {
            parts.push(
                match e {
                    "ease_in" => "Ease In",
                    "ease_out" => "Ease Out",
                    "ease_in_out" => "Ease In and Out",
                    _ => "Linear",
                }
                .to_string(),
            );
        }
        if p.get("in").is_some() || p.get("out").is_some() {
            parts.push("the curve".into());
        }
        parts.join(", ")
    }

    fn cues(&self, sheet_id: &SheetId, key: &str) -> String {
        let names: Vec<String> = self
            .list(key)
            .iter()
            .map(|r| {
                let cue = self.project.and_then(|p| {
                    let r = r.parse().ok()?;
                    let id = crate::editor::resolve_cue(p, sheet_id, &r, self.playhead).ok()?;
                    p.cue(sheet_id, id)
                });
                match cue {
                    Some(c) => quoted(&c.text),
                    None => r.clone(),
                }
            })
            .collect();
        match names.as_slice() {
            [] => "?".into(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} and {} more", rest.len()),
        }
    }

    fn named(&self) -> String {
        match self.params["name"].as_str() {
            Some(n) if !n.is_empty() => format!(" \u{201c}{n}\u{201d}"),
            _ => String::new(),
        }
    }

    fn viewer(&self) -> String {
        if let Some(mode) = self.params["mode"].as_str() {
            return match mode {
                "timeline" => "Timeline".into(),
                "source_clip" => "Source Clip".into(),
                "source_tape" => "Source Tape".into(),
                "multi_source" => "Multi Source".into(),
                m => m.to_string(),
            };
        }
        let mut parts = Vec::new();
        if let Some(d) = self.params["display"].as_str() {
            parts.push(match d {
                "auto" => "Auto".into(),
                "source_timecode" => "Source Timecode".into(),
                "source_frame" => "Source Frame".into(),
                "record_timecode" => "Record Timecode".into(),
                "record_frame" => "Record Frame".into(),
                "timer1" => "Timer 1".into(),
                "timer2" => "Timer 2".into(),
                other => other.to_string(),
            });
        }
        if self.params["reset_timer1"] == true {
            parts.push("Reset Timer 1".into());
        }
        if let Some(text) = self.params["paste"].as_str() {
            parts.push(format!("Paste {text}"));
        }
        if let Some(angle) = self.params["angle"].as_str() {
            parts.push(format!("Camera of {angle}"));
        }
        match self.params["alone"].as_bool() {
            Some(true) => parts.push("One Camera".into()),
            Some(false) => parts.push("Grid".into()),
            None => {}
        }
        match parts.as_slice() {
            [] => "?".into(),
            [one] => one.clone(),
            _ => parts.join(", "),
        }
    }
}

fn effect_title(effect: &Value) -> &'static str {
    match effect.as_str() {
        Some("noise_reduction") => "Noise Reduction",
        Some("reverb") => "Reverb",
        _ => "Effect",
    }
}

fn param_title(params: &Value) -> &'static str {
    match params["param"].as_str() {
        Some("pan") => "Pan",
        Some("mute") => "Mute",
        _ => "Fader",
    }
}

fn media_named<'a>(p: &'a Project, id: &str) -> Option<&'a Media> {
    p.media(id.parse().ok()?)
}

#[cfg(test)]
mod tests {
    use super::describe_at;
    use serde_json::json;
    use vidcut_project::model::{Project, Settings};

    #[test]
    fn media_marks_describe_names_timeline_target() {
        let mut p = Project::new(Settings::default());
        let tl = p.new_timeline("Source Cut".into(), String::new());
        let id = tl.id;
        p.add_timeline(tl);

        assert_eq!(
            describe_at(
                &p.open_sheet(),
                "media.marks.set",
                &json!({ "timeline": id, "in": "10f", "out": "40f" }),
                Some(&p),
                None
            ),
            "Source marks of Source Cut: In none → 01:00:00:10, Out none → 01:00:01:10"
        );
        assert_eq!(
            describe_at(
                &p.open_sheet(),
                "media.marks.clear",
                &json!({ "timeline": id }),
                Some(&p),
                None
            ),
            "Clear the source marks of Source Cut"
        );
    }

    #[test]
    fn grade_effect_requests_and_effects_palette_clear_describe_cleanly() {
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.effect.add",
                &json!({ "clip": "c1" }),
                None,
                None
            ),
            "Add an effect to the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.effect.set",
                &json!({ "timeline": true }),
                None,
                None
            ),
            "Change an effect of the timeline grade"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.effect.key",
                &json!({ "clip": "c1" }),
                None,
                None
            ),
            "Change an effect keyframe of the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.effect.reset",
                &json!({ "clip": "c1" }),
                None,
                None
            ),
            "Reset an effect of the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.effect.remove",
                &json!({ "clip": "c1" }),
                None,
                None
            ),
            "Remove an effect from the grade of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.clear",
                &json!({ "clips": ["c1"], "palette": "effects" }),
                None,
                None
            ),
            "Reset the effect of c1"
        );
        assert_eq!(
            describe_at(
                &vidcut_project::model::SheetId::Draft,
                "grade.clear",
                &json!({ "timeline": true, "palette": "effects" }),
                None,
                None
            ),
            "Reset the effect of the timeline grade"
        );
    }
}
