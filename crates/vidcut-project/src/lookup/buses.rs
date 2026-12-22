use crate::model::{Bus, BusSend, Project, SheetId, TrackKind};

pub fn send_count(sends: &[BusSend]) -> usize {
    sends.iter().map(|s| s.buses.len()).sum()
}

pub fn order(buses: &[Bus]) -> Option<Vec<usize>> {
    let mut targets: Vec<Vec<usize>> = (buses.iter())
        .map(|b| {
            let mut list: Vec<usize> = b
                .outputs
                .iter()
                .chain(b.sends.iter().flat_map(|s| s.buses.iter()))
                .filter_map(|&o| Bus::position(buses, o))
                .collect();
            list.sort_unstable();
            list.dedup();
            list
        })
        .collect();
    for (k, b) in buses.iter().enumerate() {
        if let Some(src) = b
            .dynamics
            .as_ref()
            .and_then(|d| d.sidechain.source?.bus())
            .and_then(|s| Bus::position(buses, s))
            && src != k
            && !targets[src].contains(&k)
        {
            targets[src].push(k);
        }
    }
    crate::model::bus_order(&targets)
}

pub fn vca_member_count(p: &Project, sheet_id: &SheetId, id: crate::model::VcaId) -> usize {
    let tracks = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| t.has_sound() && t.vca == Some(id))
        .count();
    let buses = p.buses().iter().filter(|b| b.vca == Some(id)).count();
    let vcas = p.vcas().iter().filter(|v| v.vca == Some(id)).count();
    tracks + buses + vcas
}

pub fn current_vca(
    p: &Project,
    sheet_id: &SheetId,
    strip: crate::model::Strip,
) -> Option<crate::model::VcaId> {
    match strip {
        crate::model::Strip::Track(id) => p.tracks(sheet_id).by_id(id).and_then(|t| t.vca),
        crate::model::Strip::Bus(id) => p.bus(id).and_then(|b| b.vca),
        crate::model::Strip::Vca(id) => p.vca(id).and_then(|v| v.vca),
    }
}

pub fn bus_in_use(p: &Project, sheet_id: &SheetId, bus: crate::model::BusId) -> bool {
    if p.timeline().and_then(|t| t.monitor?.bus()) == Some(bus) {
        return true;
    }
    if p.compound_path.is_empty()
        && p.tracks(sheet_id)
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .any(|t| {
                t.outputs.contains(&bus)
                    || t.sends.iter().any(|s| s.targets(bus))
                    || t.dynamics.as_ref().and_then(|d| d.sidechain.source?.bus()) == Some(bus)
            })
    {
        return true;
    }
    p.buses().iter().any(|b| {
        b.id != bus
            && (b.outputs.contains(&bus)
                || b.sends.iter().any(|s| s.targets(bus))
                || b.dynamics.as_ref().and_then(|d| d.sidechain.source?.bus()) == Some(bus))
    })
}

pub fn can_assign_vca_strip(
    p: &Project,
    strip: &crate::model::Strip,
    target: Option<crate::model::VcaId>,
) -> bool {
    let Some(target_id) = target else {
        return true;
    };
    let Some(strip_id) = strip.vca() else {
        return true;
    };
    if strip_id == target_id {
        return false;
    }
    let mut cur = p.vca(target_id).and_then(|v| v.vca);
    for _ in 0..=crate::model::VCAS_MOST {
        let Some(id) = cur else {
            return true;
        };
        if id == strip_id {
            return false;
        }
        cur = p.vca(id).and_then(|v| v.vca);
    }
    false
}

pub fn vca_assign_targets(
    p: &Project,
    sheet_id: &SheetId,
    clicked: &crate::model::Strip,
    selected: &[crate::model::Strip],
    target: Option<crate::model::VcaId>,
    alt: bool,
    ctrl_alt: bool,
) -> Vec<crate::model::Strip> {
    let mut candidates: Vec<crate::model::Strip> = if ctrl_alt {
        let mut all: Vec<crate::model::Strip> = p
            .tracks(sheet_id)
            .iter()
            .filter(|t| t.has_sound())
            .map(|t| crate::model::Strip::Track(t.id))
            .collect();
        all.extend(p.buses().iter().map(|b| crate::model::Strip::Bus(b.id)));
        if clicked.vca().is_some() && !all.contains(clicked) {
            all.push(*clicked);
        }
        all
    } else if alt {
        if selected.is_empty() {
            vec![*clicked]
        } else {
            selected.to_vec()
        }
    } else {
        vec![*clicked]
    };
    candidates.retain(|id| current_vca(p, sheet_id, *id) != target);
    let mut sim = p.clone();
    let mut out = Vec::new();
    for id in candidates {
        if !can_assign_vca_strip(&sim, &id, target) {
            continue;
        }
        if let Some(vca_id) = id.vca()
            && let Some(tl) = sim.timeline_mut()
            && let Some(v) = tl.vcas.iter_mut().find(|v| v.id == vca_id)
        {
            v.vca = target;
        }
        out.push(id);
    }
    out
}
