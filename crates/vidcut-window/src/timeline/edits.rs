use std::collections::{HashMap, HashSet};
use vidcut_project::model::SheetId;

use serde_json::{Value, json};
use vidcut_commands::Request;
use vidcut_project::model::{ClipId, Project, TrackId, TrackKind};

use crate::bridge;
use crate::workspace;

use super::{EditSel, Side, audio_edge, audio_edit_at, ripples};
use vidcut_project::model::Edge;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Ripple {
    #[default]
    Setting,
    Off,
    Across,
}

impl Ripple {
    pub(super) fn rippling(self, p: &Project, sheet_id: &SheetId, clip: ClipId) -> bool {
        match self {
            Self::Setting => p.settings.ripple_on && ripples(p, sheet_id, clip),
            Self::Off => false,
            Self::Across => true,
        }
    }

    pub(super) fn param(self, params: &mut Value) {
        match self {
            Self::Setting => {}
            Self::Off => params["ripple"] = json!(false),
            Self::Across => params["across"] = json!(true),
        }
    }
}

fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Tail => "tail",
        Edge::Head => "head",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cut {
    Roll(ClipId),
    Audio(ClipId),
    AudioHead(ClipId),
    Tail(ClipId),
    Head(ClipId),
    GapTail(ClipId),
    GapHead(ClipId),
}

impl Cut {
    pub(super) fn of(p: &Project, sheet_id: &SheetId, e: &EditSel) -> Option<Self> {
        let t = p.tracks(sheet_id).by_id(e.track)?;
        if e.side == Side::Audio {
            return audio_edit_at(p, sheet_id, t, e.at).map(|(id, edge)| match edge {
                Edge::Tail => Self::Audio(id),
                Edge::Head => Self::AudioHead(id),
            });
        }
        let out = t.clips.ending(e.at);
        let inc = t.clips.starting(e.at);
        Some(match (e.side, out, inc) {
            (Side::Both, Some(o), Some(_)) => Self::Roll(o.id),
            (Side::Both, Some(o), None) => Self::GapTail(o.id),
            (Side::Both, None, Some(i)) => Self::GapHead(i.id),
            (Side::Out, Some(o), _) => Self::Tail(o.id),
            (Side::In, _, Some(i)) => Self::Head(i.id),
            _ => return None,
        })
    }

    pub(super) fn clip(&self) -> ClipId {
        match *self {
            Self::Roll(id)
            | Self::Audio(id)
            | Self::AudioHead(id)
            | Self::Tail(id)
            | Self::Head(id)
            | Self::GapTail(id)
            | Self::GapHead(id) => id,
        }
    }

    pub(super) fn rolls(&self) -> bool {
        !matches!(self, Self::Tail(_) | Self::Head(_))
    }

    fn by_gap(&self) -> bool {
        matches!(self, Self::GapTail(_) | Self::GapHead(_))
    }

    fn as_trim(&self, ripple: Ripple) -> Option<Self> {
        match self {
            Self::GapTail(id) if ripple == Ripple::Setting => Some(Self::Tail(*id)),
            Self::GapHead(id) if ripple == Ripple::Setting => Some(Self::Head(*id)),
            _ => None,
        }
    }

    fn edge(&self) -> Option<Edge> {
        match self {
            Self::Tail(_) => Some(Edge::Tail),
            Self::Head(_) => Some(Edge::Head),
            _ => None,
        }
    }

    pub(super) fn command(&self, by: i64, ripple: Ripple) -> Value {
        if let Some(c) = self.as_trim(ripple) {
            return c.command(by, ripple);
        }
        let (method, edge) = match self {
            Self::Roll(_) => ("edit.roll", "tail"),
            Self::Audio(_) => ("edit.audio_roll", "tail"),
            Self::AudioHead(_) => ("edit.audio_roll", "head"),
            Self::GapTail(_) => ("edit.roll", "tail"),
            Self::GapHead(_) => ("edit.roll", "head"),
            Self::Tail(_) => ("edit.trim", "tail"),
            Self::Head(_) => ("edit.trim", "head"),
        };
        let mut params = json!({ "clip": self.clip(), "edge": edge, "by": by });
        if !self.rolls() {
            ripple.param(&mut params);
        }
        json!({ "method": method, "params": params })
    }

