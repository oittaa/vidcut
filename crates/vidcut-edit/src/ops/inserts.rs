use vidcut_base::error::{Error, Result};
use vidcut_project::lookup::inserts::INSERTS_MOST;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    AudioPlugin, Bus, BusOrTrack, Insert, InsertEffect, Project, TrackFormat, TrackKind, TrackView,
};
use vidcut_project::plugins::PluginCatalog;
use vidcut_project::sound_sets::{AudioPluginSet, NoiseReductionSet, ReverbSet};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct InsertChange {
    pub on: Option<bool>,
    pub effect: Option<InsertEffect>,
    pub noise_reduction: Option<NoiseReductionSet>,
    pub reverb: Option<ReverbSet>,
    pub plugin: Option<AudioPluginSet>,
}

fn strip_mut<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: BusOrTrack,
) -> Result<(&'a mut Vec<Insert>, TrackFormat, bool)> {
    match id {
        BusOrTrack::Bus(bus) => {
            let buses = p.buses_mut()?;
            let i = Bus::position(buses, bus)
                .ok_or_else(|| Error::not_found(format!("no bus {bus}")))?;
            let format = buses[i].format;
            Ok((&mut buses[i].inserts, format, true))
        }
        BusOrTrack::Track(track_id) => {
            let (ti, kind, place, format) = {
                let tracks = p.tracks(sheet_id);
                let ti = tracks
                    .index_of(track_id)
                    .ok_or_else(|| Error::not_found(format!("no track {track_id}")))?;
                let t = tracks.at(ti);
                (ti, t.kind, t.place(), t.format)
            };
            if kind != TrackKind::Audio {
                return Err(Error::invalid(format!(
                    "{place} is a video track: it has no sound"
                )));
            }
            Ok((
                &mut p.tracks_mut(sheet_id).head_mut(ti).inserts,
                format,
                false,
            ))
        }
    }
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

fn room(id: &str, inserts: &[Insert], bus: bool) -> Result<()> {
    let what = if bus { "bus" } else { "track" };
    match inserts.len() < INSERTS_MOST {
        true => Ok(()),
        false => Err(Error::invalid(format!(
            "{id} has {INSERTS_MOST} inserts, the most a {what} has"
        ))),
    }
}

fn fits(id: impl std::fmt::Display, format: TrackFormat, i: &Insert) -> Result<()> {
    let channels = format.channels();
    if matches!(i, Insert::Reverb(r) if r.on) && channels > vidcut_project::reverb::MOST_CHANNELS {
        return Err(Error::invalid(format!(
            "{id} has {channels} channels: a Reverb takes 2 at most"
        )));
    }
    Ok(())
}

pub(crate) fn checked_strip(
    id: impl std::fmt::Display + Copy,
    format: TrackFormat,
    inserts: &[Insert],
) -> Result<()> {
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

pub(crate) fn checked(t: TrackView<'_>, format: TrackFormat, inserts: &[Insert]) -> Result<()> {
    let place = t.place();
    checked_strip(place.as_str(), format, inserts)
}

pub(crate) fn strip_problem(inserts: &[Insert]) -> Option<String> {
    if inserts.len() > INSERTS_MOST {
        return Some(format!(
            "{} inserts, more than {INSERTS_MOST}",
            inserts.len()
        ));
    }
    inserts.iter().find_map(Insert::problem)
}

pub(crate) fn problem(t: TrackView<'_>) -> Option<String> {
    strip_problem(&t.inserts)
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    track: BusOrTrack,
    effect: InsertEffect,
    at: Option<usize>,
) -> Result<()> {
    if effect == InsertEffect::Plugin {
        return Err(Error::usage("give `plugin` with `effect: plugin`"));
    }
    let name = track.place(p.tracks(sheet_id));
    let (inserts, format, bus) = strip_mut(p, sheet_id, track)?;
    room(&name, inserts, bus)?;
    let k = slot(&name, inserts, at)?;
    let insert = Insert::first(effect);
    fits(&name, format, &insert)?;
    inserts.insert(k, insert);
    Ok(())
}

pub fn add_plugin(
    p: &mut Project,
    sheet_id: &SheetId,
    track: BusOrTrack,
    plugin: AudioPlugin,
    at: Option<usize>,
) -> Result<()> {
    if let Some(why) = vidcut_project::plugins::problem(&plugin) {
        return Err(Error::invalid(why));
    }
    let name = track.place(p.tracks(sheet_id));
    let (inserts, format, bus) = strip_mut(p, sheet_id, track)?;
    room(&name, inserts, bus)?;
    let k = slot(&name, inserts, at)?;
    let insert = Insert::Plugin(plugin);
    fits(&name, format, &insert)?;
    inserts.insert(k, insert);
    Ok(())
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    track: BusOrTrack,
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
    let name = track.place(p.tracks(sheet_id));
    let (inserts, format, _) = strip_mut(p, sheet_id, track)?;
    let k = place(&name, inserts, n)?;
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
            apply_settings(start, &name, n, change)?
        }
        None => apply_settings(inserts[k].clone(), &name, n, change)?,
    };
    if let Some(on) = change.on {
        next = next.switched(on);
    }
    if let Some(why) = next.problem() {
        return Err(Error::invalid(why));
    }
    fits(&name, format, &next)?;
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
            vidcut_project::noise_reduction::patched(Some(old), set)?,
        )),
        (Insert::Reverb(old), None, Some(set), None) => Ok(Insert::Reverb(
            vidcut_project::reverb::patched(Some(old), set)?,
        )),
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

