use vidcut_base::error::{Error, Result};
use vidcut_project::lookup::buses::{order, send_count};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    BUS_CHANNELS_MOST, BUSES_MOST, Bus, BusId, BusOrTrack, BusSend, FIRST_BUS, Head, OUTPUTS_MOST,
    Project, SENDS_MOST, TrackFormat, TrackId, TrackKind, Tracks,
};

pub fn add(
    p: &mut Project,
    format: Option<TrackFormat>,
    name: Option<&str>,
    color: Option<&str>,
) -> Result<BusId> {
    let name = name.map(checked_name).transpose()?;
    let color = color.filter(|c| !c.is_empty());
    if let Some(c) = color {
        super::check_track_color(c)?;
    }
    let mut buses = p.buses().into_owned();
    let mut bus = new_bus(&buses, format, name);
    bus.color = color.map(str::to_string);
    buses.push(bus);
    if let Some(why) = problem(&buses) {
        return Err(Error::invalid(why));
    }
    let id = buses[buses.len() - 1].id;
    *p.buses_mut()? = buses;
    Ok(id)
}

fn new_bus(buses: &[Bus], format: Option<TrackFormat>, name: Option<String>) -> Bus {
    let mut bus = Bus::next(buses, format.unwrap_or(TrackFormat::Stereo));
    if let Some(n) = name {
        bus.name = n;
    }
    bus
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusProps {
    pub name: Option<String>,
    pub format: Option<TrackFormat>,
    pub volume_db: Option<f64>,
    pub muted: Option<bool>,
    pub outputs: Option<Vec<BusId>>,
    pub pan: Option<f64>,
    pub effects_in: Option<bool>,
    pub effects_order: Option<vidcut_project::model::EffectsOrder>,
    pub inserts: Option<Vec<vidcut_project::model::Insert>>,
    pub dynamics: Option<Option<Box<vidcut_project::sound_sets::TrackDynamicsSet>>>,
    pub sidechain_source: Option<Option<BusOrTrack>>,
    pub color: Option<Option<String>>,
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    id: BusId,
    props: &BusProps,
    users: &[vidcut_settings::dynamics::DynamicsUserPreset],
) -> Result<()> {
    if let Some(v) = props.volume_db
        && !vidcut_project::fader::FADER.contains(&v)
    {
        return Err(Error::invalid(format!("volume {v} dB outside -100..10 dB")));
    }
    let name = props.name.as_deref().map(checked_name).transpose()?;
    if let Some(Some(c)) = &props.color {
        super::check_track_color(c)?;
    }
    let mut buses = p.buses().into_owned();
    let i = index_in(&buses, id)?;
    if let Some(Some(set)) = &props.dynamics {
        vidcut_settings::dynamics::check_bus(
            buses[i].dynamics.as_ref(),
            set,
            props.sidechain_source,
            users,
        )?;
        if let Some(src) = &props.sidechain_source {
            vidcut_project::dynamics::checked_bus_strip(
                p.tracks(sheet_id),
                &buses,
                id,
                src.as_ref(),
            )?;
        }
    }
    if let Some(list) = &props.inserts {
        super::inserts::checked_strip(id, props.format.unwrap_or(buses[i].format), list)?;
    }
    let b = &mut buses[i];
    if let Some(n) = name {
        b.name = n;
    }
    if let Some(f) = props.format {
        b.format = f;
    }
    if let Some(v) = props.volume_db {
        b.volume_db = v;
    }
    if let Some(m) = props.muted {
        b.muted = m;
    }
    if let Some(outputs) = &props.outputs {
        if let Some(&target) = outputs
            .iter()
            .find(|&&target| b.sends.iter().any(|s| s.targets(target)))
        {
            return Err(Error::invalid(format!(
                "{id} sends to {target}: it cannot also output to it"
            )));
        }
        b.outputs.clone_from(outputs);
    }
    if let Some(v) = props.pan {
        b.pan = v;
    }
    if let Some(on) = props.effects_in {
        b.effects_in = on;
    }
    if let Some(order) = props.effects_order {
        b.effects_order = order;
    }
    if let Some(list) = &props.inserts {
        b.inserts.clone_from(list);
    }
    if let Some(change) = &props.dynamics {
        b.dynamics = change
            .as_ref()
            .map(|set| {
                vidcut_settings::dynamics::patched_bus(
                    b.dynamics.as_ref(),
                    set,
                    props.sidechain_source,
                    users,
                )
            })
            .transpose()?;
    }
    if let Some(c) = &props.color {
        b.color = c.clone();
    }
    if let Some(why) = problem(&buses) {
        return Err(Error::invalid(why));
    }
    *p.buses_mut()? = buses;
    Ok(())
}

pub fn remove(p: &mut Project, sheet_id: &SheetId, id: BusId) -> Result<()> {
    let buses = p.buses_mut()?;
    let gone = index_in(buses, id)?;
    if gone == 0 {
        return Err(Error::invalid(format!("{id} cannot be removed")));
    }
    let id = buses.remove(gone).id;
    for b in buses.iter_mut() {
        b.outputs.retain(|&o| o != id);
        drop_send_target(&mut b.sends, id);
        if let Some(d) = b.dynamics.as_mut()
            && d.sidechain.source.and_then(BusOrTrack::bus) == Some(id)
        {
            d.sidechain.source = None;
            d.sidechain.on = false;
        }
    }
    if let Some(t) = p.timeline_mut()
        && t.monitor.and_then(BusOrTrack::bus) == Some(id)
    {
        t.monitor = None;
    }
    for t in p
        .tracks_mut(sheet_id)
        .heads_mut()
        .filter(|t| t.kind == TrackKind::Audio)
    {
        t.outputs.retain(|&o| o != id);
        drop_send_target(&mut t.sends, id);
    }
    Ok(())
}

fn drop_send_target(sends: &mut Vec<BusSend>, bus: BusId) {
    for s in sends.iter_mut() {
        s.buses.retain(|&b| b != bus);
    }
    sends.retain(|s| !s.buses.is_empty());
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SendProps {
    pub level_db: Option<f64>,
    pub pan: Option<f64>,
    pub pre: Option<bool>,
    pub mute: Option<bool>,
}

pub fn add_send(
    p: &mut Project,
    sheet_id: &SheetId,
    strip: BusOrTrack,
    targets: &[BusId],
    props: &SendProps,
) -> Result<()> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "a track of a compound clip goes to the track that holds the clip",
        ));
    }
    if targets.is_empty() {
        return Err(Error::usage("give at least one bus for the send"));
    }
    let mut buses = p.buses().into_owned();
    for (k, &bus) in targets.iter().enumerate() {
        index_in(&buses, bus)?;
        if targets[..k].contains(&bus) {
            return Err(Error::invalid(format!("{bus} is listed twice")));
        }
    }
    let ids = targets.to_vec();
    match strip {
        BusOrTrack::Bus(strip_id) => {
            let i = index_in(&buses, strip_id)?;
            let format = buses[i].format;
            for &bus in &ids {
                if bus == strip_id {
                    return Err(Error::invalid(format!("{strip_id} cannot send to itself")));
                }
                if buses[i].outputs.contains(&bus) {
                    return Err(Error::invalid(format!(
                        "{strip_id} outputs to {bus}: it cannot also send to it"
                    )));
                }
                if buses[i].sends.iter().any(|s| s.targets(bus)) {
                    return Err(Error::invalid(format!("{strip_id} already sends to {bus}")));
                }
            }
            if send_count(&buses[i].sends) + ids.len() > SENDS_MOST {
                return Err(Error::invalid(format!(
                    "{strip_id} has {SENDS_MOST} sends, the most a bus has"
                )));
            }
            let mut send = BusSend::shared(ids);
            changed(&mut send, format, props)?;
            buses[i].sends.push(send);
            if let Some(why) = problem(&buses) {
                return Err(Error::invalid(why));
            }
            *p.buses_mut()? = buses;
            Ok(())
        }
        BusOrTrack::Track(track_id) => {
            let (ti, track) = audio_track_index(p, sheet_id, track_id)?;
            let t = p.tracks_mut(sheet_id).head_mut(ti);
            for &bus in &ids {
                if t.outputs.contains(&bus) {
                    return Err(Error::invalid(format!(
                        "{track} outputs to {bus}: it cannot also send to it"
                    )));
                }
                if t.sends.iter().any(|s| s.targets(bus)) {
                    return Err(Error::invalid(format!("{track} already sends to {bus}")));
                }
            }
            if send_count(&t.sends) + ids.len() > SENDS_MOST {
                return Err(Error::invalid(format!(
                    "{track} has {SENDS_MOST} sends, the most a track has"
                )));
            }
            let mut send = BusSend::shared(ids);
            changed(&mut send, t.format, props)?;
            t.sends.push(send);
            Ok(())
        }
    }
}

