use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::clip_effects;
use super::*;
use crate::otio_json::is_compound_stack;
use vidcut_project::fader::{GAIN, PAN};
use vidcut_project::lookup;
use vidcut_project::model::{
    ClipAudio, ClipCache, ClipId, ClipRetime, ClipSource, ElasticWave, Generator, Marker, Timed,
    TimelineId,
};

pub(super) const SAME: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedCompound {
    pub own: Option<Compound>,
    pub stack: Kept,
    pub kept: KeptCompound,
    pub stack_name: String,
    pub fps: Rational,
    pub frames: i64,
    pub sequence_id: String,
}

impl ImportedCompound {
    pub fn name<'a>(&'a self, c: &'a ImportedClip) -> &'a str {
        [
            c.label(),
            self.own.as_ref().map_or("", |k| &k.name),
            &self.stack_name,
        ]
        .into_iter()
        .find(|n| !n.trim().is_empty())
        .unwrap_or("Compound Clip")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct MediaRef {
    pub url: String,
    pub shown: String,
    pub paths: Vec<PathBuf>,
    pub file_name: String,
    pub sequence: Option<Rational>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Counted {
    InItem,
    InFile { skipped: f64 },
    ByTimecode,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedClip {
    pub key: usize,
    pub track: String,
    pub layer: usize,
    pub clip: Timed,
    pub own: bool,
    pub named: bool,
    pub color: Option<String>,
    pub media: MediaRef,
    pub counted: Counted,
    pub sources: Vec<(u32, u32)>,
    pub link: Option<i64>,
    pub title_from: Option<Value>,
    pub compound: Option<ImportedCompound>,
    pub markers: Vec<NewMarker>,
}

impl ImportedClip {
    pub fn label(&self) -> &str {
        self.clip.name.as_deref().unwrap_or_default()
    }

    pub fn is_block(&self) -> bool {
        self.clip.is_generator() || self.compound.is_some()
    }

    pub fn has_picture(&self) -> bool {
        lookup::picture::has_picture(&self.clip)
    }
}

pub(super) struct Items<'a> {
    pub project: &'a Project,
    pub from: i64,
    pub rate: f64,
    pub locations: Locations<'a>,
    pub bundled: Vec<&'a Media>,
    pub drawn: &'a dyn Fn(&Title) -> titles::Drawn,
    pub links: HashMap<ClipId, i64>,
}

impl Items<'_> {
    pub(super) fn item(
        &self,
        c: Timed<&Clip>,
        (s, e): (i64, i64),
        stacks: &mut HashMap<TimelineId, Value>,
    ) -> Result<Value> {
        let (p, rate) = (self.project, self.rate);
        let fps = p.fps();
        let m = p.clip_media(&c);
        if m.is_none() && !c.is_block() {
            return Err(Error::internal(format!(
                "no media {}",
                c.media().map(|m| m.to_string()).unwrap_or_default()
            )));
        }
        let k = p.clip_played(&c).map(|k| k.as_compound(p));
        let k = k.as_deref();
        let skipped = m.map_or(0.0, |m| m.skipped_at(fps));
        let timecode = match m {
            Some(m) if !m.is_still() && m.sequence.is_none() => start_tc(m, fps),
            _ => 0.0,
        };
        let source = written_start(c, s, e - s);
        let at = match m.is_some_and(Media::is_still) {
            true => 0.0,
            false => skipped + source,
        };
        let clamped_at = at.max(0.0);
        let mut it = match k {
            Some(k) => {
                let mut it = stacked(p, k, self.drawn, stacks)?;
                if let Locations::Bundle(names) = self.locations {
                    bundle_nested(&mut it["children"], &self.bundled, names, k.sheet.fps);
                }
                it
            }
            None => with(
                json!({ "OTIO_SCHEMA": "Clip.2", "active_media_reference_key": "DEFAULT_MEDIA" }),
                [(
                    "media_references",
                    with(
                        json!({}),
                        [(
                            "DEFAULT_MEDIA",
                            self.reference(&c, m, source.max(0.0).round() as i64),
                        )],
                    ),
                )],
            ),
        };
        let mut own = vidcut_project::layers::piece(c, s, e);
        own.start -= self.from;
        own.linked_at = own.linked_at.map(|x| x - self.from);
        own.markers.clear();
        own.link.take_if(|_| self.links.contains_key(&c.id));
        let mut meta = with(json!({ "at": clamped_at }), [("clip", json!(own))]);
        if skipped != 0.0 {
            meta["skipped"] = json!(skipped);
        }
        if let Some(k) = k {
            let mut k = k.clone();
            (k.sheet.tracks, k.kept_otio, k.kept) = (Tracks::default(), None, None);
            meta["compound"] = json!(k);
        }
        let markers = (c.markers.iter())
            .map(|x| {
                let at = timecode + skipped + x.at as f64;
                otio_marker(x, at, x.duration.max(1), rate)
            })
            .collect();
        it["name"] = json!(self.label(&c, m));
        it["source_range"] = range(timecode + clamped_at, (e - s) as f64, rate);
        it["effects"] = Value::Array(self.effects(c, m, (s, e)));
        it["markers"] = Value::Array(markers);
        it["enabled"] = json!(c.enabled && !c.audio.as_ref().is_some_and(|a| a.muted));
        it["metadata"][VIDCUT] = meta;
        self.editor_fields(&mut it["metadata"], c, m, s);
        if let Some(k) = k {
            it["metadata"][EDITOR]["Sequence ID"] = json!(&k.sequence_id);
        }
        if let Some(x) = c.shown_color(m).and_then(otio_clip_color) {
            it["color"] = x;
        }
        Ok(it)
    }

    fn reference(&self, c: &Clip, m: Option<&Media>, source: i64) -> Value {
        let p = self.project;
        match (m, c.title(), c.generator()) {
            (Some(m), ..) => media_reference(p, m, self.locations, self.rate),
            (None, Some(t), _) => titles::reference(t, p.height(), &(self.drawn)(t), source),
            (None, None, Some(g)) => generators::reference(g, source),
            (None, None, None) if c.is_adjustment() => generators::adjustment_reference(),
            (None, None, None) => Value::Null,
        }
    }

    fn label(&self, c: &Clip, m: Option<&Media>) -> String {
        (c.name.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| c.is_adjustment().then(|| Clip::ADJUSTMENT_CLIP.to_string()))
            .or_else(|| {
                (c.compound().is_some())
                    .then(|| self.project.clip_name(c))
                    .flatten()
            })
            .or_else(|| m.map(|m| m.name.clone()))
            .or_else(|| c.title().map(|t| titles::name(t).to_string()))
            .or_else(|| (c.generator()).map(|g| vidcut_project::generators::name(g).to_string()))
            .unwrap_or_default()
    }

    fn effects(&self, c: Timed<&Clip>, m: Option<&Media>, (s, e): (i64, i64)) -> Vec<Value> {
        let p = self.project;
        let (cut, origin) = ((s > c.start, e < c.end()), c.content_at(s));
        let kept = match &c.audio {
            Some(au) => clip_effects::sound(au, cut, origin),
            None => (c.effects.as_ref())
                .map_or_else(Vec::new, |x| clip_effects::written(x, origin, cut.0, cut.1)),
        };
        let all = with_speed(&c, m.map(|m| p.media_limit(m)), self.rate, kept);
        match c.video {
            true => with_picture(&c, all, p.start_tc() + self.from, origin),
            false => all,
        }
    }

    fn editor_fields(&self, metadata: &mut Value, c: Timed<&Clip>, m: Option<&Media>, s: i64) {
        let channels = match &c.audio {
            Some(au) if c.compound().is_none() => {
                let held = m.map_or_else(|| vec![0, 1], |m| m.info.heard(au));
                let sources = held.iter().map(|&ch| {
                    let (track, ch) = m
                        .and_then(|m| m.info.sound_track_of(au.stream, ch))
                        .unwrap_or((au.stream as usize, ch));
                    json!({ "Source Channel ID": ch, "Source Track ID": track })
                });
                Some(sources.collect())
            }
            Some(_) => (!c.sound_channels.is_empty()).then(|| {
                (c.sound_channels.iter())
                    .map(|ch| json!({ "Source Channel ID": ch, "Source Track ID": 0 }))
                    .collect()
            }),
            None if !c.video => (c.generator()).and_then(generators::kept_channels),
            None => None,
        };
        let channels: Option<Vec<Value>> = channels;
        let fields = [
            ("Channels", channels.map(Value::Array)),
            ("Link Group ID", self.links.get(&c.id).map(|g| json!(g))),
            (
                "Media In",
                media_in(self.project, c, m, s).map(|x| json!(x)),
            ),
        ];
        for (name, value) in fields {
            if let Some(value) = value {
                metadata[EDITOR][name] = value;
            }
        }
    }
}

struct Pace {
    source: f64,
    media: MediaRef,
    counted: Counted,
    speed: Option<Speed>,
}

pub(super) struct Place<'a> {
    pub key: usize,
    pub track: &'a str,
    pub layer: usize,
    pub video: bool,
    pub start: i64,
    pub len: i64,
}

pub(super) struct Reader<'a> {
    pub fps: Rational,
    pub next_id: vidcut_project::model::NextIds,
    pub base: Option<&'a Path>,
    pub(crate) unplayed: Vec<String>,
    pub titles: Vec<String>,
    pub warnings: Vec<String>,
}

