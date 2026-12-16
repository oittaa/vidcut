use crate::ops;
use crate::validate::sound_problems;
use vidcut_commands::{EditCommand, Request};
use vidcut_project::error::{Error, Result};
use vidcut_project::fader::{FADER, PAN, TRIM_DB};
use vidcut_project::lookup;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, Compound, Cue, Generator, Project, TrackClip, TrackView};
use vidcut_project::shared::Shared;
use vidcut_project::time::{MOST_FRAMES, near};

pub(crate) fn clip(c: &Clip, was: Option<&Clip>) -> Vec<String> {
    let checked = was.and_then(|was| was.picture.as_ref());
    let mut v = Vec::new();
    if c.duration < 1 {
        v.push(format!("duration {} < 1", c.duration));
    }
    if !(0.0..=1.0).contains(&c.phase) {
        v.push(format!("phase {} outside 0..1", c.phase));
    }
    v.extend(far(frames(c)));
    v.extend(c.speed.as_ref().and_then(|s| s.problem()));
    if c.speed.is_some() && !c.takes_speed() {
        v.push("a clip with no source media has a speed".into());
    }
    if let Some(Generator::FourColorGradient(g)) = &c.generator() {
        v.extend(g.problem());
    }
    if c.is_block() {
        let kinds = [
            c.generator().is_some(),
            c.title().is_some(),
            c.compound().is_some(),
            c.is_adjustment(),
        ];
        let sound = c.compound().is_some() && !c.video;
        let mixed = (c.audio.as_ref()).map(|a| a.stream == 0 && a.channels.is_empty());
        if kinds.into_iter().filter(|&b| b).count() != 1 {
            v.push("two of title, generator, compound clip and adjustment clip in one".into());
        }
        if c.media().is_some() {
            v.push("a title, generator, compound or adjustment clip with source media".into());
        }
        if sound && mixed != Some(true) {
            v.push("the sound of a compound clip needs `audio` with stream 0, no channels".into());
        }
        if !sound && mixed.is_some() {
            v.push("a title, generator, compound or adjustment clip with its own sound".into());
        }
        if !c.video && !sound && !c.is_offline() {
            v.push("a clip with no picture and no sound".into());
        }
    }
    let checks = [
        c.picture
            .as_ref()
            .filter(|x| checked.is_none_or(|was| !Shared::ptr_eq(was, x)))
            .and_then(|x| ops::picture::checked(x).err()),
        c.title().and_then(|t| ops::titles::checked(t).err()),
        c.color
            .as_ref()
            .and_then(|x| ops::check_clip_color(x).err()),
        (c.markers.iter()).find_map(|k| ops::check_marker_color(&k.color).err()),
    ];
    v.extend(checks.into_iter().flatten().map(|e| e.message));
    let mut v: Vec<String> = v
        .into_iter()
        .map(|why| format!("{}: {why}", c.id))
        .collect();
    v.extend(ops::motion::violation(c));
    v.extend(c.audio.iter().flat_map(|a| sound_problems(c, a)));
    v
}

pub(crate) fn track(t: TrackView<'_>) -> Vec<String> {
    let id = &t.id;
    let mut v = Vec::new();
    if !FADER.contains(&t.volume_db) {
        v.push(format!(
            "track {id} volume {} dB outside -100..10 dB",
            t.volume_db
        ));
    }
    if !TRIM_DB.contains(&t.trim_db) {
        v.push(format!(
            "track {id} trim {} dB outside -18..24 dB",
            t.trim_db
        ));
    }
    if !PAN.contains(&t.pan) {
        v.push(format!("track {id} pan {} outside -100..100", t.pan));
    }
    let checks = [
        t.automation.problem(),
        t.dynamics
            .as_ref()
            .and_then(vidcut_project::dynamics::problem),
        ops::inserts::problem(t),
        (t.dialogue_leveler.as_ref()).and_then(vidcut_project::leveler::problem),
        (t.equalizer.as_ref()).and_then(vidcut_project::equalizer::track::problem),
    ];
    let checks = checks.into_iter().flatten();
    v.extend(checks.map(|why| format!("track {id}: {why}")));
    v
}