pub fn set_send(
    p: &mut Project,
    sheet_id: &SheetId,
    strip: BusOrTrack,
    bus: BusId,
    props: &SendProps,
) -> Result<()> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "a track of a compound clip goes to the track that holds the clip",
        ));
    }
    match strip {
        BusOrTrack::Bus(strip_id) => {
            let mut buses = p.buses().into_owned();
            let i = index_in(&buses, strip_id)?;
            let format = buses[i].format;
            let send = (buses[i].sends.iter_mut())
                .find(|s| s.targets(bus))
                .ok_or_else(|| Error::not_found(format!("{strip_id} has no send to {bus}")))?;
            changed(send, format, props)?;
            *p.buses_mut()? = buses;
            Ok(())
        }
        BusOrTrack::Track(track_id) => {
            let (ti, track) = audio_track_index(p, sheet_id, track_id)?;
            let t = p.tracks_mut(sheet_id).head_mut(ti);
            let format = t.format;
            let send = (t.sends.iter_mut())
                .find(|s| s.targets(bus))
                .ok_or_else(|| Error::not_found(format!("{track} has no send to {bus}")))?;
            changed(send, format, props)
        }
    }
}

pub fn remove_send(
    p: &mut Project,
    sheet_id: &SheetId,
    strip: BusOrTrack,
    bus: BusId,
    only: bool,
) -> Result<()> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "a track of a compound clip goes to the track that holds the clip",
        ));
    }
    match strip {
        BusOrTrack::Bus(strip_id) => {
            let mut buses = p.buses().into_owned();
            let i = index_in(&buses, strip_id)?;
            remove_send_from(&mut buses[i].sends, strip_id, bus, only)?;
            *p.buses_mut()? = buses;
            Ok(())
        }
        BusOrTrack::Track(track_id) => {
            let (ti, track) = audio_track_index(p, sheet_id, track_id)?;
            remove_send_from(
                &mut p.tracks_mut(sheet_id).head_mut(ti).sends,
                &track,
                bus,
                only,
            )
        }
    }
}