impl Reader<'_> {
    fn new_clip(&mut self) -> Result<ClipId> {
        self.next_id.try_alloc_clip().ok_or_else(super::too_large)
    }

    pub(super) fn item(&mut self, item: &Value, place: &Place) -> Result<Option<ImportedClip>> {
        let plain = plain_reference(item);
        let stack = is_compound_stack(item);
        if !(is_clip(item) || stack || plain.is_some()) || place.len <= 0 {
            return Ok(None);
        }
        let reference = media_reference_of(item);
        let adjustment = place.video && generators::is_adjustment(item, reference);
        let generated = place.video && schema(reference).starts_with("GeneratorReference");
        let block = stack || adjustment || plain.is_some() || generated;
        let (effects, time_effect) = clip_effects::read(item);
        let speed = (time_effect.clone())
            .map(|e| speed_of(e, item, self.fps, !block || stack, &mut self.unplayed));
        let pace = match block {
            true => Pace {
                source: time(&item["source_range"]["start_time"]).map_or(
                    0.0,
                    |(v, r)| match stack {
                        true => exact_frames(v, r, self.fps),
                        false => frames(v, r, self.fps) as f64,
                    },
                ),
                media: MediaRef::default(),
                counted: Counted::InItem,
                speed,
            },
            false => {
                let (media, source, counted) = clip_source(item, self.fps, self.base)?;
                Pace {
                    source,
                    media,
                    counted,
                    speed,
                }
            }
        };
        let own = self.own(item).filter(|own| {
            own.video == place.video && own.compound().is_some() == stack && own.is_block() == block
        });
        let is_own = own.is_some();
        let compound = stack.then(|| compound_of(item, self.fps));
        let (mut named, mut link, mut counted) = (false, link_group(item), pace.counted);
        let (clip, source) = match own {
            Some(mut own) => {
                let meta = &item["metadata"][VIDCUT];
                let skipped = meta["skipped"].as_f64().unwrap_or(0.0);
                let was = meta["at"].as_f64().unwrap_or(pace.source);
                let now = match pace.counted {
                    Counted::ByTimecode => was,
                    Counted::InItem | Counted::InFile { .. } => pace.source,
                };
                repaced(&mut own, (was, now), place.len, time_effect.as_ref(), &pace);
                (own.start, own.duration) = (place.start, place.len);
                turned(&mut own, item["enabled"].as_bool().unwrap_or(true));
                named = own.name.is_some() && own.name.as_deref() == item["name"].as_str();
                if !named {
                    own.name = given_name(item, compound.as_ref());
                }
                link = link.or(own.link.map(i64::from));
                if !block {
                    counted = Counted::InFile { skipped };
                }
                (own, now - skipped)
            }
            None => {
                let mut clip = bare(item, place, self.new_clip()?);
                paced(&mut clip, &pace, block && !stack);
                (clip, pace.source)
            }
        };
        let mut out = ImportedClip {
            key: place.key,
            track: place.track.to_string(),
            layer: place.layer,
            own: is_own,
            named,
            color: clip_color(item),
            sources: editor_sources(item),
            link,
            title_from: None,
            compound,
            markers: Vec::new(),
            media: pace.media.clone(),
            counted,
            clip,
        };
        if !is_own {
            self.content(&mut out, item, effects, plain.filter(|_| !adjustment));
        }
        out.clip.link = None;
        out.markers = clip_markers(item, source, self.fps);
        Ok(Some(out))
    }

    fn own(&mut self, item: &Value) -> Option<Timed> {
        let written = item["metadata"][VIDCUT].get("clip")?;
        let read = (Timed::<Clip>::deserialize(written).map_err(|e| e.to_string()))
            .and_then(|c| vidcut_project::values::alone(c.view()).map_or(Ok(c), Err));
        match read {
            Ok(c) => Some(c),
            Err(why) => {
                warn(
                    &mut self.warnings,
                    &format!(
                        "{}: what vidcut wrote on it couldn't be read ({why}); read as another \
                         editor's clip",
                        item["name"].as_str().unwrap_or("a clip")
                    ),
                );
                None
            }
        }
    }

    fn content(
        &mut self,
        out: &mut ImportedClip,
        item: &Value,
        mut effects: Vec<Value>,
        plain: Option<Value>,
    ) {
        let reference = media_reference_of(item);
        let (stack, block) = (out.compound.is_some(), schema(reference).starts_with("Gen"));
        let c = &mut out.clip;
        let origin = c.content_at(c.start);
        if !c.video && plain.is_none() {
            c.audio = Some(self.sound(c.view(), item, effects));
            if !stack {
                let on = std::mem::replace(&mut c.enabled, true);
                c.audio.iter_mut().for_each(|a| a.muted = !on);
            }
            return;
        }
        let unnamed = |c: &mut Clip, usual: &str| {
            c.name.take_if(|n| n == usual);
        };
        if generators::is_adjustment(item, reference) && c.video {
            c.source = ClipSource::Adjustment;
            unnamed(c, Clip::ADJUSTMENT_CLIP);
        } else if let Some(reference) = plain {
            c.source = ClipSource::Generator(Generator::Carried {
                name: carried_name(&reference),
                offline: schema(&reference).starts_with("MissingReference"),
                reference: Some(keep(&reference)),
            });
        } else if block && !stack {
            let shown = reference["name"].as_str().unwrap_or_default();
            if let Some(t) = titles::read(reference, titles::UNKNOWN_HEIGHT, origin) {
                self.titles
                    .push(c.name.clone().unwrap_or_else(|| "title".into()));
                unnamed(c, shown);
                unnamed(c, &t.label());
                out.title_from = Some(reference.clone());
                c.source = ClipSource::Title(Box::new(t));
            } else if let Some(g) = generators::read(reference, origin) {
                unnamed(c, shown);
                c.source = ClipSource::Generator(g);
            } else {
                c.source = ClipSource::Generator(Generator::Carried {
                    name: carried_name(reference),
                    offline: schema(reference).starts_with("MissingReference"),
                    reference: Some(keep(reference)),
                });
            }
        } else {
            c.retime = picture::take_retime(&mut effects);
        }
        if lookup::picture::has_picture(c) {
            c.picture = picture::take(&mut effects, origin);
        }
        c.effects = clip_effects::carried(effects, origin);
    }

    fn sound(&mut self, c: Timed<&Clip>, item: &Value, mut effects: Vec<Value>) -> ClipAudio {
        let origin = c.content_at(c.start);
        let absolute = |keys: Vec<Keyframe>| {
            let at = |k: Keyframe| Keyframe {
                frame: k.frame + origin,
                ..k
            };
            keys.into_iter().map(at).collect()
        };
        let gain_db = clip_effects::gain(item).unwrap_or(0.0);
        if !GAIN.contains(&gain_db) {
            self.warnings.push(format!(
                "{}: gain {gain_db:.1} dB set to the nearest of -100..30 dB",
                c.name.as_deref().unwrap_or("a clip")
            ));
        }
        let equalizer = clip_effects::equalizer(item);
        let gain_keys = absolute(clip_effects::gain_keys(item));
        let pan_keys = absolute(clip_effects::pan_keys(item));
        clip_effects::drop_gain_keys(&mut effects);
        clip_effects::drop_fades(&mut effects);
        clip_effects::drop_pan(&mut effects);
        clip_effects::drop_equalizer(&mut effects, equalizer.is_some());
        let keyed = c.speed.as_ref().is_some_and(|s| s.sections.len() > 1);
        ClipAudio {
            gain_db: gain_db.clamp(*GAIN.start(), *GAIN.end()),
            gain_keys,
            pan: (clip_effects::pan(item).unwrap_or(0.0)).clamp(*PAN.start(), *PAN.end()),
            pan_on: clip_effects::pan_on(item).unwrap_or(true),
            pan_keys,
            equalizer,
            effects: clip_effects::carried(effects, origin),
            fade_in: clip_effects::sound_fade(item, true),
            fade_out: clip_effects::sound_fade(item, false),
            elastic_wave: match keyed {
                true => ElasticWave::Voice,
                false => ElasticWave::Off,
            },
            ..ClipAudio::default()
        }
    }
}

