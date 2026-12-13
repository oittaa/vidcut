use std::collections::HashSet;

use crate::error::{Error, Result};
use crate::keyframes::{PictureValue, plain_channel};
use crate::model::{Clip, ClipRetime, Picture, Project, TrackClip};
use crate::render::FileClock;
use crate::renumber::{self, Moved, Renumber, Stretched};
use crate::request::{ClipAttribute, KeyTiming, PasteKeyTiming};

use super::picture::takes;
use super::{linked, locate};

type A = ClipAttribute;

fn channel(a: A) -> Option<(PictureValue, Option<usize>)> {
    Some(match a {
        A::Opacity => (PictureValue::Opacity, None),
        A::Position => (PictureValue::Position, None),
        A::Rotation => (PictureValue::Rotation, None),
        A::Anchor => (PictureValue::Anchor, None),
        A::Pitch => (PictureValue::Pitch, None),
        A::Yaw => (PictureValue::Yaw, None),
        A::ZoomX => (PictureValue::Zoom, Some(0)),
        A::ZoomY => (PictureValue::Zoom, Some(1)),
        A::CropLeft => (PictureValue::CropLeft, None),
        A::CropRight => (PictureValue::CropRight, None),
        A::CropTop => (PictureValue::CropTop, None),
        A::CropBottom => (PictureValue::CropBottom, None),
        A::CropSoftness => (PictureValue::CropSoftness, None),
        A::Distortion => (PictureValue::Distortion, None),
        _ => return None,
    })
}

fn picture_only(a: A) -> bool {
    channel(a).is_some() || matches!(a, A::CompositeMode | A::FlipVertical | A::FlipHorizontal)
}

fn made_only(a: A) -> bool {
    matches!(a, A::VideoEffects | A::Grade | A::Composition)
}

pub fn source(clips: &[TrackClip]) -> Vec<Clip> {
    let Some(first) = clips.first() else {
        return Vec::new();
    };
    let one = |c: &&TrackClip| {
        c.clip.id == first.clip.id || (first.clip.link.is_some() && c.clip.link == first.clip.link)
    };
    clips.iter().filter(one).map(|c| c.clip.clone()).collect()
}

fn heard(from: &[Clip]) -> Option<&Clip> {
    from.iter().find(|c| c.audio.is_some())
}

fn with_sounds(p: &Project, ids: &[String]) -> Vec<String> {
    let mut all = ids.to_vec();
    let held: HashSet<&String> = ids.iter().collect();
    let mut seen = HashSet::new();
    let sounds = linked::sounds(p, ids).into_iter();
    all.extend(sounds.filter(|id| !held.contains(id) && seen.insert(id.clone())));
    all
}

pub fn picked_at_open(p: &Project, from: &[Clip]) -> Vec<ClipAttribute> {
    let Some(c) = from.first() else {
        return Vec::new();
    };
    let usual = Picture::default();
    let picture = c.picture.clone().unwrap_or_default();
    let audio = heard(from).and_then(|h| h.audio.as_ref());
    let differs = |v: PictureValue, axis: Option<usize>| {
        let (now, was) = (plain_channel(&picture, v), plain_channel(&usual, v));
        picture.has_keys(v)
            || match axis {
                Some(i) => now[i] != was[i],
                None => now != was,
            }
    };
    let all = [
        A::ClipColor,
        A::Flags,
        A::CompositeMode,
        A::Opacity,
        A::Position,
        A::Rotation,
        A::Anchor,
        A::Pitch,
        A::Yaw,
        A::ZoomX,
        A::ZoomY,
        A::CropLeft,
        A::CropRight,
        A::CropTop,
        A::CropBottom,
        A::CropSoftness,
        A::Distortion,
        A::FlipVertical,
        A::FlipHorizontal,
        A::RetimeProcess,
        A::VideoEffects,
        A::Grade,
        A::Composition,
        A::Volume,
        A::AudioEffects,
        A::Equalizer,
    ];
    all.into_iter()
        .filter(|a| match *a {
            A::ClipColor => true,
            A::Flags => from
                .iter()
                .any(|x| p.media(&x.media).is_some_and(|m| !m.flags.is_empty())),
            A::CompositeMode => picture.composite_mode.is_some(),
            A::FlipVertical => picture.flip_vertical,
            A::FlipHorizontal => picture.flip_horizontal,
            A::RetimeProcess => c.retime != ClipRetime::Project,
            A::VideoEffects => !picture.effects.is_empty(),
            A::Grade => picture.grade.is_some(),
            A::Composition => picture.composition.is_some(),
            A::Volume => audio.is_some_and(|a| a.gain_db != 0.0 || !a.gain_keys.is_empty()),
            A::AudioEffects => audio.is_some_and(|a| {
                a.compressor.is_some()
                    || a.noise_reduction.is_some()
                    || a.reverb.is_some()
                    || !a.plugins.is_empty()
            }),
            A::Equalizer => audio.is_some_and(|a| a.equalizer.is_some()),
            a => channel(a).is_some_and(|(v, axis)| differs(v, axis)),
        })
        .collect()
}