fn remove_send_from(
    sends: &mut Vec<BusSend>,
    strip: impl std::fmt::Display,
    bus: BusId,
    only: bool,
) -> Result<()> {
    let k = (sends.iter())
        .position(|s| s.targets(bus))
        .ok_or_else(|| Error::not_found(format!("{strip} has no send to {bus}")))?;
    if only && sends[k].buses.len() > 1 {
        sends[k].buses.retain(|&b| b != bus);
    } else {
        sends.remove(k);
    }
    Ok(())
}

fn changed(send: &mut BusSend, format: TrackFormat, props: &SendProps) -> Result<()> {
    let mut next = send.clone();
    if let Some(v) = props.level_db {
        next.level_db = v;
    }
    if let Some(v) = props.pan {
        if v != 0.0 && format != TrackFormat::Mono {
            return Err(Error::invalid(
                "only a send of a Mono track or bus has a pan",
            ));
        }
        next.pan = v;
    }
    if let Some(pre) = props.pre {
        next.pre = pre;
    }
    if let Some(mute) = props.mute {
        next.mute = mute;
    }
    if let Some(why) = send_problem(&next) {
        return Err(Error::invalid(why));
    }
    *send = next;
    Ok(())
}

fn send_problem(s: &BusSend) -> Option<String> {
    if !vidcut_project::fader::FADER.contains(&s.level_db) {
        return Some(format!("send level {} dB outside -100..10 dB", s.level_db));
    }
    if !vidcut_project::fader::PAN.contains(&s.pan) {
        return Some(format!("send pan {} outside -100..100", s.pan));
    }
    None
}

