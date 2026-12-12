use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::{AudioPlugin, Bus, Insert, InsertEffect, Project, TrackFormat, TrackKind};
use crate::plugins::PluginCatalog;
use crate::request::{AudioPluginSet, NoiseReductionSet, ReverbSet};
use crate::time::Rational;

pub const INSERTS_MOST: usize = 6;
pub const FORGOTTEN_DB: f64 = 120.0;
pub const PLUGIN_MEMORY_SECS: f64 = 1.0;

pub fn plugin_lead_frames(fps: Rational) -> i64 {
    (fps.num() - 1) / fps.den()
}

pub fn memory_secs(i: &Insert) -> f64 {
    match i {
        Insert::NoiseReduction(n) if n.heard() => {
            crate::noise_reduction::memory_secs(n, FORGOTTEN_DB)
        }
        Insert::Reverb(r) if r.heard() => crate::reverb::memory_secs(r, FORGOTTEN_DB),
        Insert::Plugin(p) if p.heard() => PLUGIN_MEMORY_SECS,
        _ => 0.0,
    }
}

pub fn lead_frames(i: &Insert, fps: Rational) -> i64 {
    match i {
        Insert::Plugin(p) if p.heard() => plugin_lead_frames(fps),
        Insert::Plugin(_) => 0,
        _ => (memory_secs(i) * fps.as_f64()).ceil() as i64,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InsertChange {
    pub on: Option<bool>,
    pub effect: Option<InsertEffect>,
    pub noise_reduction: Option<NoiseReductionSet>,
    pub reverb: Option<ReverbSet>,
    pub plugin: Option<AudioPluginSet>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StripKind {
    Track,
    Bus,
}

fn strip_kind(id: &str) -> StripKind {
    match Bus::number_of(id) {
        Some(_) => StripKind::Bus,
        None => StripKind::Track,
    }
}

fn strip_mut<'a>(
    p: &'a mut Project,
    id: &str,
) -> Result<(&'a mut Vec<Insert>, TrackFormat, StripKind)> {
    if Bus::number_of(id).is_some() {
        let buses = p.buses_mut()?;
        let i = Bus::position(buses, id).ok_or_else(|| Error::not_found(format!("no bus {id}")))?;
        let format = buses[i].format;
        return Ok((&mut buses[i].inserts, format, StripKind::Bus));
    }
    let t = p
        .track_mut(id)
        .ok_or_else(|| Error::not_found(format!("no track {id}")))?;
    if t.kind != TrackKind::Audio {
        return Err(Error::invalid(format!(
            "{id} is a video track: it has no sound"
        )));
    }
    let format = t.format;
    Ok((&mut t.inserts, format, StripKind::Track))
}

fn place(id: &str, inserts: &[Insert], n: usize) -> Result<usize> {
    match (1..=inserts.len()).contains(&n) {
        true => Ok(n - 1),
        false => Err(Error::not_found(format!("{id} has no insert {n}"))),
    }
}

fn slot(id: &str, inserts: &[Insert], at: Option<usize>) -> Result<usize> {
    let len = inserts.len();
    match at {
        None => Ok(len),
        Some(n) if (1..=len + 1).contains(&n) => Ok(n - 1),
        Some(n) => Err(Error::invalid(format!(
            "an insert of {id} takes a number from 1 to {}, not {n}",
            len + 1
        ))),
    }
}

fn room(id: &str, inserts: &[Insert], kind: StripKind) -> Result<()> {
    let what = match kind {
        StripKind::Track => "track",
        StripKind::Bus => "bus",
    };
    match inserts.len() < INSERTS_MOST {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{id} has {INSERTS_MOST} inserts, the most a {what} has"
        ))),
    }
}

fn fits(id: &str, format: TrackFormat, i: &Insert) -> Result<()> {
    let channels = format.channels();
    if matches!(i, Insert::Reverb(r) if r.on) && channels > crate::reverb::MOST_CHANNELS {
        return Err(Error::invalid(format!(
            "{id} has {channels} channels: a Reverb takes 2 at most"
        )));
    }
    Ok(())
}

pub fn checked_strip(id: &str, format: TrackFormat, inserts: &[Insert]) -> Result<()> {
    if inserts.len() > INSERTS_MOST {
        return Err(Error::invalid(format!(
            "{} inserts: {id} has {INSERTS_MOST} at most",
            inserts.len()
        )));
    }
    for i in inserts {
        if let Some(why) = i.problem() {
            return Err(Error::invalid(why));
        }
        fits(id, format, i)?;
    }
    Ok(())
}

pub fn checked(t: TrackView<'_>, format: TrackFormat, inserts: &[Insert]) -> Result<()> {
    checked_strip(&t.id, format, inserts)
}

pub fn strip_problem(inserts: &[Insert]) -> Option<String> {
    if inserts.len() > INSERTS_MOST {
        return Some(format!(
            "{} inserts, more than {INSERTS_MOST}",
            inserts.len()
        ));
    }
    inserts.iter().find_map(Insert::problem)
}

pub fn problem(t: TrackView<'_>) -> Option<String> {
    strip_problem(&t.inserts)
}

