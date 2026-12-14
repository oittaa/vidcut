use crate::render::{Moving, Placed};
use vidcut_project::model::CompositeMode;

use super::transform::{Placing, level};
use vidcut_project::place::Extent;

#[derive(Debug, Clone, PartialEq)]
pub enum MixPart {
    Layer(usize),
    Mix(Box<Mix>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mix {
    pub parts: Vec<MixPart>,
    pub placing: Placing,
    pub extent: Extent,
    pub added: bool,
    pub moving: Option<Moving>,
    pub outgoing: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OuterMix {
    pub mix: Mix,
    pub layers: (usize, usize),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mixes {
    pub outer: Vec<OuterMix>,
    pub deepest: usize,
    pub blurs: bool,
    pub moved: usize,
    layers: Vec<bool>,
}

struct Member<'a> {
    index: usize,
    placed: &'a [Placed],
    extent: Extent,
}

impl Member<'_> {
    fn chain(&self) -> &[Placed] {
        self.placed.get(1..).unwrap_or_default()
    }

    fn around(&self, depth: usize) -> Option<&Placed> {
        self.chain().iter().rev().nth(depth)
    }

    fn part(&self) -> MixPart {
        MixPart::Layer(self.index)
    }

    fn shown(&self, frame: (f64, f64)) -> Option<Extent> {
        match self.placed.first() {
            Some(own) => kept(own, frame, self.extent.rect, self.extent),
            None => Some(Extent::whole(frame)),
        }
    }
}

fn kept(placed: &Placed, frame: (f64, f64), fitted: [f64; 4], extent: Extent) -> Option<Extent> {
    let still = placed.moving.is_none() && placed.zoomed().is_none() && placed.follow.is_none();
    (still && level(placed, frame, fitted, extent).keeps(fitted, extent)).then_some(extent)
}

fn parts_of(
    members: &[Member<'_>],
    depth: usize,
    frame: (f64, f64),
) -> Vec<(MixPart, Option<Extent>)> {
    let mut parts = Vec::new();
    let mut rest = members;
    while let Some(first) = rest.first() {
        let Some(outer) = first.around(depth) else {
            parts.push((first.part(), first.shown(frame)));
            rest = &rest[1..];
            continue;
        };
        let n = rest
            .iter()
            .take_while(|m| m.around(depth) == Some(outer))
            .count();
        let (run, after) = rest.split_at(n);
        let (inner, shown): (Vec<MixPart>, Vec<Option<Extent>>) =
            parts_of(run, depth + 1, frame).into_iter().unzip();
        let inside = match shown.as_slice() {
            [only] => *only,
            _ => None,
        };
        let extent = inside.unwrap_or(Extent::whole(frame));
        let whole = [0.0, 0.0, frame.0, frame.1];
        let full = inside.is_some();
        let outers = std::slice::from_ref(outer);
        let mut placing = Placing::filled(outers, frame, (whole, frame), extent, full);
        if let (CompositeMode::Normal, [only]) = (placing.mode, inner.as_slice()) {
            placing.mode = run_mode(only, run);
        }
        let out = inside.and_then(|_| kept(outer, frame, whole, extent));
        parts.push((
            MixPart::Mix(Box::new(Mix {
                parts: inner,
                placing,
                extent,
                added: outer.crossing,
                moving: outer
                    .moving
                    .as_ref()
                    .zip(outer.ramp)
                    .map(|(m, r)| m.at(&r, 0)),
                outgoing: outer
                    .ramp
                    .filter(|r| r.moved && !outer.crossing)
                    .map(|r| r.falling),
            })),
            out,
        ));
        rest = after;
    }
    parts
}

pub(super) fn placing_mode(p: &Placed) -> CompositeMode {
    let mode = p.picture.mode();
    if (p.ramp.is_some() || p.crossing) && mode.is_matte() {
        CompositeMode::Normal
    } else {
        mode
    }
}

fn run_mode(part: &MixPart, run: &[Member<'_>]) -> CompositeMode {
    match part {
        MixPart::Mix(m) if !m.added => m.placing.mode,
        MixPart::Mix(_) => CompositeMode::Normal,
        MixPart::Layer(i) => run
            .iter()
            .find(|m| m.index == *i)
            .map_or(CompositeMode::Normal, |m| placing_mode(&m.placed[0])),
    }
}

fn layers_in(parts: &[MixPart]) -> usize {
    parts
        .iter()
        .map(|p| match p {
            MixPart::Layer(_) => 1,
            MixPart::Mix(m) => layers_in(&m.parts),
        })
        .sum()
}

impl Mixes {
    pub fn of(layers: &[(&[Placed], Extent)], frame: (f64, f64)) -> Self {
        let n = layers.len();
        if n == 0 || layers.iter().all(|(p, _)| p.len() < 2) {
            return Self::default();
        }
        let members: Vec<Member<'_>> = layers
            .iter()
            .enumerate()
            .map(|(index, (placed, extent))| Member {
                index,
                placed,
                extent: *extent,
            })
            .collect();
        let parts: Vec<MixPart> = parts_of(&members, 0, frame)
            .into_iter()
            .map(|(part, _)| part)
            .collect();
        if !parts.iter().any(|p| matches!(p, MixPart::Mix(_))) {
            return Self::default();
        }
        let mut out = Self {
            layers: vec![false; n],
            ..Self::default()
        };
        let mut next = 0;
        for part in parts {
            match part {
                MixPart::Layer(i) => next = i + 1,
                MixPart::Mix(mix) => {
                    out.mark(&mix, 1);
                    let to = next + layers_in(&mix.parts);
                    out.outer.push(OuterMix {
                        mix: *mix,
                        layers: (next, to),
                    });
                    next = to;
                }
            }
        }
        out
    }

    fn mark(&mut self, mix: &Mix, depth: usize) {
        self.deepest = self.deepest.max(depth);
        self.blurs |= !mix.placing.effects.is_empty();
        self.moved += usize::from(mix.moving.is_some());
        for part in &mix.parts {
            match part {
                MixPart::Layer(i) => self.layers[*i] = true,
                MixPart::Mix(m) => self.mark(m, depth + 1),
            }
        }
    }

    pub fn layer_in_mix(&self, i: usize) -> bool {
        self.layers.get(i).copied().unwrap_or(false)
    }

    pub fn starts_at(&self, i: usize) -> bool {
        self.outer.iter().any(|m| m.layers.0 == i)
    }
}