pub(super) fn opening(p: &Project, c: &Clip) -> i64 {
    FileClock::of(p, c).frame(c.content_at(c.start))
}

struct Pasted {
    keys: Stretched,
    tracks: Moved,
}

impl Pasted {
    fn between(from: &Clip, to: &Clip, timing: PasteKeyTiming) -> Self {
        let [a, b] = [from, to].map(|c| c.content_at(c.start));
        Self {
            keys: Stretched {
                from: a,
                to: b,
                ratio: match timing {
                    PasteKeyTiming::Maintain | PasteKeyTiming::None => 1.0,
                    PasteKeyTiming::Stretch => to.duration as f64 / from.duration.max(1) as f64,
                },
            },
            tracks: Moved(b - a),
        }
    }
}

impl Renumber for Pasted {
    fn key(&self, frame: i64) -> i64 {
        self.keys.key(frame)
    }

    fn ratio(&self, frame: i64) -> f64 {
        self.keys.ratio(frame)
    }

    fn seen(&self, frame: i64) -> f64 {
        self.keys.seen(frame)
    }

    fn time(&self, t: i64) -> i64 {
        t
    }

    fn tracked(&self) -> &dyn Renumber {
        &self.tracks
    }
}

fn baked_picture(p: &Project, from: &Clip) -> Picture {
    let mut pic: Picture = from
        .picture
        .as_deref()
        .cloned()
        .unwrap_or_default()
        .sampled(from.content_at(from.start) as f64);
    if let Some(g) = &mut pic.grade {
        g.clear_keys();
        g.unshared();
    }
    if let Some(comp) = pic.composition {
        let frame = opening(p, from);
        let at = frame - comp.start;
        let mut baked = comp.sampled(at as f64, frame as f64, p.frame_size().into());
        for n in &mut baked.nodes {
            n.connect = None;
            n.connect_numbers.clear();
        }
        pic.composition = Some(baked);
    }
    pic
}

