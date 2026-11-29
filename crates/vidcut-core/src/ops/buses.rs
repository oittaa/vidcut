use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::{
    BUS_CHANNELS_MOST, BUSES_MOST, Bus, OUTPUTS_MOST, Project, TrackFormat, TrackKind,
};

pub fn list(p: &Project) -> Value {
    let buses = p.buses();
    let rows: Vec<Value> = (buses.iter().enumerate())
        .map(|(i, b)| {
            let id = Bus::id(i);
            let tracks: Vec<&str> = match p.compound_path.is_empty() {
                true => (p.tracks.iter())
                    .filter(|t| t.kind == TrackKind::Audio && t.outputs.contains(&id))
                    .map(|t| t.id.as_str())
                    .collect(),
                false => Vec::new(),
            };
            json!({
                "id": id, "name": b.name, "format": b.format,
                "channels": b.format.channels(), "volume_db": b.volume_db,
                "muted": b.muted, "outputs": b.outputs, "tracks": tracks,
            })
        })
        .collect();
    json!(rows)
}

pub fn add(p: &mut Project, format: Option<TrackFormat>, name: Option<&str>) -> Result<String> {
    let name = name.map(checked_name).transpose()?;
    let mut buses = p.buses().into_owned();
    buses.push(new_bus(&buses, format, name));
    if let Some(why) = problem(&buses) {
        return Err(Error::invalid(why));
    }
    let id = Bus::id(buses.len() - 1);
    *p.buses_mut()? = buses;
    Ok(id)
}

pub fn next_name(names: &[&str]) -> String {
    let mut number = names.len() + 1;
    while names.contains(&format!("Bus {number}").as_str()) {
        number += 1;
    }
    format!("Bus {number}")
}

fn new_bus(buses: &[Bus], format: Option<TrackFormat>, name: Option<String>) -> Bus {
    let names: Vec<&str> = buses.iter().map(|b| b.name.as_str()).collect();
    let mut bus = Bus::new(0, format.unwrap_or(TrackFormat::Stereo));
    bus.name = name.unwrap_or_else(|| next_name(&names));
    bus
}

pub fn format(p: &mut Project, rows: &[crate::request::BusRow]) -> Result<()> {
    let old = p.buses().into_owned();
    let mut kept = Vec::new();
    for r in rows {
        if let Some(id) = &r.bus {
            kept.push(index_in(&old, id)?);
        }
    }
    if kept.first() != Some(&0) {
        return Err(Error::invalid("the first row keeps B1"));
    }
    let added = rows.iter().skip_while(|r| r.bus.is_some());
    if !kept.windows(2).all(|w| w[0] < w[1]) || added.clone().any(|r| r.bus.is_some()) {
        return Err(Error::invalid(
            "the kept buses come first, in their order, and the new buses after them",
        ));
    }
    let mut to = vec![None; old.len()];
    for (new, &k) in kept.iter().enumerate() {
        to[k] = Some(new);
    }
    let moved = |outputs: &[String]| -> Vec<String> {
        (outputs.iter())
            .filter_map(|o| to.get(Bus::index(o)?).copied().flatten().map(Bus::id))
            .collect()
    };
    let mut buses = Vec::new();
    for (r, &k) in rows.iter().zip(&kept) {
        let mut b = old[k].clone();
        if let Some(n) = &r.name {
            b.name = checked_name(n)?;
        }
        if let Some(f) = r.format {
            b.format = f;
        }
        b.outputs = moved(&b.outputs);
        buses.push(b);
    }
    for r in added {
        let name = r.name.as_deref().map(checked_name).transpose()?;
        buses.push(new_bus(&buses, r.format, name));
    }
    if let Some(why) = problem(&buses) {
        return Err(Error::invalid(why));
    }
    *p.buses_mut()? = buses;
    for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Audio) {
        t.outputs = moved(&t.outputs);
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BusProps {
    pub name: Option<String>,
    pub format: Option<TrackFormat>,
    pub volume_db: Option<f64>,
    pub muted: Option<bool>,
    pub outputs: Option<Vec<String>>,
}

pub fn set(p: &mut Project, id: &str, props: &BusProps) -> Result<()> {
    if let Some(v) = props.volume_db
        && !crate::validate::FADER.contains(&v)
    {
        return Err(Error::invalid(format!("volume {v} dB outside -100..10 dB")));
    }
    let name = props.name.as_deref().map(checked_name).transpose()?;
    let mut buses = p.buses().into_owned();
    let i = index_in(&buses, id)?;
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
    if let Some(o) = &props.outputs {
        b.outputs = o.clone();
    }
    if let Some(why) = problem(&buses) {
        return Err(Error::invalid(why));
    }
    *p.buses_mut()? = buses;
    Ok(())
}

pub fn remove(p: &mut Project, id: &str) -> Result<()> {
    let buses = p.buses_mut()?;
    let gone = index_in(buses, id)?;
    if gone == 0 {
        return Err(Error::invalid(format!("{id} cannot be removed")));
    }
    buses.remove(gone);
    for b in buses.iter_mut() {
        b.outputs = renumbered(&b.outputs, gone);
    }
    for t in p.tracks.iter_mut().filter(|t| t.kind == TrackKind::Audio) {
        t.outputs = renumbered(&t.outputs, gone);
    }
    Ok(())
}

pub fn set_outputs(p: &mut Project, track: &str, outputs: &[String]) -> Result<()> {
    if !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "a track of a compound clip goes to the track that holds the clip",
        ));
    }
    let buses = p.buses();
    if let Some(why) = outputs_problem(&buses, outputs, None) {
        return Err(Error::invalid(format!("{track}: {why}")));
    }
    let t = p
        .track_mut(track)
        .ok_or_else(|| Error::not_found(format!("no track {track}")))?;
    if t.kind != TrackKind::Audio {
        return Err(Error::invalid(format!(
            "{track} is a video track: it has no sound"
        )));
    }
    t.outputs = outputs.to_vec();
    Ok(())
}

