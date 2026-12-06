use serde_json::{Value, json};
use vidcut_core::model::Project;
use vidcut_core::ops::{self, Edge};

use super::{EditSel, Side, audio_edge, audio_edit_at, ripples};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ripple {
    #[default]
    Setting,
    Off,
    Across,
}

impl Ripple {
    pub fn rippling(self, p: &Project, clip: &str) -> bool {
        match self {
            Self::Setting => p.settings.ripple_on && ripples(p, clip),
            Self::Off => false,
            Self::Across => true,
        }
    }

    pub fn param(self, params: &mut Value) {
        match self {
            Self::Setting => {}
            Self::Off => params["ripple"] = json!(false),
            Self::Across => params["across"] = json!(true),
        }
    }

    fn trim(self, p: &mut Project, id: &str, edge: Edge, by: i64) -> vidcut_core::Result<()> {
        match self {
            Self::Setting => ops::trim(p, id, edge, by, None),
            Self::Off => ops::trim(p, id, edge, by, Some(false)),
            Self::Across => ops::trim_across(p, &[(id.to_string(), edge)], shift(edge, by)),
        }
    }
}

fn shift(edge: Edge, by: i64) -> i64 {
    match edge {
        Edge::Tail => by,
        Edge::Head => -by,
    }
}

fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Tail => "tail",
        Edge::Head => "head",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cut {
    Roll(String),
    Audio(String),
    AudioHead(String),
    Tail(String),
    Head(String),
    GapTail(String),
    GapHead(String),
}

impl Cut {
    pub fn of(p: &Project, e: &EditSel) -> Option<Self> {
        let t = p.track(&e.track.id())?;
        if e.side == Side::Audio {
            return audio_edit_at(p, t, e.at).map(|(id, edge)| match edge {
                Edge::Tail => Self::Audio(id),
                Edge::Head => Self::AudioHead(id),
            });
        }
        let out = t.clips.iter().find(|c| c.end() == e.at);
        let inc = t.clips.iter().find(|c| c.start == e.at);
        Some(match (e.side, out, inc) {
            (Side::Both, Some(o), Some(_)) => Self::Roll(o.id.clone()),
            (Side::Both, Some(o), None) => Self::GapTail(o.id.clone()),
            (Side::Both, None, Some(i)) => Self::GapHead(i.id.clone()),
            (Side::Out, Some(o), _) => Self::Tail(o.id.clone()),
            (Side::In, _, Some(i)) => Self::Head(i.id.clone()),
            _ => return None,
        })
    }

    pub fn clip(&self) -> &str {
        match self {
            Self::Roll(id)
            | Self::Audio(id)
            | Self::AudioHead(id)
            | Self::Tail(id)
            | Self::Head(id)
            | Self::GapTail(id)
            | Self::GapHead(id) => id,
        }
    }

    pub fn rolls(&self) -> bool {
        !matches!(self, Self::Tail(_) | Self::Head(_))
    }

    fn by_gap(&self) -> bool {
        matches!(self, Self::GapTail(_) | Self::GapHead(_))
    }

