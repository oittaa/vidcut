use serde_json::{Value, json};
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_project::fader::FADER;
use vidcut_project::model::{
    Bus, Project, Strip, StripId, TrackKind, VCAS_MOST, Vca, VcaId, VcaLevel,
};

pub fn list(p: &Project, sheet_id: &SheetId) -> Value {
    let rows: Vec<Value> = (p.vcas().iter())
        .map(|v| {
            let mut row = json!({
                "id": v.id, "name": v.name(), "volume_db": v.volume_db,
                "muted": v.muted, "solo": v.solo, "vca": v.vca,
                "members": members(p, sheet_id, v.id),
            });
            if v.automation_armed {
                row["automation_armed"] = json!(true);
            }
            row
        })
        .collect();
    json!(rows)
}

pub(crate) fn members(p: &Project, sheet_id: &SheetId, id: VcaId) -> Vec<Strip> {
    let on = |vca: Option<VcaId>| vca == Some(id);
    let mut out: Vec<Strip> = (p.tracks(sheet_id).iter())
        .filter(|t| on(t.vca))
        .map(|t| Strip::Track(t.place()))
        .collect();
    out.extend(
        p.buses()
            .iter()
            .filter(|b| on(b.vca))
            .map(|b| Strip::Bus(b.id)),
    );
    out.extend(
        p.vcas()
            .iter()
            .filter(|v| on(v.vca))
            .map(|v| Strip::Vca(v.id)),
    );
    out
}

enum Member {
    Track(usize),
    Bus(usize),
    Vca(VcaId),
}

pub fn assign(
    p: &mut Project,
    sheet_id: &SheetId,
    strip: StripId,
    on: Option<VcaId>,
) -> Result<()> {
    let mut vcas = p.vcas_mut()?.clone();
    let mut buses = p.buses().into_owned();
    let member = match strip {
        StripId::Track(id) => {
            let tracks = p.tracks(sheet_id);
            let i = tracks
                .index_of(id)
                .ok_or_else(|| Error::not_found(format!("no track, bus or VCA {id}")))?;
            let t = tracks.at(i);
            if t.kind == TrackKind::Video {
                return Err(Error::invalid(format!(
                    "{} is a video track: it has no sound",
                    t.place()
                )));
            }
            Member::Track(i)
        }
        StripId::Bus(id) => Member::Bus(
            Bus::position(&buses, id)
                .ok_or_else(|| Error::not_found(format!("no track, bus or VCA {id}")))?,
        ),
        StripId::Vca(id) => {
            made(&mut vcas, id);
            Member::Vca(id)
        }
    };
    let (old, own) = match member {
        Member::Track(i) => (
            p.tracks(sheet_id).at(i).vca,
            p.tracks(sheet_id).at(i).volume_db,
        ),
        Member::Bus(i) => (buses[i].vca, buses[i].volume_db),
        Member::Vca(n) => {
            let at = made(&mut vcas, n);
            (vcas[at].vca, vcas[at].volume_db)
        }
    };
    if old == on {
        return Ok(());
    }
    let kept = match old {
        Some(_) => {
            let sum = own + VcaLevel::of(&vcas, old).volume_db;
            sum.clamp(*FADER.start(), *FADER.end())
        }
        None => own,
    };
    if let Some(n) = on {
        made(&mut vcas, n);
    }
    match member {
        Member::Track(_) => {}
        Member::Bus(i) => (buses[i].vca, buses[i].volume_db) = (on, kept),
        Member::Vca(n) => {
            let at = made(&mut vcas, n);
            (vcas[at].vca, vcas[at].volume_db) = (on, kept);
        }
    }
    if let Some(why) = problem(&vcas, &buses) {
        return Err(Error::invalid(why));
    }
    if let Member::Track(i) = member {
        let t = p.tracks_mut(sheet_id).head_mut(i);
        (t.vca, t.volume_db) = (on, kept);
    }
    if let Member::Bus(_) = member {
        *p.buses_mut()? = buses;
    }
    *p.vcas_mut()? = vcas;
    Ok(())
}

fn made(vcas: &mut Vec<Vca>, id: VcaId) -> usize {
    let at = vcas.partition_point(|v| v.id < id);
    if vcas.get(at).is_none_or(|v| v.id != id) {
        vcas.insert(at, Vca::new(id));
    }
    at
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct VcaProps {
    pub volume_db: Option<f64>,
    pub muted: Option<bool>,
    pub solo: Option<bool>,
    pub automation_armed: Option<bool>,
}

pub fn set(p: &mut Project, id: VcaId, props: &VcaProps) -> Result<()> {
    if let Some(v) = props.volume_db
        && !FADER.contains(&v)
    {
        return Err(Error::invalid(format!("volume {v} dB outside -100..10 dB")));
    }
    let vcas = p.vcas_mut()?;
    let v = Vca::position(vcas, id)
        .map(|i| &mut vcas[i])
        .ok_or_else(|| Error::not_found(format!("no VCA {id}: put a strip on it first")))?;
    if let Some(db) = props.volume_db {
        v.volume_db = db;
    }
    if let Some(m) = props.muted {
        v.muted = m;
    }
    if let Some(s) = props.solo {
        v.solo = s;
    }
    if let Some(armed) = props.automation_armed {
        v.automation_armed = armed;
    }
    Ok(())
}

pub(crate) fn problem(vcas: &[Vca], buses: &[Bus]) -> Option<String> {
    if vcas.len() > VCAS_MOST {
        return Some(format!("{} VCAs, more than {VCAS_MOST}", vcas.len()));
    }
    for (i, v) in vcas.iter().enumerate() {
        let id = v.id;
        if i > 0 && vcas[i - 1].id >= id {
            return Some(format!("{id} is out of the order of numbers"));
        }
        if !FADER.contains(&v.volume_db) {
            return Some(format!(
                "{id} volume {} dB outside -100..10 dB",
                v.volume_db
            ));
        }
        if !v.automation.pan.is_empty() {
            return Some(format!("{id} has pan automation"));
        }
        if let Some(why) = v.automation.problem() {
            return Some(format!("{id}: {why}"));
        }
        if let Some(on) = v.vca {
            if on == id {
                return Some(format!("{id} is on itself"));
            }
            if Vca::position(vcas, on).is_none() {
                return Some(format!("{id} is on {on}, which is not a VCA"));
            }
        }
        let mut next = v.vca;
        for _ in 0..vcas.len() {
            next = next
                .and_then(|n| Vca::position(vcas, n))
                .and_then(|k| vcas[k].vca);
        }
        if next.is_some() {
            return Some("the VCAs are on each other in a loop".into());
        }
    }
    for b in buses {
        if let Some(on) = b.vca
            && Vca::position(vcas, on).is_none()
        {
            return Some(format!("{} is on {on}, which is not a VCA", b.id));
        }
    }
    None
}
