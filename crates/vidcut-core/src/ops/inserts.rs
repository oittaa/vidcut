use crate::error::{Error, Result};
use crate::model::{AudioPlugin, Insert, InsertEffect, Project, Track, TrackKind};
use crate::plugins::PluginCatalog;
use crate::request::{AudioPluginSet, NoiseReductionSet, ReverbSet};

pub const INSERTS_MOST: usize = 6;
pub const FORGOTTEN_DB: f64 = 120.0;
pub const PLUGIN_MEMORY_SECS: f64 = 2.0;

pub fn memory_secs(i: &Insert) -> f64 {
    match i {
        Insert::NoiseReduction(n) => crate::noise_reduction::memory_secs(n, FORGOTTEN_DB),
        Insert::Reverb(r) => crate::reverb::memory_secs(r, FORGOTTEN_DB),
        Insert::Plugin(p) if p.on => PLUGIN_MEMORY_SECS,
        Insert::Plugin(_) => 0.0,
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

fn sound_track<'a>(p: &'a mut Project, track: &str) -> Result<&'a mut Track> {
    let t = p
        .track_mut(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    if t.kind != TrackKind::Audio {
        return Err(Error::invalid(format!(
            "{track} is a video track: it has no sound"
        )));
    }
    Ok(t)
}

fn place(t: &Track, n: usize) -> Result<usize> {
    match (1..=t.inserts.len()).contains(&n) {
        true => Ok(n - 1),
        false => Err(Error::not_found(format!("{} has no insert {n}", t.id))),
    }
}

fn slot(t: &Track, at: Option<usize>) -> Result<usize> {
    let len = t.inserts.len();
    match at {
        None => Ok(len),
        Some(n) if (1..=len + 1).contains(&n) => Ok(n - 1),
        Some(n) => Err(Error::invalid(format!(
            "an insert of {} takes a number from 1 to {}, not {n}",
            t.id,
            len + 1
        ))),
    }
}

fn room(t: &Track) -> Result<()> {
    match t.inserts.len() < INSERTS_MOST {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{} has {INSERTS_MOST} inserts, the most a track has",
            t.id
        ))),
    }
}

fn fits(t: &Track, format: crate::model::TrackFormat, i: &Insert) -> Result<()> {
    let channels = format.channels();
    if matches!(i, Insert::Reverb(r) if r.on) && channels > crate::reverb::MOST_CHANNELS {
        return Err(Error::invalid(format!(
            "{} has {channels} channels: a Reverb takes 2 at most",
            t.id
        )));
    }
    Ok(())
}

pub fn checked(t: &Track, format: crate::model::TrackFormat, inserts: &[Insert]) -> Result<()> {
    if inserts.len() > INSERTS_MOST {
        return Err(Error::invalid(format!(
            "{} inserts: a track has {INSERTS_MOST} at most",
            inserts.len()
        )));
    }
    for i in inserts {
        if let Some(why) = i.problem() {
            return Err(Error::invalid(why));
        }
        fits(t, format, i)?;
    }
    Ok(())
}

pub fn problem(t: &Track) -> Option<String> {
    if t.inserts.len() > INSERTS_MOST {
        return Some(format!(
            "{} inserts, more than {INSERTS_MOST}",
            t.inserts.len()
        ));
    }
    t.inserts.iter().find_map(Insert::problem)
}

pub fn add(p: &mut Project, track: &str, effect: InsertEffect, at: Option<usize>) -> Result<()> {
    if effect == InsertEffect::Plugin {
        return Err(Error::usage("give `plugin` with `effect: plugin`"));
    }
    let t = sound_track(p, track)?;
    room(t)?;
    let k = slot(t, at)?;
    let insert = Insert::first(effect);
    fits(t, t.format, &insert)?;
    t.inserts.insert(k, insert);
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
    let t = sound_track(p, track)?;
    room(t)?;
    let k = slot(t, at)?;
    let insert = Insert::Plugin(plugin);
    fits(t, t.format, &insert)?;
    t.inserts.insert(k, insert);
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
    let t = sound_track(p, track)?;
    let k = place(t, n)?;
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
        None => apply_settings(t.inserts[k].clone(), track, n, change)?,
    };
    if let Some(on) = change.on {
        next = next.switched(on);
    }
    if let Some(why) = next.problem() {
        return Err(Error::invalid(why));
    }
    fits(t, t.format, &next)?;
    t.inserts[k] = next;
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
    let t = sound_track(p, track)?;
    let k = place(t, n)?;
    t.inserts.remove(k);
    Ok(())
}

pub fn moved(
    p: &mut Project,
    track: &str,
    n: usize,
    (to_track, to): (Option<&str>, Option<usize>),
    copy: bool,
) -> Result<()> {
    let from = sound_track(p, track)?;
    let k = place(from, n)?;
    let insert = from.inserts[k].clone();
    let dest = to_track.unwrap_or(track);
    if dest == track {
        match copy {
            true => {
                room(from)?;
                fits(from, from.format, &insert)?;
            }
            false => {
                from.inserts.remove(k);
            }
        }
        let at = slot(from, to)?;
        from.inserts.insert(at, insert);
        return Ok(());
    }
    let t = sound_track(p, dest)?;
    room(t)?;
    let at = slot(t, to)?;
    fits(t, t.format, &insert)?;
    t.inserts.insert(at, insert);
    if !copy {
        sound_track(p, track)?.inserts.remove(k);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::model::{AudioPlugin, Insert, PluginFormat};

    use super::memory_secs;

    #[test]
    fn enabled_plugin_insert_requests_tail_preroll_and_bypassed_does_not() {
        let mut plug = AudioPlugin::new(
            PluginFormat::Vst3,
            "00000000000000000000000000000001",
            "Rev",
        );
        assert_eq!(memory_secs(&Insert::Plugin(plug.clone())), 2.0);
        plug.on = false;
        assert_eq!(memory_secs(&Insert::Plugin(plug)), 0.0);
    }
}