fn put(
    p: &Project,
    ti: usize,
    from: &[Clip],
    to: &mut Clip,
    attributes: &[A],
    timing: PasteKeyTiming,
) {
    let Some(first) = from.first() else {
        return;
    };
    let from = (first, heard(from));
    let mut moved = match timing {
        PasteKeyTiming::None => baked_picture(p, from.0),
        _ => from.0.picture.as_deref().cloned().unwrap_or_default(),
    };
    moved.renumber(&Pasted::between(from.0, to, timing));
    let shows = takes(p, ti, to).is_ok();
    let made = shows && !to.generates();
    let rate = (to.media.is_empty())
        .then(|| FileClock::of(p, from.0).rates.map(|[_, file]| file))
        .flatten();
    let both_zooms = attributes.contains(&A::ZoomX) && attributes.contains(&A::ZoomY);
    for &attribute in attributes {
        if (picture_only(attribute) && !shows) || (made_only(attribute) && !made) {
            continue;
        }
        let picture = to.picture.get_or_insert_with(Default::default);
        match (attribute, channel(attribute)) {
            (A::ZoomY, _) if both_zooms => {}
            (A::ZoomX, _) if both_zooms => picture.take_channel(&moved, PictureValue::Zoom),
            (_, Some((v, None))) => picture.take_channel(&moved, v),
            (_, Some((v, Some(axis)))) => picture.take_axis(&moved, v, axis),
            (A::CompositeMode, _) => picture.composite_mode = moved.composite_mode,
            (A::FlipVertical, _) => picture.flip_vertical = moved.flip_vertical,
            (A::FlipHorizontal, _) => picture.flip_horizontal = moved.flip_horizontal,
            (A::VideoEffects, _) => picture.effects.clone_from(&moved.effects),
            (A::Grade, _) => {
                picture.grade = None;
                if !picture.counts_frames() {
                    picture.rate = rate;
                }
                picture.grade.clone_from(&moved.grade);
                if let Some(g) = &mut picture.grade {
                    g.counted(p.settings.node_stack_layers.len(), p.frame_size());
                }
            }
            (A::Composition, _) => {
                picture.composition = None;
                if !picture.counts_frames() {
                    picture.rate = rate;
                }
                picture.composition.clone_from(&moved.composition);
                let by = opening(p, to) - opening(p, from.0);
                if let Some(c) = to.picture.as_mut().and_then(|x| x.composition.as_mut()) {
                    c.start += by;
                }
            }
            (A::ClipColor, _) => {
                to.color = if from.0.media.is_empty() {
                    from.0.color.clone()
                } else {
                    p.clip_color(from.0).map(str::to_owned)
                };
            }
            (A::RetimeProcess, _) => {
                if to.video && !to.media.is_empty() {
                    to.retime = from.0.retime;
                }
            }
            (A::Volume | A::AudioEffects | A::Equalizer, _) => {
                let Some(source) = from.1 else {
                    continue;
                };
                let by = Pasted::between(source, to, timing);
                let (Some(had), Some(sound)) = (&source.audio, to.audio.as_mut()) else {
                    continue;
                };
                match attribute {
                    A::Volume => {
                        if timing == PasteKeyTiming::None {
                            sound.gain_db =
                                source.gain_at(source.start as f64).unwrap_or(had.gain_db);
                            sound.gain_keys.clear();
                        } else {
                            sound.gain_db = had.gain_db;
                            sound.gain_keys.clone_from(&had.gain_keys);
                            renumber::channel(&mut sound.gain_keys, None, &by);
                        }
                    }
                    A::AudioEffects => {
                        sound.compressor.clone_from(&had.compressor);
                        sound.noise_reduction.clone_from(&had.noise_reduction);
                        if p.tracks.at(ti).format.channels() <= crate::reverb::MOST_CHANNELS {
                            sound.reverb = had.reverb;
                        }
                        sound.plugins.clone_from(&had.plugins);
                    }
                    _ => sound.equalizer.clone_from(&had.equalizer),
                }
            }
            _ => {}
        }
    }
}

fn cleared(p: &Project, ti: usize, to: &mut Clip, attributes: &[A]) {
    let usual = Picture::default();
    let shows = takes(p, ti, to).is_ok();
    let both_zooms = attributes.contains(&A::ZoomX) && attributes.contains(&A::ZoomY);
    for &attribute in attributes {
        if picture_only(attribute) && !shows {
            continue;
        }
        let picture = to.picture.get_or_insert_with(Default::default);
        match (attribute, channel(attribute)) {
            (A::ZoomY, _) if both_zooms => {}
            (A::ZoomX, _) if both_zooms => picture.take_channel(&usual, PictureValue::Zoom),
            (_, Some((v, None))) => picture.take_channel(&usual, v),
            (_, Some((v, Some(axis)))) => picture.take_axis(&usual, v, axis),
            (A::CompositeMode, _) => picture.composite_mode = None,
            (A::FlipVertical, _) => picture.flip_vertical = false,
            (A::FlipHorizontal, _) => picture.flip_horizontal = false,
            (A::VideoEffects, _) => picture.effects.clear(),
            (A::Grade, _) => picture.grade = None,
            (A::Composition, _) => picture.composition = None,
            (A::ClipColor, _) => to.color = None,
            (A::RetimeProcess, _) => to.retime = ClipRetime::Project,
            (_, _) => {
                let Some(sound) = to.audio.as_mut() else {
                    continue;
                };
                match attribute {
                    A::Volume => {
                        sound.gain_db = 0.0;
                        sound.gain_keys.clear();
                    }
                    A::AudioEffects => {
                        sound.compressor = None;
                        sound.noise_reduction = None;
                        sound.reverb = None;
                        sound.plugins.clear();
                    }
                    A::Equalizer => sound.equalizer = None,
                    A::VoiceIsolation => sound.voice_isolation = None,
                    A::DialogueLeveler => sound.dialogue_leveler = None,
                    _ => {}
                }
            }
        }
    }
}

fn speeds(p: &mut Project, ids: &[String], speed: f64, ripple: bool) -> Result<()> {
    let takers: Vec<String> = (ids.iter())
        .filter(|id| p.clip(id).is_some_and(Clip::takes_speed))
        .cloned()
        .collect();
    match takers.is_empty() {
        true => Ok(()),
        false => {
            let fit = match ripple {
                true => super::Refit::Ripple,
                false => super::Refit::Keep,
            };
            super::change_speed(p, &takers, speed, (fit, None), KeyTiming::Maintain)
        }
    }
}