pub fn sends_problem(buses: &[Bus], t: &Head) -> Option<String> {
    sends_problem_of(buses, &t.outputs, &t.sends, None)
}

fn sends_problem_of(
    buses: &[Bus],
    outputs: &[BusId],
    sends: &[BusSend],
    own: Option<usize>,
) -> Option<String> {
    let total = send_count(sends);
    if total > SENDS_MOST {
        return Some(format!("{total} sends, more than {SENDS_MOST}"));
    }
    let mut seen: Vec<BusId> = Vec::with_capacity(total);
    for s in sends {
        if s.buses.is_empty() {
            return Some("a send has no bus".into());
        }
        for &b in &s.buses {
            let Some(pos) = Bus::position(buses, b) else {
                return Some(format!("a send to no bus {b}"));
            };
            if Some(pos) == own {
                return Some(format!("{b} sends to itself"));
            }
            if outputs.contains(&b) {
                return Some(format!("{b} is an output and a send"));
            }
            if seen.contains(&b) {
                return Some(format!("two sends to {b}"));
            }
            seen.push(b);
        }
        if let Some(why) = send_problem(s) {
            return Some(why);
        }
    }
    None
}

fn audio_track_index(p: &Project, sheet_id: &SheetId, track: TrackId) -> Result<(usize, String)> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "a track of a compound clip goes to the track that holds the clip",
        ));
    }
    let tracks = p.tracks(sheet_id);
    let ti = tracks
        .index_of(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    let t = tracks.at(ti);
    let place = t.place();
    if t.kind != TrackKind::Audio {
        return Err(Error::invalid(format!(
            "{place} is a video track: it has no sound"
        )));
    }
    Ok((ti, place))
}

pub fn set_outputs(
    p: &mut Project,
    sheet_id: &SheetId,
    track: TrackId,
    outputs: &[BusId],
) -> Result<()> {
    let buses = p.buses().into_owned();
    let (ti, place) = audio_track_index(p, sheet_id, track)?;
    let t = p.tracks_mut(sheet_id).head_mut(ti);
    if let Some(why) = outputs_problem(&buses, outputs, None) {
        return Err(Error::invalid(format!("{place}: {why}")));
    }
    if let Some(&target) = outputs
        .iter()
        .find(|&&target| t.sends.iter().any(|s| s.targets(target)))
    {
        return Err(Error::invalid(format!(
            "{place} sends to {target}: it cannot also output to it"
        )));
    }
    t.outputs = outputs.to_vec();
    Ok(())
}

fn index_in(buses: &[Bus], id: BusId) -> Result<usize> {
    Bus::position(buses, id).ok_or_else(|| Error::not_found(format!("no bus {id}")))
}

fn checked_name(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::invalid("a bus needs a name")),
        n => Ok(n.to_string()),
    }
}

pub(crate) fn outputs_problem(
    buses: &[Bus],
    outputs: &[BusId],
    own: Option<usize>,
) -> Option<String> {
    if outputs.len() > OUTPUTS_MOST {
        return Some(format!(
            "{} outputs, more than {OUTPUTS_MOST}",
            outputs.len()
        ));
    }
    for (k, &o) in outputs.iter().enumerate() {
        let Some(i) = Bus::position(buses, o) else {
            return Some(format!("no bus {o}"));
        };
        if Some(i) == own {
            return Some(format!("{o} outputs to itself"));
        }
        if outputs[..k].contains(&o) {
            return Some(format!("{o} is an output twice"));
        }
    }
    None
}