pub fn add(p: &mut Project, track: &str, effect: InsertEffect, at: Option<usize>) -> Result<()> {
    if effect == InsertEffect::Plugin {
        return Err(Error::usage("give `plugin` with `effect: plugin`"));
    }
    let (inserts, format, kind) = strip_mut(p, track)?;
    room(track, inserts, kind)?;
    let k = slot(track, inserts, at)?;
    let insert = Insert::first(effect);
    fits(track, format, &insert)?;
    inserts.insert(k, insert);
    Ok(())
}

pub fn add_plugin(
    p: &mut Project,
    track: &str,
    plugin: AudioPlugin,
    at: Option<usize>,
) -> Result<()> {
    if let Some(why) = crate::plugins::problem(&plugin) {
        return Err(Error::invalid(why));
    }
    let (inserts, format, kind) = strip_mut(p, track)?;
    room(track, inserts, kind)?;
    let k = slot(track, inserts, at)?;
    let insert = Insert::Plugin(plugin);
    fits(track, format, &insert)?;
    inserts.insert(k, insert);
    Ok(())
}

pub fn set(
    p: &mut Project,
    track: &str,
    n: usize,
    change: &InsertChange,
    catalog: &PluginCatalog,
) -> Result<()> {
    let given = usize::from(change.noise_reduction.is_some())
        + usize::from(change.reverb.is_some())
        + usize::from(change.plugin.is_some());
    if given > 1 {
        return Err(Error::usage(
            "give only one of noise_reduction, reverb or plugin",
        ));
    }
    let (inserts, format, _) = strip_mut(p, track)?;
    let k = place(track, inserts, n)?;
    let mut next = match change.effect {
        Some(InsertEffect::Plugin) => {
            let ps = change
                .plugin
                .as_ref()
                .ok_or_else(|| Error::usage("give `plugin` when replacing with a plugin"))?;
            let id = ps
                .id
                .as_deref()
                .ok_or_else(|| Error::usage("give `plugin.id` when replacing with a plugin"))?;
            let mut plugin = super::plugins::resolve(catalog, id, ps.format, ps.name.as_deref())?;
            super::plugins::patch(&mut plugin, ps)?;
            Insert::Plugin(plugin)
        }
        Some(e) => {
            let start = Insert::first(e);
            apply_settings(start, track, n, change)?
        }
        None => apply_settings(inserts[k].clone(), track, n, change)?,
    };
    if let Some(on) = change.on {
        next = next.switched(on);
    }
    if let Some(why) = next.problem() {
        return Err(Error::invalid(why));
    }
    fits(track, format, &next)?;
    inserts[k] = next;
    Ok(())
}

fn apply_settings(start: Insert, track: &str, n: usize, change: &InsertChange) -> Result<Insert> {
    match (
        start,
        &change.noise_reduction,
        &change.reverb,
        &change.plugin,
    ) {
        (Insert::NoiseReduction(old), Some(set), None, None) => Ok(Insert::NoiseReduction(
            crate::noise_reduction::patched(Some(old), set)?,
        )),
        (Insert::Reverb(old), None, Some(set), None) => {
            Ok(Insert::Reverb(crate::reverb::patched(Some(old), set)?))
        }
        (Insert::Plugin(mut old), None, None, Some(set)) => {
            super::plugins::patch(&mut old, set)?;
            Ok(Insert::Plugin(old))
        }
        (Insert::NoiseReduction(_), None, Some(_), None) => Err(Error::invalid(format!(
            "insert {n} of {track} is Noise Reduction: it takes no reverb"
        ))),
        (Insert::NoiseReduction(_), None, None, Some(_)) => Err(Error::invalid(format!(
            "insert {n} of {track} is Noise Reduction: it takes no plugin settings"
        ))),
        (Insert::Reverb(_), Some(_), None, None) => Err(Error::invalid(format!(
            "insert {n} of {track} is a Reverb: it takes no noise_reduction"
        ))),
        (Insert::Reverb(_), None, None, Some(_)) => Err(Error::invalid(format!(
            "insert {n} of {track} is a Reverb: it takes no plugin settings"
        ))),
        (Insert::Plugin(_), Some(_), None, None) => Err(Error::invalid(format!(
            "insert {n} of {track} is an audio plugin: it takes no noise_reduction"
        ))),
        (Insert::Plugin(_), None, Some(_), None) => Err(Error::invalid(format!(
            "insert {n} of {track} is an audio plugin: it takes no reverb"
        ))),
        (i, None, None, None) => Ok(i),
        _ => Err(Error::usage(
            "give only one of noise_reduction, reverb or plugin",
        )),
    }
}

pub fn remove(p: &mut Project, track: &str, n: usize) -> Result<()> {
    let (inserts, _, _) = strip_mut(p, track)?;
    let k = place(track, inserts, n)?;
    inserts.remove(k);
    Ok(())
}