fn save(p: &mut Project, ti: usize, ci: usize, mut c: Clip) -> Result<()> {
    c.picture = match &c.picture {
        Some(x) => super::picture::checked(x)?,
        None => None,
    };
    *p.tracks.clip_mut(ti, ci) = c;
    Ok(())
}

fn set_flags(p: &mut Project, ids: &[String], flags: &[String]) {
    let media_ids: HashSet<String> = ids
        .iter()
        .filter_map(|id| p.clip(id).map(|c| c.media.clone()))
        .filter(|m| !m.is_empty())
        .collect();
    p.media.each(
        |m| !m.removed && media_ids.contains(&m.id),
        |m| m.flags = flags.to_vec(),
    );
}

fn normalize_flags(raw: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for flag in raw {
        super::check_flag(flag)?;
        if !out.iter().any(|existing| existing == flag) {
            out.push(flag.clone());
        }
    }
    out.sort_by_key(|f| super::MARKER_COLORS.iter().position(|c| c == f));
    Ok(out)
}

pub fn paste(
    p: &mut Project,
    from: &[Clip],
    ids: &[String],
    attributes: &[ClipAttribute],
    timing: PasteKeyTiming,
    ripple: bool,
) -> Result<()> {
    paste_with_flags(p, from, ids, attributes, timing, ripple, None)
}

pub fn paste_with_flags(
    p: &mut Project,
    from: &[Clip],
    ids: &[String],
    attributes: &[ClipAttribute],
    timing: PasteKeyTiming,
    ripple: bool,
    flags_override: Option<&[String]>,
) -> Result<()> {
    if (attributes.iter()).any(|a| matches!(a, A::VoiceIsolation | A::DialogueLeveler)) {
        return Err(Error::usage(
            "voice_isolation and dialogue_leveler go only to clip.remove_attributes",
        ));
    }
    let Some(first) = from.first() else {
        return Err(Error::invalid("no clip is copied"));
    };
    let src_flags = attributes
        .contains(&A::Flags)
        .then(|| {
            flags_override.map(ToOwned::to_owned).or_else(|| {
                from.iter()
                    .find_map(|c| p.media(&c.media).map(|m| m.flags.clone()))
            })
        })
        .flatten();
    let norm_flags = src_flags.as_deref().map(normalize_flags).transpose()?;
    if attributes.contains(&A::Speed) && first.takes_speed() {
        super::speed::paste(p, first, ids, timing, ripple)?;
    }
    let targets = with_sounds(p, ids);
    for id in &targets {
        let (ti, ci) = locate(p, id)?;
        let mut c = p.tracks.at(ti).clips[ci].clone();
        put(p, ti, from, &mut c, attributes, timing);
        save(p, ti, ci, c)?;
    }
    if let Some(flags) = norm_flags {
        set_flags(p, &targets, &flags);
    }
    Ok(())
}

