use std::collections::HashSet;
use vidcut_project::model::MediaId;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{ClipAttribute, KeyTiming, PasteKeyTiming};
use vidcut_project::keyframes::{PictureValue, plain_channel};
use vidcut_project::model::{Clip, ClipId, ClipRetime, Picture, Project, Timed, TrackClip};
use vidcut_project::pace::FileClock;
use vidcut_project::renumber::{self, Moved, Renumber, Stretched};

use vidcut_project::lookup;
use vidcut_project::lookup::picture::takes;
use vidcut_project::lookup::{linked, locate};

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

pub fn source(clips: &[TrackClip]) -> Vec<Timed> {
    let Some(first) = clips.first() else {
        return Vec::new();
    };
    let one = |c: &&TrackClip| {
        c.clip.id == first.clip.id || (first.clip.link.is_some() && c.clip.link == first.clip.link)
    };
    clips.iter().filter(one).map(|c| c.clip.clone()).collect()
}

fn heard(from: &[Timed]) -> Option<&Timed> {
    from.iter().find(|c| c.audio.is_some())
}

fn with_sounds(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let mut all = ids.to_vec();
    let held: HashSet<ClipId> = ids.iter().copied().collect();
    let mut seen = HashSet::new();
    let sounds = linked::sounds(p, sheet_id, ids).into_iter();
    all.extend(sounds.filter(|&id| !held.contains(&id) && seen.insert(id)));
    all
}

pub fn picked_at_open(p: &Project, from: &[Timed]) -> Vec<ClipAttribute> {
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
                .any(|x| p.clip_media(x).is_some_and(|m| !m.flags.is_empty())),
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

pub(super) fn opening(p: &Project, c: Timed<&Clip>) -> i64 {
    FileClock::of(p, &c).frame(c.content_at(c.start))
}

struct Pasted {
    keys: Stretched,
    tracks: Moved,
}

impl Pasted {
    fn between(from: Timed<&Clip>, to: Timed<&Clip>, timing: PasteKeyTiming) -> Self {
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

fn baked_picture(p: &Project, from: Timed<&Clip>) -> Picture {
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
    sheet_id: &SheetId,
    ti: usize,
    from: &[Timed],
    to: &mut Timed,
    attributes: &[A],
    timing: PasteKeyTiming,
) {
    let Some(first) = from.first() else {
        return;
    };
    let from = (first.view(), heard(from).map(Timed::view));
    let mut moved = match timing {
        PasteKeyTiming::None => baked_picture(p, from.0),
        _ => from.0.picture.as_deref().cloned().unwrap_or_default(),
    };
    moved.renumber(&Pasted::between(from.0, to.view(), timing));
    let shows = takes(p, sheet_id, ti, to).is_ok();
    let made = shows && !to.generates();
    let rate = (to.media().is_none())
        .then(|| FileClock::of(p, &from.0).rates.map(|[_, file]| file))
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
                let by = opening(p, to.view()) - opening(p, from.0);
                if let Some(c) = to.picture.as_mut().and_then(|x| x.composition.as_mut()) {
                    c.start += by;
                }
            }
            (A::ClipColor, _) => {
                to.color = if from.0.media().is_none() {
                    from.0.color.clone()
                } else {
                    p.clip_color(&from.0).map(str::to_owned)
                };
            }
            (A::RetimeProcess, _) => {
                if to.video && to.media().is_some() {
                    to.retime = from.0.retime;
                }
            }
            (A::Volume | A::AudioEffects | A::Equalizer, _) => {
                let Some(source) = from.1 else {
                    continue;
                };
                let by = Pasted::between(source, to.view(), timing);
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
                        if p.tracks(sheet_id).at(ti).format.channels()
                            <= vidcut_project::reverb::MOST_CHANNELS
                        {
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

fn cleared(p: &Project, sheet_id: &SheetId, ti: usize, to: &mut Clip, attributes: &[A]) {
    let usual = Picture::default();
    let shows = takes(p, sheet_id, ti, to).is_ok();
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

fn speeds(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    speed: f64,
    ripple: bool,
) -> Result<()> {
    let takers: Vec<ClipId> = (ids.iter().copied())
        .filter(|&id| p.clip(sheet_id, id).is_some_and(|c| c.takes_speed()))
        .collect();
    match takers.is_empty() {
        true => Ok(()),
        false => {
            let fit = match ripple {
                true => super::Refit::Ripple,
                false => super::Refit::Keep,
            };
            super::change_speed(
                p,
                sheet_id,
                &takers,
                speed,
                (fit, None),
                KeyTiming::Maintain,
            )
        }
    }
}

fn save(p: &mut Project, sheet_id: &SheetId, ti: usize, ci: usize, mut c: Timed) -> Result<()> {
    c.picture = match &c.picture {
        Some(x) => vidcut_project::lookup::picture::checked(x)?,
        None => None,
    };
    p.tracks_mut(sheet_id).clip_mut(ti, ci).set(c);
    Ok(())
}

fn set_flags(p: &mut Project, sheet_id: &SheetId, ids: &[ClipId], flags: &[String]) {
    let media_ids: HashSet<MediaId> = ids
        .iter()
        .filter_map(|&id| p.clip(sheet_id, id)?.media())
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
    out.sort_by_key(|f| lookup::MARKER_COLORS.iter().position(|c| c == f));
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paste_with_flags(
    p: &mut Project,
    sheet_id: &SheetId,
    from: &[Timed],
    ids: &[ClipId],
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
                    .find_map(|c| p.clip_media(c).map(|m| m.flags.clone()))
            })
        })
        .flatten();
    let norm_flags = src_flags.as_deref().map(normalize_flags).transpose()?;
    if attributes.contains(&A::Speed) && first.takes_speed() {
        super::speed::paste(p, sheet_id, first.view(), ids, timing, ripple)?;
    }
    let targets = with_sounds(p, sheet_id, ids);
    for &id in &targets {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
        put(p, sheet_id, ti, from, &mut c, attributes, timing);
        save(p, sheet_id, ti, ci, c)?;
    }
    if let Some(flags) = norm_flags {
        set_flags(p, sheet_id, &targets, &flags);
    }
    Ok(())
}

pub fn remove(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    attributes: &[ClipAttribute],
    ripple: bool,
) -> Result<()> {
    if attributes.contains(&A::Speed) {
        speeds(p, sheet_id, ids, 1.0, ripple)?;
    }
    let targets = with_sounds(p, sheet_id, ids);
    for &id in &targets {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let mut c = p.tracks(sheet_id).at(ti).clips.at(ci).cloned();
        cleared(p, sheet_id, ti, &mut c, attributes);
        save(p, sheet_id, ti, ci, c)?;
    }
    if attributes.contains(&A::Flags) {
        set_flags(p, sheet_id, &targets, &[]);
    }
    Ok(())
}