pub fn compound(k: &Compound) -> Vec<String> {
    let mut v = Vec::new();
    if k.id.is_empty() {
        v.push("a compound has no id".into());
    }
    if k.sequence_id.trim().is_empty() {
        v.push(format!("compound {}: its sequence_id is empty", k.id));
    }
    if k.sheet.drop_frame && !k.sheet.fps.has_drop_frame() {
        v.push(format!(
            "compound {} counts drop-frame at {}",
            k.id, k.sheet.fps
        ));
    }
    if k.sheet.start_tc < 0 {
        v.push("compound clip starts before 00:00:00:00".into());
    }
    if k.frames < 0 {
        v.push(format!(
            "compound {} has negative length {}",
            k.id, k.frames
        ));
    }
    v.extend(far([k.frames, k.sheet.start_tc]).map(|why| format!("compound {}: {why}", k.id)));
    v
}

pub(crate) fn cue(c: &Cue) -> Vec<String> {
    let mut v = Vec::new();
    if c.duration < 1 {
        v.push(format!("{}: duration {} < 1", c.id, c.duration));
    }
    v.extend(far([c.start, c.duration]).map(|why| format!("{}: {why}", c.id)));
    let styles = c.words.iter().filter_map(|w| w.style.as_ref());
    let checks = [
        ops::subtitles::checked_words(&c.text, c.duration, &c.times()).err(),
        styles
            .map(lookup::subtitles::checked_style)
            .find_map(Result::err),
        lookup::subtitles::checked_color(c.color.as_deref(), "cue").err(),
    ];
    let checks = checks.into_iter().flatten();
    v.extend(checks.map(|e| format!("{}: {}", c.id, e.message)));
    v
}

fn copied(t: &TrackClip) -> Option<String> {
    let own = || t.automation.problem();
    alone(&t.clip).or_else(|| own().map(|why| format!("{}: {why}", t.clip.id)))
}

fn within(k: &Compound) -> Option<String> {
    let named = |why: String| format!("compound {}: {why}", k.id);
    let mut clips = k.sheet.tracks.iter().flat_map(TrackView::every_clip);
    (compound(k).into_iter().next())
        .or_else(|| k.sheet.tracks.iter().flat_map(track).next().map(named))
        .or_else(|| clips.find_map(alone))
}

pub fn alone(c: &Clip) -> Option<String> {
    let named = |why: String| format!("{}: {why}", c.id);
    let versions = || {
        c.versions
            .as_ref()
            .and_then(ops::grade_versions::local_problem)
    };
    (clip(c, None).into_iter().next())
        .or_else(|| ops::takes::list_problem(c))
        .or_else(|| versions().map(named))
}

fn frames(c: &Clip) -> Vec<i64> {
    let mut v = vec![c.start, c.duration, c.source_in];
    if let Some(s) = &c.speed {
        v.push(s.skip);
        v.extend(s.sections.iter().flat_map(|x| [x.at, x.from as i64]));
    }
    if let Some(t) = &c.takes {
        v.extend([t.length, t.out, t.shown]);
        let sources = t.list.iter().filter_map(|t| t.source.as_ref());
        v.extend(sources.flat_map(|s| [s.source_in, s.duration]));
    }
    v.extend(c.markers.iter().flat_map(|k| [k.at, k.duration]));
    v
}

fn far(frames: impl IntoIterator<Item = i64>) -> Option<String> {
    let mut frames = frames.into_iter();
    frames.find_map(|f| near(f).err()).map(|e| e.to_string())
}

pub fn requested(request: &Request) -> Result<()> {
    let why = match request {
        Request::Edit(EditCommand::EditPaste {
            clips,
            compounds,
            cues,
            ..
        }) => {
            let clips = clips.iter().flatten().filter_map(copied);
            let cues = cues.iter().flatten().flat_map(|c| cue(&c.cue));
            clips
                .chain(compounds.iter().filter_map(within))
                .chain(cues)
                .next()
        }
        Request::Edit(EditCommand::ClipPasteAttributes { copied: given, .. }) => {
            given.iter().flatten().find_map(copied)
        }
        _ => None,
    };
    match why {
        None => Ok(()),
        Some(why) => Err(Error::invalid(why)),
    }
}

pub fn reached(p: &Project, sheet_id: &SheetId) -> Result<()> {
    let clips = p
        .tracks(sheet_id)
        .iter()
        .map(|t| t.end().max(t.automation.end()));
    let cues = p.subtitles(sheet_id).iter().filter_map(|t| t.cues.last());
    match clips.chain(cues.map(|c| c.end())).max() {
        Some(end) if end > MOST_FRAMES => Err(Error::invalid(format!(
            "the timeline would go to frame {end}, past the limit of {MOST_FRAMES} frames"
        ))),
        _ => Ok(()),
    }
}