pub(crate) fn monitor_problem(
    buses: &[Bus],
    tracks: &Tracks,
    monitor: Option<&BusOrTrack>,
) -> Option<String> {
    match monitor? {
        BusOrTrack::Bus(n) if *n == FIRST_BUS => {
            Some(format!("the monitor {FIRST_BUS} is left out"))
        }
        BusOrTrack::Bus(n) if Bus::position(buses, *n).is_none() => {
            Some(format!("no monitor source {n}"))
        }
        BusOrTrack::Bus(_) => None,
        BusOrTrack::Track(id) => match tracks.by_id(*id) {
            Some(t) if t.kind == TrackKind::Audio && t.monitor => None,
            Some(t) => Some(format!("no monitor source {}", t.place())),
            None => Some("the monitor is a track that is gone".into()),
        },
    }
}

pub fn problem(buses: &[Bus]) -> Option<String> {
    if buses.is_empty() {
        return Some("a timeline has one bus at least".into());
    }
    if buses.len() > BUSES_MOST {
        return Some(format!("{} buses, more than {BUSES_MOST}", buses.len()));
    }
    let channels: usize = buses.iter().map(|b| b.format.channels()).sum();
    if channels > BUS_CHANNELS_MOST {
        return Some(format!(
            "the buses have {channels} channels, more than {BUS_CHANNELS_MOST}"
        ));
    }
    if buses[0].id != FIRST_BUS {
        return Some(format!("the first bus is {FIRST_BUS}"));
    }
    for (i, b) in buses.iter().enumerate() {
        let id = b.id;
        if buses[..i].iter().any(|a| a.id == id) {
            return Some(format!("two buses are {id}"));
        }
        if b.name.trim().is_empty() {
            return Some(format!("bus {id} has no name"));
        }
        if matches!(b.format, TrackFormat::Adaptive(_)) {
            return Some(format!("bus {id} cannot be {}", b.format));
        }
        if !vidcut_project::fader::FADER.contains(&b.volume_db) {
            return Some(format!(
                "bus {id} volume {} dB outside -100..10 dB",
                b.volume_db
            ));
        }
        if !vidcut_project::fader::PAN.contains(&b.pan) {
            return Some(format!("bus {id} pan {} outside -100..100", b.pan));
        }
        if let Some(why) = outputs_problem(buses, &b.outputs, Some(i)) {
            return Some(format!("bus {id}: {why}"));
        }
        if let Some(why) = sends_problem_of(buses, &b.outputs, &b.sends, Some(i)) {
            return Some(format!("bus {id}: {why}"));
        }
        if let Some(why) = vidcut_project::lookup::inserts::strip_problem(&b.inserts) {
            return Some(format!("bus {id}: {why}"));
        }
        if let Some(why) = b
            .dynamics
            .as_ref()
            .and_then(vidcut_project::dynamics::bus_problem)
        {
            return Some(format!("bus {id}: {why}"));
        }
        if let Some(c) = b.color.as_deref()
            && let Err(e) = super::check_track_color(c)
        {
            return Some(format!("bus {id}: {}", e.message));
        }
        if let Some(src) = (b.dynamics.as_ref()).and_then(|d| d.sidechain.source?.bus()) {
            if src == id {
                return Some(format!("{id} can't be the sidechain source of itself"));
            }
            if Bus::position(buses, src).is_none() {
                return Some(format!("no bus {src} for the sidechain of {id}"));
            }
        }
    }
    order(buses)
        .is_none()
        .then(|| "the buses output to each other in a loop".into())
}

#[cfg(test)]
mod tests {
    use super::{BusProps, add, remove, set};
    use vidcut_project::lookup;
    use vidcut_project::model::{BusOrTrack, FIRST_BUS, Project, Settings};
    use vidcut_project::sound_sets::{ExpanderSet, SidechainSet, TrackDynamicsSet};