fn index_in(buses: &[Bus], id: &str) -> Result<usize> {
    Bus::index(id)
        .filter(|&i| i < buses.len())
        .ok_or_else(|| Error::not_found(format!("no bus {id}")))
}

fn checked_name(name: &str) -> Result<String> {
    match name.trim() {
        "" => Err(Error::invalid("a bus needs a name")),
        n => Ok(n.to_string()),
    }
}

fn renumbered(outputs: &[String], gone: usize) -> Vec<String> {
    (outputs.iter())
        .filter_map(|o| match Bus::index(o)? {
            k if k < gone => Some(o.clone()),
            k if k == gone => None,
            k => Some(Bus::id(k - 1)),
        })
        .collect()
}

pub fn outputs_problem(buses: &[Bus], outputs: &[String], own: Option<usize>) -> Option<String> {
    if outputs.len() > OUTPUTS_MOST {
        return Some(format!(
            "{} outputs, more than {OUTPUTS_MOST}",
            outputs.len()
        ));
    }
    for (k, o) in outputs.iter().enumerate() {
        let Some(i) = Bus::index(o).filter(|&i| i < buses.len()) else {
            return Some(format!("no bus {o}"));
        };
        if Some(i) == own {
            return Some(format!("{o} outputs to itself"));
        }
        if outputs[..k].contains(o) {
            return Some(format!("{o} is an output twice"));
        }
    }
    None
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
    for (i, b) in buses.iter().enumerate() {
        let id = Bus::id(i);
        if b.name.trim().is_empty() {
            return Some(format!("bus {id} has no name"));
        }
        if matches!(b.format, TrackFormat::Adaptive(_)) {
            return Some(format!("bus {id} cannot be {}", b.format));
        }
        if !crate::validate::FADER.contains(&b.volume_db) {
            return Some(format!(
                "bus {id} volume {} dB outside -100..10 dB",
                b.volume_db
            ));
        }
        if let Some(why) = outputs_problem(buses, &b.outputs, Some(i)) {
            return Some(format!("bus {id}: {why}"));
        }
    }
    order(buses)
        .is_none()
        .then(|| "the buses output to each other in a loop".into())
}

pub fn order(buses: &[Bus]) -> Option<Vec<usize>> {
    let targets: Vec<Vec<usize>> = (buses.iter())
        .map(|b| b.outputs.iter().filter_map(|o| Bus::index(o)).collect())
        .collect();
    crate::render::bus_order(&targets)
}