pub fn remove(p: &mut Project, sheet_id: &SheetId, track: BusOrTrack, n: usize) -> Result<()> {
    let name = track.place(p.tracks(sheet_id));
    let (inserts, _, _) = strip_mut(p, sheet_id, track)?;
    let k = place(&name, inserts, n)?;
    inserts.remove(k);
    Ok(())
}

pub fn moved(
    p: &mut Project,
    sheet_id: &SheetId,
    track: BusOrTrack,
    n: usize,
    (to_track, to): (Option<BusOrTrack>, Option<usize>),
    copy: bool,
) -> Result<()> {
    let dest = to_track.unwrap_or(track);
    if track.is_bus() != dest.is_bus() {
        return Err(Error::invalid(
            "cannot move an insert between a track and a bus",
        ));
    }
    let name = track.place(p.tracks(sheet_id));
    let (inserts, format, bus) = strip_mut(p, sheet_id, track)?;
    let k = place(&name, inserts, n)?;
    let insert = inserts[k].clone();
    if dest == track {
        match copy {
            true => {
                room(&name, inserts, bus)?;
                fits(&name, format, &insert)?;
            }
            false => {
                inserts.remove(k);
            }
        }
        let at = slot(&name, inserts, to)?;
        inserts.insert(at, insert);
        return Ok(());
    }
    let dest_name = dest.place(p.tracks(sheet_id));
    let (dst_inserts, dst_format, dst_bus) = strip_mut(p, sheet_id, dest)?;
    room(&dest_name, dst_inserts, dst_bus)?;
    let at = slot(&dest_name, dst_inserts, to)?;
    fits(&dest_name, dst_format, &insert)?;
    dst_inserts.insert(at, insert);
    if !copy {
        strip_mut(p, sheet_id, track)?.0.remove(k);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use vidcut_project::model::{
        AudioPlugin, Insert, InsertEffect, PluginFormat, Project, Settings, TrackFormat,
    };

    use vidcut_project::insert_memory::{lead_frames, memory_secs, plugin_lead_frames};
    use vidcut_project::time::Rational;

    use super::{InsertChange, add, moved, remove, set};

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
        let a1 = vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
            .unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1).is_none() {
            let sheet = p.open_sheet();
            crate::ops::tracks::add_track(&mut p, &sheet, vidcut_project::model::TrackKind::Audio);
        }
        p
    }

    #[test]
    fn bus_inserts_support_add_set_and_remove() {
        use vidcut_project::model::{BusOrTrack, FIRST_BUS};
        let b1 = BusOrTrack::Bus(FIRST_BUS);
        let mut p = project();
        let p_sheet = &p.open_sheet();
        add(&mut p, p_sheet, b1, InsertEffect::NoiseReduction, None).unwrap();
        let p_sheet = &p.open_sheet();
        add(&mut p, p_sheet, b1, InsertEffect::Reverb, None).unwrap();
        let change = InsertChange {
            on: Some(false),
            effect: None,
            noise_reduction: None,
            reverb: None,
            plugin: None,
        };
        let p_sheet = &p.open_sheet();
        set(&mut p, p_sheet, b1, 2, &change, &Default::default()).unwrap();
        assert!(!p.bus(FIRST_BUS).unwrap().inserts[1].on());
        let p_sheet = &p.open_sheet();
        remove(&mut p, p_sheet, b1, 1).unwrap();
        let inserts = p.bus(FIRST_BUS).unwrap().inserts;
        assert_eq!(inserts.len(), 1);
        assert_eq!(inserts[0].effect(), InsertEffect::Reverb);
    }

    #[test]
    fn moving_insert_between_track_and_bus_is_refused() {
        use vidcut_project::model::{BusOrTrack, FIRST_BUS};
        let b1 = BusOrTrack::Bus(FIRST_BUS);
        let mut p = project();
        let slot =
            vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
                .unwrap();
        let a1 = BusOrTrack::Track(p.tracks(&p.open_sheet()).id_of_slot(slot).unwrap());
        let p_sheet = &p.open_sheet();
        add(&mut p, p_sheet, a1, InsertEffect::Reverb, None).unwrap();
        let p_sheet = &p.open_sheet();
        add(&mut p, p_sheet, b1, InsertEffect::NoiseReduction, None).unwrap();
        let p_sheet = &p.open_sheet();
        assert!(moved(&mut p, p_sheet, a1, 1, (Some(b1), None), false).is_err());
        let p_sheet = &p.open_sheet();
        assert!(moved(&mut p, p_sheet, b1, 1, (Some(a1), None), false).is_err());
    }

    #[test]
    fn wide_bus_refuses_reverb_insert() {
        use vidcut_project::model::BusOrTrack;
        let mut p = project();
        let id = crate::ops::buses::add(&mut p, Some(TrackFormat::FiveOne), Some("Surround"), None)
            .unwrap();
        let p_sheet = &p.open_sheet();
        assert!(
            add(
                &mut p,
                p_sheet,
                BusOrTrack::Bus(id),
                InsertEffect::Reverb,
                None
            )
            .is_err()
        );
    }
}