fn carried_name(reference: &Value) -> String {
    if schema(reference).starts_with("MissingReference") {
        return "Media Offline".to_string();
    }
    [&reference["generator_kind"], &reference["name"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|n| !n.is_empty())
        .unwrap_or("generator")
        .to_string()
}
fn bare(item: &Value, place: &Place, id: ClipId) -> Timed {
    let name = item["name"].as_str().filter(|n| !n.is_empty());
    Timed {
        start: place.start,
        clip: Clip {
            duration: place.len,
            video: place.video,
            enabled: item["enabled"].as_bool().unwrap_or(true),
            name: name.map(str::to_string),
            retime: ClipRetime::Project,
            color: clip_color(item),
            render_cache: ClipCache::Auto,
            ..Clip::new(id, ClipSource::Offline)
        },
    }
}

fn paced(c: &mut Clip, pace: &Pace, plain_block: bool) {
    c.speed.clone_from(&pace.speed);
    if plain_block {
        c.source_in = pace.source as i64;
        return;
    }
    let (first, phase, skip) = first_shown(pace.source, c.duration, c.speed.as_ref());
    c.source_in = first;
    c.phase = phase;
    if let Some(s) = c.speed.as_mut() {
        s.skip = skip;
    }
}

fn repaced(c: &mut Timed, (was, now): (f64, f64), len: i64, effect: Option<&Value>, pace: &Pace) {
    let speed = match (&c.speed, effect) {
        (None, None) => Some(1.0),
        (Some(own), Some(e)) => match (own.scalar(), e["time_scalar"].as_f64()) {
            (Some(x), Some(y)) if (x - y).abs() < SAME => Some(x),
            (Some(x), None)
                if (x - 1.0).abs() < SAME
                    && own.effect.as_ref().and_then(open_kept).as_ref() == Some(e) =>
            {
                Some(x)
            }
            (None, None) => None,
            _ => return changed_speed(c, pace, len),
        },
        _ => return changed_speed(c, pace, len),
    };
    let top = |at: f64, len: i64| at + len as f64 * speed.map_or(0.0, |x| (-x).max(0.0));
    let moved = top(now, len) - top(was, c.duration);
    if moved.abs() < SAME {
        return;
    }
    let plain = match c.unretimed() {
        true => Some(1.0),
        false => speed,
    };
    match plain {
        Some(0.0) => {
            let pos = c.source_pos() + moved;
            c.set_source_pos(pos);
        }
        Some(x) => {
            let frames = (moved / x).round();
            c.walk(frames as i64);
            let rest = moved - frames * x;
            if rest.abs() > vidcut_project::pace::TIME_EPS {
                let pos = c.source_pos() + rest;
                c.set_source_pos(pos);
            }
        }
        None => {
            let skip = |s: &Option<Speed>| s.as_ref().map_or(0, |s| s.skip);
            let by = skip(&pace.speed) - skip(&c.speed);
            c.walk(by);
        }
    }
}

fn changed_speed(c: &mut Timed, pace: &Pace, len: i64) {
    let origin = c.content_at(c.start);
    c.duration = len;
    let plain_block = c.is_block() && c.compound().is_none();
    paced(c, pace, plain_block);
    let by = c.content_at(c.start) - origin;
    c.renumber(&Moved(by));
}

fn turned(c: &mut Clip, on: bool) {
    let muted = c.audio.as_ref().is_some_and(|a| a.muted);
    if on == (c.enabled && !muted) {
        return;
    }
    let plain = c.compound().is_none();
    match c.audio.as_mut() {
        Some(a) if on || plain => {
            a.muted = !on;
            c.enabled |= on;
        }
        _ => c.enabled = on,
    }
}

fn given_name(item: &Value, compound: Option<&ImportedCompound>) -> Option<String> {
    let name = multicam_name(item)
        .or_else(|| item["name"].as_str().map(str::to_string))
        .filter(|n| !n.is_empty())?;
    let usual = [
        media_reference_of(item)["name"].as_str(),
        compound
            .and_then(|k| k.own.as_ref())
            .map(|k| k.name.as_str()),
    ];
    (!usual.contains(&Some(name.as_str()))).then_some(name)
}

pub(super) fn marker(k: &Value, at: i64, fps: Rational) -> NewMarker {
    let own = read_json::<Marker>(&k["metadata"][VIDCUT]["marker"]);
    let written = k["color"].as_str().unwrap_or("");
    let color = (own.as_ref())
        .filter(|x| otio_color(&x.color) == written)
        .map_or_else(|| our_color(written).to_string(), |x| x.color.clone());
    let note = k["comment"]
        .as_str()
        .filter(|c| !c.is_empty())
        .or(k["metadata"][EDITOR]["Note"].as_str())
        .unwrap_or("");
    let duration = time(&k["marked_range"]["duration"]).map_or(1, |(v, r)| frames(v, r, fps));
    let (kept, keywords) = own.map_or((None, Vec::new()), |x| (Some(x.id), x.keywords));
    NewMarker {
        kept,
        at,
        duration: duration.max(1),
        name: k["name"].as_str().unwrap_or("").to_string(),
        color: Some(color),
        note: note.to_string(),
        keywords,
    }
}

fn clip_markers(item: &Value, source: f64, fps: Rational) -> Vec<NewMarker> {
    let start = time(&item["source_range"]["start_time"]);
    (item["markers"].as_array().into_iter().flatten())
        .filter_map(|k| {
            let t = time(&k["marked_range"]["start_time"])?;
            let at = match start {
                Some(s) => (source + exact_between(s, t, fps)).round() as i64,
                None => frames(t.0, t.1, fps),
            };
            (at >= 0).then(|| marker(k, at, fps))
        })
        .collect()
}