    fn sidechain_props(source: BusOrTrack) -> BusProps {
        BusProps {
            dynamics: Some(Some(Box::new(TrackDynamicsSet {
                sidechain: Some(SidechainSet {
                    on: Some(true),
                    source: None,
                }),
                ..Default::default()
            }))),
            sidechain_source: Some(Some(source)),
            ..Default::default()
        }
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
    fn bus_set_refuses_expander_on() {
        let mut p = project();
        let props = BusProps {
            dynamics: Some(Some(Box::new(TrackDynamicsSet {
                expander: Some(ExpanderSet {
                    on: Some(true),
                    ..Default::default()
                }),
                ..Default::default()
            }))),
            ..Default::default()
        };
        let p_sheet = &p.open_sheet();
        assert!(set(&mut p, p_sheet, FIRST_BUS, &props, &[]).is_err());
    }

    #[test]
    fn bus_sidechain_accepts_track_and_other_bus_but_refuses_self() {
        let mut p = project();
        let b2 = add(&mut p, None, Some("Sub"), None).unwrap();
        let slot =
            vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
                .unwrap();
        let a1 = p.tracks(&p.open_sheet()).id_of_slot(slot).unwrap();
        let p_sheet = &p.open_sheet();
        assert!(set(&mut p, p_sheet, FIRST_BUS, &sidechain_props(a1.into()), &[]).is_ok());
        let p_sheet = &p.open_sheet();
        assert!(set(&mut p, p_sheet, FIRST_BUS, &sidechain_props(b2.into()), &[]).is_ok());
        let p_sheet = &p.open_sheet();
        assert!(
            set(
                &mut p,
                p_sheet,
                FIRST_BUS,
                &sidechain_props(FIRST_BUS.into()),
                &[],
            )
            .is_err()
        );
    }

    #[test]
    fn bus_sidechain_cycle_with_outputs_is_refused() {
        let mut p = project();
        let b2 = add(&mut p, None, Some("Sub"), None).unwrap();
        let route = BusProps {
            outputs: Some(vec![FIRST_BUS]),
            ..Default::default()
        };
        let p_sheet = &p.open_sheet();
        set(&mut p, p_sheet, b2, &route, &[]).unwrap();
        let p_sheet = &p.open_sheet();
        assert!(set(&mut p, p_sheet, b2, &sidechain_props(FIRST_BUS.into()), &[]).is_err());
    }

    #[test]
    fn removing_source_bus_clears_dependent_bus_sidechain() {
        let mut p = project();
        let b2 = add(&mut p, None, Some("Sub"), None).unwrap();
        let p_sheet = &p.open_sheet();
        set(&mut p, p_sheet, FIRST_BUS, &sidechain_props(b2.into()), &[]).unwrap();
        let p_sheet = &p.open_sheet();
        remove(&mut p, p_sheet, b2).unwrap();
        let sc = p.bus(FIRST_BUS).unwrap().dynamics.unwrap().sidechain;
        assert!(!sc.on);
        assert_eq!(sc.source, None);
    }

    #[test]
    fn bus_color_sets_clears_and_refuses_unknown_color() {
        let mut p = project();
        let b2 = add(&mut p, None, Some("Music"), Some("teal")).unwrap();
        let rows = lookup::buses::list(&p, &p.open_sheet());
        assert!(rows[0].get("color").is_none());
        assert_eq!(rows[1]["color"], "teal");
        let p_sheet = &p.open_sheet();
        set(
            &mut p,
            p_sheet,
            b2,
            &BusProps {
                color: Some(Some("purple".into())),
                ..Default::default()
            },
            &[],
        )
        .unwrap();
        assert_eq!(p.bus(b2).unwrap().color.as_deref(), Some("purple"));
        let p_sheet = &p.open_sheet();
        set(
            &mut p,
            p_sheet,
            b2,
            &BusProps {
                color: Some(None),
                ..Default::default()
            },
            &[],
        )
        .unwrap();
        assert_eq!(p.bus(b2).unwrap().color, None);
        assert!(
            lookup::buses::list(&p, &p.open_sheet())[1]
                .get("color")
                .is_none()
        );
        let p_sheet = &p.open_sheet();
        let err = set(
            &mut p,
            p_sheet,
            b2,
            &BusProps {
                color: Some(Some("neon".into())),
                ..Default::default()
            },
            &[],
        )
        .unwrap_err();
        assert!(err.to_string().contains("orange"));
    }

    #[test]
    fn bus_problem_refuses_invalid_color() {
        let mut bus = super::Bus::first();
        bus.color = Some("chartreuse".into());
        let why = super::problem(&[bus]).unwrap();
        assert!(why.contains("bus B1:"));
    }
}