    pub(super) fn at(&self, p: &Project, sheet_id: &SheetId) -> Option<i64> {
        let c = p.clip(sheet_id, self.clip())?;
        Some(match self {
            Self::Audio(id) => audio_edge(p, sheet_id, *id, Edge::Tail)?,
            Self::AudioHead(id) => audio_edge(p, sheet_id, *id, Edge::Head)?,
            Self::Head(_) | Self::GapHead(..) => c.start,
            Self::Roll(_) | Self::Tail(_) | Self::GapTail(..) => c.end(),
        })
    }

    fn ripples(&self, p: &Project, sheet_id: &SheetId, ripple: Ripple) -> bool {
        match self.as_trim(ripple) {
            Some(c) => c.ripples(p, sheet_id, ripple),
            None => !self.rolls() && ripple.rippling(p, sheet_id, self.clip()),
        }
    }
}

pub(super) type Trim = (EditSel, Cut, i64);

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Plan {
    cuts: Vec<(EditSel, Cut, i64)>,
}

impl Plan {
    pub(super) fn new(
        p: &Project,
        sheet_id: &SheetId,
        edits: &[EditSel],
        lead: EditSel,
        alone: bool,
    ) -> vidcut_base::Result<Self> {
        let resolved = |e: &EditSel| {
            Cut::of(p, sheet_id, e)
                .ok_or_else(|| vidcut_base::Error::not_found("no clip at the edit"))
        };
        let first = resolved(&lead)?;
        let mut cuts = Vec::new();
        let mut tied: HashSet<ClipId> = HashSet::new();
        for e in edits {
            let c = resolved(e)?;
            if c.rolls() != first.rolls() && !c.by_gap() && !first.by_gap() {
                return Err(vidcut_base::Error::usage(
                    "a roll and a trim cannot move together",
                ));
            }
            if !alone {
                if tied.contains(&c.clip()) {
                    continue;
                }
                tied.extend(p.tied(sheet_id, c.clip()));
            }
            let facing = matches!(
                (&first, &c),
                (Cut::Tail(_), Cut::Head(_)) | (Cut::Head(_), Cut::Tail(_))
            );
            cuts.push((*e, c, if facing { -1 } else { 1 }));
        }
        cuts.sort_by_key(|(e, ..)| {
            let t = p.tracks(sheet_id).by_id(e.track);
            (
                t.is_some_and(|t| t.kind == TrackKind::Audio),
                t.map_or(usize::MAX, |t| t.number()),
                e.at,
            )
        });
        Ok(Self { cuts })
    }

    pub(super) fn each(&self, by: i64) -> Vec<Trim> {
        self.cuts
            .iter()
            .map(|(e, c, sign)| (*e, c.clone(), sign * by))
            .collect()
    }

    pub(super) fn shared(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        by: i64,
        ripple: Ripple,
    ) -> Vec<Trim> {
        let rippling: Vec<bool> = self
            .cuts
            .iter()
            .map(|(_, c, _)| c.ripples(p, sheet_id, ripple))
            .collect();
        let across = ripple == Ripple::Across;
        let moving = || (self.cuts.iter().zip(&rippling)).filter(|(_, r)| **r);
        let mut frames: Vec<i64> = moving().map(|((e, ..), _)| e.at).collect();
        frames.sort_unstable();
        frames.dedup();
        let mut mates: HashMap<TrackId, (i64, i64)> = HashMap::new();
        for ((e, ..), _) in moving() {
            mates.entry(e.track).or_default().0 += 1;
        }
        self.cuts
            .iter()
            .zip(&rippling)
            .map(|((e, c, sign), ripples)| {
                if !ripples {
                    return (*e, c.clone(), sign * by);
                }
                let (n, k) = if across {
                    let k = frames.partition_point(|&f| f < e.at);
                    (frames.len() as i64, k as i64)
                } else {
                    let (n, before) = mates.get_mut(&e.track).expect("counted above");
                    *before += 1;
                    (*n, *before - 1)
                };
                let extra = i64::from(k < (by % n).abs()) * by.signum();
                (*e, c.clone(), sign * (by / n + extra))
            })
            .collect()
    }

