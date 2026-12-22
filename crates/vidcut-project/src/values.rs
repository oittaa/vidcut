use crate::fader::{FADER, GAIN, PAN, TRIM_DB};
use crate::lookup;
use crate::model::{Clip, ClipAudio, Compound, Cue, Generator, Timed, TrackView};
use crate::shared::Shared;
use crate::time::near;

pub(crate) fn sound_problems(c: &Clip, a: &ClipAudio) -> Vec<String> {
    let mut v = Vec::new();
    if !GAIN.contains(&a.gain_db) {
        v.push(format!(
            "{}: gain {} dB outside -100..30 dB",
            c.id, a.gain_db
        ));
    }
    if !PAN.contains(&a.pan) {
        v.push(format!("{}: pan {} outside -100..100", c.id, a.pan));
    }
    if let Some(why) = a.equalizer.as_ref().and_then(crate::equalizer::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .dialogue_leveler
        .as_ref()
        .and_then(crate::leveler::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a.compressor.as_ref().and_then(crate::compressor::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a
        .noise_reduction
        .as_ref()
        .and_then(crate::noise_reduction::problem)
    {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = a.reverb.as_ref().and_then(crate::reverb::problem) {
        v.push(format!("{}: {why}", c.id));
    }
    for plugin in &a.plugins {
        if let Some(why) = crate::plugins::problem(plugin) {
            v.push(format!("{}: {why}", c.id));
        }
    }
    if let Some(why) = crate::keyframes::problem(&a.gain_keys) {
        v.push(format!("{}: {why}", c.id));
    }
    if let Some(why) = crate::keyframes::pan_problem(&a.pan_keys) {
        v.push(format!("{}: {why}", c.id));
    }
    for f in a.fade_in.iter().chain(&a.fade_out) {
        if let Some(why) = crate::fades::problem(f) {
            v.push(format!("{}: {why}", c.id));
        }
    }
    v
}

pub fn clip(c: Timed<&Clip>, was: Option<&Clip>) -> Vec<String> {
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
        let sound = c.compound().is_some() && !c.video;
        let mixed = (c.audio.as_ref()).map(|a| a.stream == 0 && a.channels.is_empty());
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
            .and_then(|x| lookup::picture::checked(x).err()),
        c.title().and_then(|t| lookup::titles::checked(t).err()),
        c.color
            .as_ref()
            .and_then(|x| lookup::check_clip_color(x).err()),
        (c.markers.iter()).find_map(|k| lookup::check_marker_color(&k.color).err()),
    ];
    v.extend(checks.into_iter().flatten().map(|e| e.message));
    let mut v: Vec<String> = v
        .into_iter()
        .map(|why| format!("{}: {why}", c.id))
        .collect();
    v.extend(lookup::motion::violation(&c));
    v.extend(c.audio.iter().flat_map(|a| sound_problems(&c, a)));
    v
}

pub fn track(t: TrackView<'_>) -> Vec<String> {
    let id = &t.place();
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
        t.dynamics.as_ref().and_then(crate::dynamics::problem),
        lookup::inserts::problem(t),
        (t.dialogue_leveler.as_ref()).and_then(crate::leveler::problem),
        (t.equalizer.as_ref()).and_then(crate::equalizer::track::problem),
    ];
    let checks = checks.into_iter().flatten();
    v.extend(checks.map(|why| format!("track {id}: {why}")));
    v
}

pub fn compound(k: &Compound) -> Vec<String> {
    let mut v = Vec::new();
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

pub fn cue(c: &Cue) -> Vec<String> {
    let mut v = Vec::new();
    if c.duration < 1 {
        v.push(format!("{}: duration {} < 1", c.id, c.duration));
    }
    v.extend(far([c.start, c.duration]).map(|why| format!("{}: {why}", c.id)));
    let styles = c.words.iter().filter_map(|w| w.style.as_ref());
    let checks = [
        lookup::subtitles::checked_words(&c.text, c.duration, &c.times()).err(),
        styles
            .map(lookup::subtitles::checked_style)
            .find_map(Result::err),
        lookup::subtitles::checked_color(c.color.as_deref(), "cue").err(),
    ];
    let checks = checks.into_iter().flatten();
    v.extend(checks.map(|e| format!("{}: {}", c.id, e.message)));
    v
}

pub fn alone(c: Timed<&Clip>) -> Option<String> {
    let named = |why: String| format!("{}: {why}", c.id);
    let versions = || {
        c.versions
            .as_ref()
            .and_then(lookup::grade_versions::local_problem)
    };
    (clip(c, None).into_iter().next())
        .or_else(|| lookup::takes::list_problem(&c))
        .or_else(|| versions().map(named))
}

pub fn frames(c: Timed<&Clip>) -> Vec<i64> {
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

pub fn far(frames: impl IntoIterator<Item = i64>) -> Option<String> {
    let mut frames = frames.into_iter();
    frames.find_map(|f| near(f).err()).map(|e| e.to_string())
}