pub fn moved(
    p: &mut Project,
    track: &str,
    n: usize,
    (to_track, to): (Option<&str>, Option<usize>),
    copy: bool,
) -> Result<()> {
    let dest = to_track.unwrap_or(track);
    if strip_kind(track) != strip_kind(dest) {
        return Err(Error::invalid(
            "cannot move an insert between a track and a bus",
        ));
    }
    let (inserts, format, kind) = strip_mut(p, track)?;
    let k = place(track, inserts, n)?;
    let insert = inserts[k].clone();
    if dest == track {
        match copy {
            true => {
                room(track, inserts, kind)?;
                fits(track, format, &insert)?;
            }
            false => {
                inserts.remove(k);
            }
        }
        let at = slot(track, inserts, to)?;
        inserts.insert(at, insert);
        return Ok(());
    }
    let (dst_inserts, dst_format, dst_kind) = strip_mut(p, dest)?;
    room(dest, dst_inserts, dst_kind)?;
    let at = slot(dest, dst_inserts, to)?;
    fits(dest, dst_format, &insert)?;
    dst_inserts.insert(at, insert);
    if !copy {
        strip_mut(p, track)?.0.remove(k);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::model::{
        AudioPlugin, Insert, InsertEffect, PluginFormat, Project, Settings, TrackFormat,
    };

    use crate::time::Rational;

    use super::{
        InsertChange, add, lead_frames, memory_secs, moved, plugin_lead_frames, remove, set,
    };

    #[test]
    fn enabled_plugin_insert_requests_tail_preroll_and_bypassed_does_not() {
        let mut plug = AudioPlugin::new(
            PluginFormat::Vst3,
            "00000000000000000000000000000001",
            "Rev",
        );
        assert_eq!(memory_secs(&Insert::Plugin(plug.clone())), 1.0);
        plug.on = false;
        assert_eq!(memory_secs(&Insert::Plugin(plug)), 0.0);
    }

    #[test]
    fn plugin_lead_frames_stays_strictly_under_one_second_across_rates() {
        assert_eq!(plugin_lead_frames(Rational::new(24, 1).unwrap()), 23);
        assert_eq!(plugin_lead_frames(Rational::new(24000, 1001).unwrap()), 23);
        assert_eq!(plugin_lead_frames(Rational::new(25, 1).unwrap()), 24);
        assert_eq!(plugin_lead_frames(Rational::new(30, 1).unwrap()), 29);
        assert_eq!(plugin_lead_frames(Rational::new(30000, 1001).unwrap()), 29);
        assert_eq!(plugin_lead_frames(Rational::new(60, 1).unwrap()), 59);
        assert_eq!(plugin_lead_frames(Rational::new(60000, 1001).unwrap()), 59);
        assert_eq!(plugin_lead_frames(Rational::new(1, 1).unwrap()), 0);
        let mut plug = AudioPlugin::new(PluginFormat::Clap, "test.delay", "Delay");
        assert_eq!(
            lead_frames(&Insert::Plugin(plug.clone()), Rational::new(24, 1).unwrap()),
            23
        );
        assert_eq!(
            lead_frames(&Insert::Plugin(plug.clone()), Rational::new(30, 1).unwrap()),
            29
        );
        plug.on = false;
        assert_eq!(
            lead_frames(&Insert::Plugin(plug), Rational::new(24, 1).unwrap()),
            0
        );
    }

    fn project() -> Project {
        let mut p = Project::new(Settings::default());
        crate::ops::timelines::new(&mut p, &Default::default()).unwrap();
        if p.track("A1").is_none() {
            p.tracks.push(crate::model::Track::new(
                "A1",
                crate::model::TrackKind::Audio,
            ));
        }
        p
    }

    #[test]
    fn bus_inserts_support_add_set_and_remove() {
        let mut p = project();
        add(&mut p, "B1", InsertEffect::NoiseReduction, None).unwrap();
        add(&mut p, "B1", InsertEffect::Reverb, None).unwrap();
        let change = InsertChange {
            on: Some(false),
            effect: None,
            noise_reduction: None,
            reverb: None,
            plugin: None,
        };
        set(&mut p, "B1", 2, &change, &Default::default()).unwrap();
        assert!(!p.bus("B1").unwrap().inserts[1].on());
        remove(&mut p, "B1", 1).unwrap();
        let inserts = p.bus("B1").unwrap().inserts;
        assert_eq!(inserts.len(), 1);
        assert_eq!(inserts[0].effect(), InsertEffect::Reverb);
    }

    #[test]
    fn moving_insert_between_track_and_bus_is_refused() {
        let mut p = project();
        add(&mut p, "A1", InsertEffect::Reverb, None).unwrap();
        add(&mut p, "B1", InsertEffect::NoiseReduction, None).unwrap();
        assert!(moved(&mut p, "A1", 1, (Some("B1"), None), false).is_err());
        assert!(moved(&mut p, "B1", 1, (Some("A1"), None), false).is_err());
    }

    #[test]
    fn wide_bus_refuses_reverb_insert() {
        let mut p = project();
        let id = crate::ops::buses::add(&mut p, Some(TrackFormat::FiveOne), Some("Surround"), None)
            .unwrap();
        assert!(add(&mut p, &id, InsertEffect::Reverb, None).is_err());
    }
}