    pub(super) fn clips(&self, p: &Project, sheet_id: &SheetId) -> Vec<ClipId> {
        self.cuts
            .iter()
            .flat_map(|(_, c, _)| match c {
                Cut::Tail(id) | Cut::Head(id) | Cut::GapTail(id) | Cut::GapHead(id) => {
                    vec![*id]
                }
                Cut::Roll(id) => {
                    let incoming = p.find_clip(sheet_id, *id).and_then(|(ti, ci)| {
                        let clips = p.tracks(sheet_id).at(ti).clips;
                        let next = clips.starting(clips.at(ci).end());
                        next.map(|x| x.id)
                    });
                    std::iter::once(*id).chain(incoming).collect()
                }
                Cut::Audio(_) | Cut::AudioHead(_) => Vec::new(),
            })
            .collect()
    }
}

pub(super) fn applied(
    p: &Project,
    trims: &[Trim],
    alone: bool,
    ripple: Ripple,
) -> vidcut_base::Result<Project> {
    let mut q = p.clone();
    apply_all(&mut q, trims, alone, ripple)?;
    Ok(q)
}

fn frames(trims: &[Trim], ripple: Ripple) -> Option<Vec<Vec<&Trim>>> {
    if ripple != Ripple::Across || trims.iter().any(|(_, c, _)| c.rolls()) {
        return None;
    }
    let mut sorted: Vec<&Trim> = trims.iter().filter(|(.., by)| *by != 0).collect();
    sorted.sort_by_key(|(e, ..)| std::cmp::Reverse(e.at));
    let mut out: Vec<Vec<&Trim>> = Vec::new();
    for t in sorted {
        match out.last_mut() {
            Some(g) if g[0].0.at == t.0.at => g.push(t),
            _ => out.push(vec![t]),
        }
    }
    Some(out)
}

fn edges(group: &[&Trim]) -> Vec<(ClipId, Edge)> {
    group
        .iter()
        .filter_map(|(_, c, _)| Some((c.clip(), c.edge()?)))
        .collect()
}

pub(super) fn apply_all(
    p: &mut Project,
    trims: &[Trim],
    alone: bool,
    ripple: Ripple,
) -> vidcut_base::Result<()> {
    let command = |mut c: Value| {
        let method = c["method"].as_str().unwrap_or_default().to_string();
        let mut req = Request::from_parts(&method, Some(c["params"].take()))?;
        if alone {
            workspace::alone(&mut req);
        }
        Ok::<_, vidcut_base::Error>(req)
    };
    let commands = commands(trims, ripple).into_iter().map(command);
    bridge::ask().preview(p, &commands.collect::<Result<Vec<_>, _>>()?)
}

fn commands(trims: &[Trim], ripple: Ripple) -> Vec<Value> {
    match frames(trims, ripple) {
        Some(groups) => groups
            .iter()
            .map(|g| {
                let (_, c, by) = g[0];
                let mut command = c.command(*by, ripple);
                let with: Vec<Value> = edges(&g[1..])
                    .into_iter()
                    .map(|(clip, edge)| json!({ "clip": clip, "edge": edge_name(edge) }))
                    .collect();
                if !with.is_empty() {
                    command["params"]["with"] = json!(with);
                }
                command
            })
            .collect(),
        None => trims
            .iter()
            .filter(|(.., by)| *by != 0)
            .map(|(_, c, by)| c.command(*by, ripple))
            .collect(),
    }
}

pub(super) fn request(trims: &[Trim], ripple: Ripple) -> Option<Value> {
    let commands = commands(trims, ripple);
    let edits = trims.iter().filter(|(.., by)| *by != 0).count();
    match commands.len() {
        0 => None,
        1 => commands.into_iter().next(),
        _ => Some(json!({
            "method": "apply",
            "params": {
                "commands": commands,
                "label": format!("Trim {edits} edits"),
            },
        })),
    }
}

pub(crate) fn moved(trims: &[Trim], q: &Project, sheet_id: &SheetId) -> Vec<(EditSel, EditSel)> {
    trims
        .iter()
        .map(|(e, c, _)| {
            let at = c.at(q, sheet_id).unwrap_or(e.at);
            (*e, EditSel { at, ..*e })
        })
        .collect()
}