pub fn remove(
    p: &mut Project,
    ids: &[String],
    attributes: &[ClipAttribute],
    ripple: bool,
) -> Result<()> {
    if attributes.contains(&A::Speed) {
        speeds(p, ids, 1.0, ripple)?;
    }
    let targets = with_sounds(p, ids);
    for id in &targets {
        let (ti, ci) = locate(p, id)?;
        let mut c = p.tracks.at(ti).clips[ci].clone();
        cleared(p, ti, &mut c, attributes);
        save(p, ti, ci, c)?;
    }
    if attributes.contains(&A::Flags) {
        set_flags(p, &targets, &[]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::effect_keys::Keyed;
    use crate::model::ElasticWave;
    use crate::test_support::Fixture;

    #[test]
    fn flags_attribute_picked_pasted_and_removed() {
        let mut f = Fixture::new(&[(5.0, false), (5.0, false)]);
        let c1 = f.append("m1", 0, 60);
        let c2 = f.append("m2", 0, 60);
        let p = f.editor.project();
        let before = picked_at_open(p, &[p.clip(&c1).unwrap().clone()]);
        assert!(!before.contains(&ClipAttribute::Flags));

        f.ok(
            json!({ "method": "media.flags.add", "params": { "media": ["m1"], "color": "blue" } }),
        );
        f.ok(json!({ "method": "media.flags.add", "params": { "media": ["m1"], "color": "red" } }));
        f.ok(
            json!({ "method": "media.flags.add", "params": { "media": ["m2"], "color": "green" } }),
        );
        let p = f.editor.project();
        let after = picked_at_open(p, &[p.clip(&c1).unwrap().clone()]);
        assert!(after.contains(&ClipAttribute::Flags));

        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": { "clips": [c2], "from": c1, "attributes": ["flags"] }
        }));
        assert_eq!(
            f.editor.project().media("m2").unwrap().flags,
            vec!["blue", "red"]
        );

        f.ok(json!({
            "method": "clip.remove_attributes",
            "params": { "clips": [c2], "attributes": ["flags"] }
        }));
        assert!(f.editor.project().media("m2").unwrap().flags.is_empty());
    }

    #[test]
    fn paste_keyed_speed_maintain_timing_and_ripple() {
        let mut f = Fixture::new(&[(12.0, false), (12.0, false), (4.0, false)]);
        let c1 = f.append("m1", 0, 100);
        let c2 = f.append("m2", 0, 120);
        let c3 = f.append("m3", 0, 40);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [c1], "param": "speed", "at": "40f" }
        }));
        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [c1], "at": "40f", "speed": 2.0, "ripple": false }
        }));

        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [c2],
                "from": c1,
                "attributes": ["speed"],
                "keyframes": "maintain",
                "ripple": false
            }
        }));
        let p = f.editor.project();
        let g2 = p.clip(&c2).unwrap();
        assert_eq!(g2.duration, 120);
        assert_eq!(g2.speed_at(g2.start + 10), 1.0);
        assert_eq!(g2.speed_at(g2.start + 40), 2.0);
        assert_eq!(p.clip(&c3).unwrap().start, 220);

        f.ok(json!({ "method": "history.undo", "params": {} }));
        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [c2],
                "from": c1,
                "attributes": ["speed"],
                "keyframes": "maintain",
                "ripple": true
            }
        }));
        let p = f.editor.project();
        let g2 = p.clip(&c2).unwrap();
        assert_eq!(g2.duration, 80);
        assert_eq!(g2.speed_at(g2.start + 39), 1.0);
        assert_eq!(g2.speed_at(g2.start + 40), 2.0);
        assert_eq!(p.clip(&c3).unwrap().start, 180);
    }

    #[test]
    fn paste_keyed_speed_stretch_to_fit_and_ripple() {
        let mut f = Fixture::new(&[(12.0, false), (20.0, false), (4.0, false)]);
        let c1 = f.append("m1", 0, 100);
        let c2 = f.append("m2", 0, 200);
        let c3 = f.append("m3", 0, 40);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [c1], "param": "speed", "at": "50f" }
        }));
        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [c1], "at": "50f", "speed": 2.0, "ripple": false }
        }));

        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [c2],
                "from": c1,
                "attributes": ["speed"],
                "keyframes": "stretch",
                "ripple": false
            }
        }));
        let p = f.editor.project();
        let g2 = p.clip(&c2).unwrap();
        assert_eq!(g2.duration, 200);
        assert_eq!(g2.speed_at(g2.start + 99), 1.0);
        assert_eq!(g2.speed_at(g2.start + 100), 2.0);
        assert_eq!(p.clip(&c3).unwrap().start, 300);

        f.ok(json!({ "method": "history.undo", "params": {} }));
        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [c2],
                "from": c1,
                "attributes": ["speed"],
                "keyframes": "stretch",
                "ripple": true
            }
        }));
        let p = f.editor.project();
        let g2 = p.clip(&c2).unwrap();
        assert_eq!(g2.duration, 134);
        assert_eq!(g2.speed_at(g2.start + 66), 1.0);
        assert_eq!(g2.speed_at(g2.start + 67), 2.0);
        assert_eq!(p.clip(&c3).unwrap().start, 234);
    }

    #[test]
    fn paste_keyed_speed_updates_linked_audio_and_elastic_wave() {
        let mut f = Fixture::new(&[(12.0, true), (12.0, true)]);
        let v1 = f.append("m1", 0, 100);
        let v2 = f.append("m2", 0, 100);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [v1], "param": "speed", "at": "40f" }
        }));
        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [v1], "at": "40f", "speed": 2.0, "ripple": false }
        }));
        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [v2],
                "from": v1,
                "attributes": ["speed"],
                "keyframes": "maintain",
                "ripple": true
            }
        }));
        let p = f.editor.project();
        assert!(crate::validate::violations(p).is_empty());
        let a2 = &p.track("A1").unwrap().clips[1];
        assert_eq!(a2.duration, 70);
        assert_eq!(a2.audio.as_ref().unwrap().elastic_wave, ElasticWave::Voice);
    }

    #[test]
    fn paste_keyed_speed_forward_curve_onto_reversed_clip_uses_low_source_in() {
        let mut f = Fixture::new(&[(6.0, false), (6.0, false)]);
        let c1 = f.append("m1", 0, 100);
        let c2 = f.append("m2", 0, 100);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [c1], "param": "speed", "at": "40f" }
        }));
        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [c1], "at": "40f", "speed": 2.0, "ripple": false }
        }));
        f.ok(json!({
            "method": "edit.change_speed",
            "params": { "clips": [c2], "speed": -1.0 }
        }));
        assert_eq!(f.editor.project().clip(&c2).unwrap().source_in, 99);
        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [c2],
                "from": c1,
                "attributes": ["speed"],
                "keyframes": "maintain",
                "ripple": true
            }
        }));
        let p = f.editor.project();
        assert!(crate::validate::violations(p).is_empty());
        let g2 = p.clip(&c2).unwrap();
        assert_eq!((g2.source_in, g2.duration), (0, 70));
        assert_eq!(g2.speed_at(g2.start + 10), 1.0);
        assert_eq!(g2.speed_at(g2.start + 40), 2.0);
        assert_eq!(g2.source_at(g2.start), 0);
        assert_eq!(g2.source_at(g2.end() - 1), 98);
    }

    #[test]
    fn paste_keyed_speed_with_linked_audio_starting_before_video_keeps_sync() {
        let mut f = Fixture::new(&[(12.0, true), (12.0, true)]);
        let v1 = f.append("m1", 0, 100);
        f.ok(json!({
            "method": "edit.overwrite",
            "params": { "media": "m2", "at": "120f", "range": "20f..120f" }
        }));
        let v2 = f.editor.project().track("V1").unwrap().clips[1].id.clone();
        let a2 = f.editor.project().track("A1").unwrap().clips[1].id.clone();
        f.ok(json!({
            "method": "edit.move",
            "params": { "clips": [a2], "to": "100f", "alone": true }
        }));
        assert_eq!(f.editor.project().clip(&a2).unwrap().start, 100);
        assert_eq!(f.editor.project().clip(&v2).unwrap().start, 120);
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [v1], "param": "speed", "at": "50f" }
        }));
        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [v1], "at": "50f", "speed": 2.0, "ripple": false }
        }));
        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [v2],
                "from": v1,
                "attributes": ["speed"],
                "keyframes": "stretch",
                "ripple": true
            }
        }));
        let p = f.editor.project();
        assert!(crate::validate::violations(p).is_empty());
        let gv = p.clip(&v2).unwrap();
        let ga = p.clip(&a2).unwrap();
        assert_eq!((gv.start, gv.duration), (120, 67));
        assert_eq!((ga.start, ga.duration), (100, 77));
        assert_eq!((gv.speed_at(153), gv.speed_at(154)), (1.0, 2.0));
        assert_eq!((ga.speed_at(153), ga.speed_at(154)), (1.0, 2.0));
    }

    #[test]
    fn paste_with_key_timing_none_bakes_static_values_without_keyframes() {
        let mut f = Fixture::new(&[(10.0, true), (10.0, true)]);
        let a = f.append("m1", 0, 100);
        let a1 = f.editor.project().track("A1").unwrap().clips[0].id.clone();
        let b = f.append("m2", 0, 100);
        f.ok(json!({
            "method": "clip.set",
            "params": { "clips": [a], "gain_db": -6.0 }
        }));
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [a], "param": "opacity", "at": "0f", "value": 0.4 }
        }));
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [a], "param": "opacity", "at": "50f", "value": 0.9 }
        }));
        f.ok(json!({
            "method": "keyframes.add_audio",
            "params": { "clips": [a1], "at": "0f" }
        }));
        f.ok(json!({
            "method": "keyframes.add_audio",
            "params": { "clips": [a1], "at": "50f" }
        }));
        f.ok(json!({
            "method": "clip.set",
            "params": { "clips": [a], "at": "50f", "gain_db": 3.0 }
        }));
        f.ok(json!({
            "method": "keyframes.add",
            "params": { "clips": [a], "param": "speed", "at": "50f" }
        }));
        f.ok(json!({
            "method": "speed.set",
            "params": { "clips": [a], "at": "0f", "speed": 1.5, "ripple": false }
        }));
        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [b],
                "from": a,
                "attributes": ["opacity", "volume", "speed"],
                "keyframes": "none"
            }
        }));
        let p = f.editor.project();
        let gb = p.clip(&b).unwrap();
        let pic = gb.picture.as_ref().unwrap();
        assert_eq!(pic.opacity, Some(0.4));
        assert!(pic.opacity_keys.is_empty());
        let aud = p.track("A1").unwrap().clips.at(1).audio.as_ref().unwrap();
        assert_eq!(aud.gain_db, -6.0);
        assert!(aud.gain_keys.is_empty());
        assert_eq!(gb.constant_speed(), Some(1.5));
    }

    #[test]
    fn paste_none_bakes_split_clip_comp_at_source_in_and_unshares_grade() {
        let mut f = Fixture::new(&[(10.0, false), (10.0, false)]);
        let _first = f.append("m1", 0, 100);
        f.ok(json!({ "method": "edit.split", "params": { "at": "30f" } }));
        let a = f.editor.project().track("V1").unwrap().clips[1].id.clone();
        let b = f.append("m2", 0, 60);

        let added = f.ok(json!({
            "method": "comp.add",
            "params": { "clip": a, "tool": "blur" }
        }));
        let xf = added.result["node"].as_str().unwrap().to_string();
        f.ok(json!({
            "method": "comp.set",
            "params": { "clip": a, "node": xf, "blend": 0.25 }
        }));
        f.ok(json!({
            "method": "comp.key",
            "params": { "clip": a, "node": xf, "frame": 0, "value": "blend" }
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": { "clip": a, "node": xf, "frame": 20, "blend": 0.75 }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": [a], "node": 1, "gain": [1.4, 1.0, 1.0, 1.0] }
        }));
        f.ok(json!({
            "method": "grade.share",
            "params": { "clip": a, "node": 1 }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": [a], "node": 1, "locked": false }
        }));

        f.ok(json!({
            "method": "clip.paste_attributes",
            "params": {
                "clips": [b],
                "from": a,
                "attributes": ["composition", "grade"],
                "keyframes": "none"
            }
        }));
        f.ok(json!({
            "method": "grade.set",
            "params": { "clips": [a], "node": 1, "gain": [0.7, 1.0, 1.0, 1.0] }
        }));

        let p = f.editor.project();
        assert!(crate::validate::violations(p).is_empty());
        let gb = p.clip(&b).unwrap().picture.as_ref().unwrap();
        let node = gb.composition.as_ref().unwrap().node(&xf).unwrap();
        assert!(!node.has_keys());
        assert_eq!(
            node.read(crate::model::EffectValue::Blend).map(|(v, _)| v),
            Some(0.25)
        );
        let grade = gb.grade.as_ref().unwrap();
        assert!(grade.nodes[0].shared.is_none());
        assert_eq!(grade.nodes[0].corrector_at(0.0).unwrap().gain[0], 1.4);
    }

    #[test]
    fn global_register_fits_layers_and_clears_matte_and_shared_in_smaller_project() {
        let mut f1 = Fixture::new(&[(5.0, false), (5.0, false)]);
        let c1 = f1.append("m1", 0, 50);
        f1.ok(json!({
            "method": "project.set",
            "params": { "node_stack_layers": ["L1", "L2"] }
        }));
        f1.ok(json!({ "method": "grade.share", "params": { "clip": c1, "node": 1 } }));
        f1.ok(json!({
            "method": "grade.add",
            "params": { "clip": c1, "add": "matte", "matte": "m1" }
        }));
        f1.ok(json!({
            "method": "grade.add",
            "params": { "clip": c1, "layer": 2, "add": "serial", "node": 1 }
        }));
        let reg = crate::registers::capture(
            f1.editor.project(),
            &c1,
            None,
            Some(vec![ClipAttribute::Grade]),
            PasteKeyTiming::Maintain,
            false,
            crate::registers::RegisterScope::Global,
            Some(1),
        )
        .unwrap();

        let mut f2 = Fixture::new(&[(5.0, false)]);
        let c2 = f2.append("m1", 0, 50);
        let mut p2 = f2.editor.project().clone();
        let src = crate::ops::attributes::source(&reg.clips);
        paste_with_flags(
            &mut p2,
            &src,
            std::slice::from_ref(&c2),
            &reg.attributes,
            PasteKeyTiming::Maintain,
            false,
            Some(&reg.flags),
        )
        .unwrap();

        assert!(crate::validate::violations(&p2).is_empty());
        let grade = p2
            .clip(&c2)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .grade
            .as_ref()
            .unwrap();
        assert!(grade.layers.is_empty());
        assert!(!grade.kept_layers.is_empty());
        assert!(grade.nodes[0].shared.is_none());
        assert!(grade.nodes[1].tool.matte().unwrap().media.is_empty());
    }

    #[test]
    fn empty_register_flags_clear_target_without_fallback_and_reject_invalid_flag() {
        let mut f = Fixture::new(&[(5.0, false), (5.0, false)]);
        let c1 = f.append("m1", 0, 40);
        let c2 = f.append("m2", 0, 40);
        let reg = crate::registers::capture(
            f.editor.project(),
            &c2,
            None,
            Some(vec![ClipAttribute::Flags]),
            PasteKeyTiming::Maintain,
            false,
            crate::registers::RegisterScope::Global,
            Some(1),
        )
        .unwrap();
        assert!(reg.flags.is_empty());
        assert!(reg.clips[0].clip.media.is_empty());

        f.ok(json!({
            "method": "media.flags.add",
            "params": { "media": ["m1"], "color": "blue" }
        }));
        let mut p = f.editor.project().clone();
        let src = crate::ops::attributes::source(&reg.clips);
        let err = paste_with_flags(
            &mut p,
            &src,
            std::slice::from_ref(&c1),
            &reg.attributes,
            PasteKeyTiming::Maintain,
            false,
            Some(&["Blue".into()]),
        )
        .unwrap_err();
        assert_eq!(err.code, crate::error::ErrorCode::InvalidEdit);
        assert_eq!(p.media("m1").unwrap().flags, vec!["blue"]);

        paste_with_flags(
            &mut p,
            &src,
            &[c1],
            &reg.attributes,
            PasteKeyTiming::Maintain,
            false,
            Some(&reg.flags),
        )
        .unwrap();
        assert!(p.media("m1").unwrap().flags.is_empty());
    }

    #[test]
    fn capture_and_paste_retimed_clip_composition_preserves_opening_and_keyframes() {
        use crate::effect_keys::Keyed;
        use crate::model::EffectValue::Blend;
        use crate::registers::RegisterScope::Global;

        let mut f = Fixture::new(&[(8.0, false), (4.0, false)]);
        let a = f.append("m1", 30, 80);
        let b = f.append("m2", 0, 50);
        f.ok(json!({ "method": "speed.set", "params": { "clips": [a], "at": "0f", "speed": 2.0, "ripple": false } }));
        let xf = f
            .ok(json!({ "method": "comp.add", "params": { "clip": a, "tool": "blur" } }))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        f.ok(json!({ "method": "comp.set", "params": { "clip": a, "node": xf, "blend": 0.25 } }));
        f.ok(json!({ "method": "comp.key", "params": { "clip": a, "node": xf, "frame": 0, "value": "blend" } }));
        f.ok(json!({ "method": "comp.set", "params": { "clip": a, "node": xf, "frame": 10, "blend": 0.75 } }));
        let reg = crate::registers::capture(
            f.editor.project(),
            &a,
            None,
            Some(vec![ClipAttribute::Composition]),
            PasteKeyTiming::Maintain,
            false,
            Global,
            Some(1),
        )
        .unwrap();
        let src = source(&reg.clips);
        let mut p_keep = f.editor.project().clone();
        paste_with_flags(
            &mut p_keep,
            &src,
            std::slice::from_ref(&b),
            &reg.attributes,
            PasteKeyTiming::Maintain,
            false,
            None,
        )
        .unwrap();
        let comp = p_keep
            .clip(&b)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let nk = comp.node(&xf).unwrap();
        assert_eq!(nk.value_at(Blend, comp.start as f64), 0.25);
        assert_eq!(nk.value_at(Blend, comp.start as f64 + 10.0), 0.75);

        let mut p_none = f.editor.project().clone();
        paste_with_flags(
            &mut p_none,
            &src,
            std::slice::from_ref(&b),
            &reg.attributes,
            PasteKeyTiming::None,
            false,
            None,
        )
        .unwrap();
        let nn = p_none
            .clip(&b)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap()
            .node(&xf)
            .unwrap();
        assert!(!nn.has_keys());
        assert_eq!(nn.read(Blend).map(|(v, _)| v), Some(0.25));
    }
}