    fn as_trim(&self, ripple: Ripple) -> Option<Self> {
        match self {
            Self::GapTail(id) if ripple == Ripple::Setting => Some(Self::Tail(id.clone())),
            Self::GapHead(id) if ripple == Ripple::Setting => Some(Self::Head(id.clone())),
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

    pub fn apply(
        &self,
        p: &mut Project,
        by: i64,
        alone: bool,
        ripple: Ripple,
    ) -> vidcut_core::Result<()> {
        if let Some(c) = self.as_trim(ripple) {
            return c.apply(p, by, alone, ripple);
        }
        let freed = match self {
            Self::Roll(id) => ops::linked::touching(p, id),
            Self::Tail(id) | Self::Head(id) | Self::GapTail(id) | Self::GapHead(id) => {
                vec![id.clone()]
            }
            Self::Audio(_) | Self::AudioHead(_) => Vec::new(),
        };
        ops::linked::apart(p, alone, &freed, |p| match self {
            Self::Roll(id) => ops::roll(p, id, Edge::Tail, by),
            Self::Audio(id) => ops::audio_roll(p, id, Edge::Tail, by),
            Self::AudioHead(id) => ops::audio_roll(p, id, Edge::Head, by),
            Self::Tail(id) => ripple.trim(p, id, Edge::Tail, by),
            Self::Head(id) => ripple.trim(p, id, Edge::Head, by),
            Self::GapTail(id) => ops::roll(p, id, Edge::Tail, by),
            Self::GapHead(id) => ops::roll(p, id, Edge::Head, by),
        })
    }

    pub fn command(&self, by: i64, ripple: Ripple) -> Value {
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

    pub fn at(&self, p: &Project) -> Option<i64> {
        let c = p.clip(self.clip())?;
        Some(match self {
            Self::Audio(id) => audio_edge(p, id, Edge::Tail)?,
            Self::AudioHead(id) => audio_edge(p, id, Edge::Head)?,
            Self::Head(_) | Self::GapHead(..) => c.start,
            Self::Roll(_) | Self::Tail(_) | Self::GapTail(..) => c.end(),
        })
    }

    fn ripples(&self, p: &Project, ripple: Ripple) -> bool {
        match self.as_trim(ripple) {
            Some(c) => c.ripples(p, ripple),
            None => !self.rolls() && ripple.rippling(p, self.clip()),
        }
    }
}

pub type Trim = (EditSel, Cut, i64);

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    cuts: Vec<(EditSel, Cut, i64)>,
}

impl Plan {
    pub fn new(
        p: &Project,
        edits: &[EditSel],
        lead: EditSel,
        alone: bool,
    ) -> vidcut_core::Result<Self> {
        let resolved = |e: &EditSel| {
            Cut::of(p, e).ok_or_else(|| vidcut_core::Error::not_found("no clip at the edit"))
        };
        let first = resolved(&lead)?;
        let mut cuts = Vec::new();
        for e in edits {
            let c = resolved(e)?;
            if c.rolls() != first.rolls() && !c.by_gap() && !first.by_gap() {
                return Err(vidcut_core::Error::usage(
                    "a roll and a trim cannot move together",
                ));
            }
            let part_of = |x: &Cut| p.tied(x.clip()).iter().any(|o| o == c.clip());
            if !alone && cuts.iter().any(|(_, x, _)| part_of(x)) {
                continue;
            }
            let facing = matches!(
                (&first, &c),
                (Cut::Tail(_), Cut::Head(_)) | (Cut::Head(_), Cut::Tail(_))
            );
            cuts.push((*e, c, if facing { -1 } else { 1 }));
        }
        cuts.sort_by_key(|(e, ..)| (e.track.audio, e.track.n, e.at));
        Ok(Self { cuts })
    }

    pub fn each(&self, by: i64) -> Vec<Trim> {
        self.cuts
            .iter()
            .map(|(e, c, sign)| (*e, c.clone(), sign * by))
            .collect()
    }

    pub fn shared(&self, p: &Project, by: i64, ripple: Ripple) -> Vec<Trim> {
        let rippling: Vec<bool> = self
            .cuts
            .iter()
            .map(|(_, c, _)| c.ripples(p, ripple))
            .collect();
        let across = ripple == Ripple::Across;
        self.cuts
            .iter()
            .enumerate()
            .map(|(i, (e, c, sign))| {
                if !rippling[i] {
                    return (*e, c.clone(), sign * by);
                }
                let (n, k) = if across {
                    let mut frames: Vec<i64> = (0..self.cuts.len())
                        .filter(|&j| rippling[j])
                        .map(|j| self.cuts[j].0.at)
                        .collect();
                    frames.sort_unstable();
                    frames.dedup();
                    let k = frames.iter().filter(|&&f| f < e.at).count();
                    (frames.len() as i64, k as i64)
                } else {
                    let mates = |j: &usize| rippling[*j] && self.cuts[*j].0.track == e.track;
                    let n = (0..self.cuts.len()).filter(mates).count();
                    (n as i64, (0..i).filter(mates).count() as i64)
                };
                let extra = i64::from(k < (by % n).abs()) * by.signum();
                (*e, c.clone(), sign * (by / n + extra))
            })
            .collect()
    }

    pub fn clips(&self, p: &Project) -> Vec<String> {
        self.cuts
            .iter()
            .flat_map(|(_, c, _)| match c {
                Cut::Tail(id) | Cut::Head(id) | Cut::GapTail(id) | Cut::GapHead(id) => {
                    vec![id.clone()]
                }
                Cut::Roll(id) => {
                    let end = p.clip(id).map(|x| x.end());
                    let incoming = p.find_clip(id).and_then(|(ti, _)| {
                        p.tracks[ti]
                            .clips
                            .iter()
                            .find(|x| Some(x.start) == end)
                            .map(|x| x.id.clone())
                    });
                    std::iter::once(id.clone()).chain(incoming).collect()
                }
                Cut::Audio(_) | Cut::AudioHead(_) => Vec::new(),
            })
            .collect()
    }
}

pub fn applied(
    p: &Project,
    trims: &[Trim],
    alone: bool,
    ripple: Ripple,
) -> vidcut_core::Result<Project> {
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

fn edges(group: &[&Trim]) -> Vec<(String, Edge)> {
    group
        .iter()
        .filter_map(|(_, c, _)| Some((c.clip().to_string(), c.edge()?)))
        .collect()
}

pub fn apply_all(
    p: &mut Project,
    trims: &[Trim],
    alone: bool,
    ripple: Ripple,
) -> vidcut_core::Result<()> {
    let Some(groups) = frames(trims, ripple) else {
        for (_, c, by) in trims {
            c.apply(p, *by, alone, ripple)?;
        }
        return Ok(());
    };
    for g in groups {
        let edges = edges(&g);
        let ids: Vec<String> = edges.iter().map(|(x, _)| x.clone()).collect();
        let (_, c, by) = g[0];
        let by = shift(c.edge().unwrap_or(Edge::Tail), *by);
        ops::linked::apart(p, alone, &ids, |p| ops::trim_across(p, &edges, by))?;
    }
    Ok(())
}

pub fn request(trims: &[Trim], ripple: Ripple) -> Option<Value> {
    let commands: Vec<Value> = match frames(trims, ripple) {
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
    };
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

pub fn moved(trims: &[Trim], q: &Project) -> Vec<(EditSel, EditSel)> {
    trims
        .iter()
        .map(|(e, c, _)| {
            let at = c.at(q).unwrap_or(e.at);
            (*e, EditSel { at, ..*e })
        })
        .collect()
}
