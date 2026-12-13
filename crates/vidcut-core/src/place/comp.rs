use crate::composition::NodeInput;
use crate::model::{
    Background, ColorType, Composition, Effect, EffectType, FilterMethod, ImageSource, Merge,
    MergeEdges, Node, Pattern, ShadingElement, SortBy, Tool, Tracker, TrackerMerge,
    TrackerOperation,
};

use super::effects::{OnFrame, Work, Working};
use super::masks::{MaskBase, Masks, Picturing, Shaping};
use super::nodes::{
    Escaping, Fold, FoldStep, GeneratorPost, Inking, Lookup, MAX_FOLDS, Making, Merging, Noising,
    Op, Painting, Program, Rippling, Skying, Stage,
};
use super::tracker::{cornered, matched};
use super::transform::frame_back;

pub(super) fn read_once(filter: FilterMethod) -> Option<FilterMethod> {
    match filter {
        FilterMethod::NearestNeighbor => Some(FilterMethod::NearestNeighbor),
        FilterMethod::Linear | FilterMethod::Box => Some(FilterMethod::Linear),
        _ => None,
    }
}

pub(super) const NEAR: f64 = 1e-9;
pub(super) const UNMOVED: [f64; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

pub(super) fn after(l: [f64; 6], m: [f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = l;
    let [p, q, r, s, t, u] = m;
    [
        a * p + b * s,
        a * q + b * t,
        a * r + b * u + c,
        d * p + e * s,
        d * q + e * t,
        d * r + e * u + f,
    ]
}

const MAX_DOD_DIM: i32 = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bounds {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Bounds {
    const EMPTY: Self = Self {
        x0: 0,
        y0: 0,
        x1: 0,
        y1: 0,
    };

    fn frame((w, h): (f64, f64)) -> Self {
        Self {
            x0: 0,
            y0: 0,
            x1: w.round().max(1.0) as i32,
            y1: h.round().max(1.0) as i32,
        }
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    fn size(self) -> (u32, u32) {
        (
            (self.x1 - self.x0).max(0) as u32,
            (self.y1 - self.y0).max(0) as u32,
        )
    }

    fn inside_frame(self, frame: Self) -> bool {
        self.x0 >= frame.x0 && self.y0 >= frame.y0 && self.x1 <= frame.x1 && self.y1 <= frame.y1
    }

    fn padded(self, px: i32, py: i32) -> Self {
        if self.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.saturating_sub(px),
            y0: self.y0.saturating_sub(py),
            x1: self.x1.saturating_add(px),
            y1: self.y1.saturating_add(py),
        }
    }

    fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    fn shift(self) -> [f64; 6] {
        translate(f64::from(self.x0), f64::from(self.y0))
    }

    fn unshift(self) -> [f64; 6] {
        translate(-f64::from(self.x0), -f64::from(self.y0))
    }

    fn clamped(self, around: Self) -> Self {
        let clamp_axis = |lo: i32, hi: i32, a0: i32, a1: i32| {
            if hi - lo <= MAX_DOD_DIM {
                return (lo, hi);
            }
            let mid = (i64::from(a0) + i64::from(a1)) / 2;
            let half = i64::from(MAX_DOD_DIM) / 2;
            let nlo = (mid - half).max(i64::from(lo));
            let nhi = (nlo + i64::from(MAX_DOD_DIM)).min(i64::from(hi));
            let nlo = (nhi - i64::from(MAX_DOD_DIM)).max(i64::from(lo));
            (nlo as i32, nhi as i32)
        };
        let (x0, x1) = clamp_axis(self.x0, self.x1, around.x0, around.x1);
        let (y0, y1) = clamp_axis(self.y0, self.y1, around.y0, around.y1);
        Self { x0, y0, x1, y1 }
    }
}

fn translate(dx: f64, dy: f64) -> [f64; 6] {
    [1.0, 0.0, dx, 0.0, 1.0, dy]
}

fn invert_affine([a, b, c, d, e, f]: [f64; 6]) -> Option<[f64; 6]> {
    let det = a * e - b * d;
    if det.abs() <= 1e-12 || !det.is_finite() {
        return None;
    }
    let ia = e / det;
    let ib = -b / det;
    let id = -d / det;
    let ie = a / det;
    Some([ia, ib, -(ia * c + ib * f), id, ie, -(id * c + ie * f)])
}

pub(super) fn map_point([a, b, c, d, e, f]: [f64; 6], [x, y]: [f64; 2]) -> [f64; 2] {
    [a * x + b * y + c, d * x + e * y + f]
}

fn filter_reach(filter: FilterMethod) -> f64 {
    match filter {
        FilterMethod::NearestNeighbor | FilterMethod::Box | FilterMethod::Linear => 1.0,
        FilterMethod::Quadratic
        | FilterMethod::Cubic
        | FilterMethod::CatmullRom
        | FilterMethod::Mitchell => 2.0,
        FilterMethod::Gaussian | FilterMethod::Lanczos => 3.0,
        FilterMethod::Sinc => 4.0,
        FilterMethod::Bessel => 5.0,
    }
}

fn mapped_bounds(b: Bounds, m: [f64; 6], pad: [f64; 2]) -> Option<Bounds> {
    if b.is_empty() {
        return Some(b);
    }
    let corners = [
        [f64::from(b.x0), f64::from(b.y0)],
        [f64::from(b.x1), f64::from(b.y0)],
        [f64::from(b.x0), f64::from(b.y1)],
        [f64::from(b.x1), f64::from(b.y1)],
    ]
    .map(|p| map_point(m, p));
    if !corners.iter().flatten().all(|v| v.is_finite()) {
        return None;
    }
    let min_x = corners.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min) - pad[0];
    let max_x = corners
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max)
        + pad[0];
    let min_y = corners.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min) - pad[1];
    let max_y = corners
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max)
        + pad[1];
    let clamp = |v: f64| v.clamp(-1_000_000.0, 1_000_000.0) as i32;
    Some(Bounds {
        x0: clamp(min_x.floor()),
        y0: clamp(min_y.floor()),
        x1: clamp(max_x.ceil()),
        y1: clamp(max_y.ceil()),
    })
}

fn needed_bounds(
    src: Bounds,
    map: [f64; 6],
    scale_map: [f64; 6],
    filter: FilterMethod,
) -> Option<Bounds> {
    let reach = filter_reach(filter) + 1.0;
    let wx = scale_map[0].hypot(scale_map[1]).max(1.0);
    let wy = scale_map[3].hypot(scale_map[4]).max(1.0);
    mapped_bounds(src, map, [reach * wx + 2.0, reach * wy + 2.0])
}

#[derive(Debug, Clone)]
enum Fore {
    Reg(usize),
    Chain(Box<Chained>),
}

#[derive(Debug, Clone)]
struct Chained {
    back: usize,
    fore: Fore,
    merging: Merging,
    filter: FilterMethod,
    steps: bool,
    flattened: bool,
    reads: Vec<usize>,
}

impl Chained {
    fn all_reads(&self) -> Vec<usize> {
        let mut reads = self.reads.clone();
        if let Fore::Chain(inner) = &self.fore {
            reads.extend(inner.all_reads());
        }
        reads
    }

    fn dod(&self, frame: Bounds) -> Option<Bounds> {
        let m = &self.merging;
        let wants_back = !(m.replaces && m.blend == 1.0 && m.masks.is_empty());
        let bg = if wants_back { frame } else { Bounds::EMPTY };
        if m.edges != MergeEdges::Canvas {
            return None;
        }
        let Some(own) = m.back.and_then(Lookup::flat) else {
            return Some(bg);
        };
        let fg = match &self.fore {
            Fore::Reg(_) => frame,
            Fore::Chain(inner) => inner.dod(frame)?,
        };
        if fg.is_empty() {
            return Some(bg);
        }
        let fwd = invert_affine(own)?;
        let reach = filter_reach(self.filter);
        let wx = own[0].hypot(own[1]).max(1.0);
        let wy = own[3].hypot(own[4]).max(1.0);
        let expanded = fg.padded(
            (reach * wx + 2.0).ceil() as i32,
            (reach * wy + 2.0).ceil() as i32,
        );
        let mapped = mapped_bounds(expanded, fwd, [2.0, 2.0])?;
        Some(bg.union(mapped))
    }
}

fn reg_of(m: &Fore) -> Option<usize> {
    match m {
        Fore::Reg(r) => Some(*r),
        Fore::Chain(_) => None,
    }
}

fn chain_input(n: &Node) -> Option<NodeInput> {
    if n.pass_through {
        return None;
    }
    match &n.tool {
        Tool::Merge(_) => Some(NodeInput::Foreground),
        Tool::Tracker(t) if t.operation() == TrackerOperation::MatchMove => match t.merged() {
            TrackerMerge::FgOverBg | TrackerMerge::FgOnly => Some(NodeInput::Foreground),
            TrackerMerge::BgOverFg => Some(NodeInput::Input),
            TrackerMerge::BgOnly => None,
        },
        _ => None,
    }
}

fn passes_on(n: &Node) -> bool {
    !n.pass_through
        && match &n.tool {
            Tool::Merge(_) => true,
            Tool::Tracker(t) => t.operation() == TrackerOperation::MatchMove,
            _ => false,
        }
}

fn held_back(c: &Composition, order: &[usize], uses: &[usize]) -> Vec<bool> {
    let mut takes = vec![0; c.nodes.len()];
    for &i in order {
        let n = &c.nodes[i];
        let from = chain_input(n).and_then(|input| n.join(input));
        if let Some(j) = from.and_then(|name| c.index(name)) {
            takes[j] += 1;
        }
    }
    let held = |(j, n): (usize, &Node)| uses[j] > 0 && takes[j] == uses[j] && passes_on(n);
    c.nodes.iter().enumerate().map(held).collect()
}

fn chain_slot(n: &Node, inputs: &[Option<Fore>], (shaped, mix): (&Masks, f64)) -> Option<usize> {
    let k = match chain_input(n)? {
        NodeInput::Foreground => 1,
        _ => 0,
    };
    let has = |k: usize| inputs.get(k).is_some_and(Option::is_some);
    let chained = matches!(inputs.get(k), Some(Some(Fore::Chain(_))));
    let fits = match &n.tool {
        Tool::Tracker(t) => match t.merged() {
            TrackerMerge::FgOnly => has(0) && shaped.is_empty() && mix == 1.0,
            TrackerMerge::BgOverFg => has(1),
            _ => has(0),
        },
        _ => has(0),
    };
    (chained && fits).then_some(k)
}

fn merge_tree(
    m: &Merge,
    (b, f): (usize, Fore),
    (shaped, mix): (Masks, f64),
    size: (f64, f64),
) -> Chained {
    let reads = [Some(b), reg_of(&f)].into_iter().flatten().collect();
    Chained {
        back: b,
        fore: f,
        merging: Merging::of(m, mix, size, shaped),
        filter: m.filter(),
        steps: true,
        flattened: m.flatten_transform,
        reads,
    }
}

fn tracker_tree(
    t: &Tracker,
    (b, f): (Fore, Option<Fore>),
    [undo, redo]: [[f64; 6]; 2],
    (shaped, mix): (Masks, f64),
    size: (f64, f64),
) -> Option<Chained> {
    let base = t.merging();
    let moved = |back: [f64; 6], replaces: bool, shaped: Masks, mix: f64| Merging {
        back: Some(Lookup::affine(back)),
        replaces,
        ..Merging::of(&base, mix, size, shaped)
    };
    let tree =
        |back: usize, fore: Fore, merging: Merging, flattened: bool, reads: Vec<usize>| Chained {
            back,
            fore,
            merging,
            filter: base.filter(),
            steps: false,
            flattened,
            reads,
        };
    let merge = t.merged();
    let flat = t.flatten_transform;
    match merge {
        TrackerMerge::BgOverFg => {
            let back = reg_of(f.as_ref()?)?;
            let reads = [Some(back), reg_of(&b)].into_iter().flatten().collect();
            Some(tree(back, b, moved(redo, false, shaped, mix), flat, reads))
        }
        TrackerMerge::BgOnly => {
            let back = reg_of(&b)?;
            let unused = f.as_ref().and_then(reg_of);
            let reads = [Some(back), unused].into_iter().flatten().collect();
            Some(tree(
                back,
                Fore::Reg(back),
                moved(redo, true, shaped, mix),
                flat,
                reads,
            ))
        }
        TrackerMerge::FgOverBg | TrackerMerge::FgOnly => {
            let back = reg_of(&b)?;
            let f = f?;
            let only = merge == TrackerMerge::FgOnly;
            if !only || (shaped.is_empty() && mix == 1.0) {
                let reads = [Some(back), reg_of(&f)].into_iter().flatten().collect();
                return Some(tree(back, f, moved(undo, only, shaped, mix), flat, reads));
            }
            let p = reg_of(&f)?;
            let inner = tree(
                back,
                Fore::Reg(p),
                moved(undo, true, Masks::default(), 1.0),
                false,
                vec![back, p],
            );
            let kept = Merging {
                replaces: true,
                ..Merging::of(&Merge::default(), mix, size, shaped)
            };
            Some(Chained {
                back: p,
                fore: Fore::Chain(Box::new(inner)),
                merging: kept,
                filter: FilterMethod::default(),
                steps: true,
                flattened: flat,
                reads: Vec::new(),
            })
        }
    }
}

fn expand(
    stages: &mut Vec<Stage>,
    regs: &mut Registers,
    ch: &Chained,
    (map, by, fold): (Option<[f64; 6]>, Option<&Chained>, Option<Fold>),
    target: Bounds,
    size: (f64, f64),
) -> usize {
    let frame = Bounds::frame(size);
    let custom = target != frame;
    let target_size = custom.then(|| target.size());
    let to_ch = map.unwrap_or(UNMOVED);
    let map = map.filter(|l| *l != UNMOVED);
    let m = &ch.merging;
    let mask_map = map.or_else(|| (custom && !m.masks.is_empty()).then_some(to_ch));
    let wants_back = !(m.replaces && m.blend == 1.0 && m.masks.is_empty());
    let back = match (wants_back, by) {
        (true, Some(p)) if map.is_some() || custom || fold.is_some() => {
            let to = regs.taken_sized(target_size);
            let plain = Merging {
                replaces: true,
                edges: p.merging.edges,
                window: p.merging.window,
                ..Merging::of(&Merge::default(), 1.0, size, Masks::default())
            };
            let read = Merging {
                fold: fold.clone().map(Box::new),
                ..plain.read_through(Some(to_ch), (p.filter, p.steps), size)
            };
            stages.push(Stage {
                op: Op::Merge(read),
                from: vec![ch.back, ch.back],
                to,
            });
            Some(to)
        }
        (true, None) if custom => {
            let to = regs.taken_sized(target_size);
            let plain = Merging {
                replaces: true,
                back: Some(Lookup::affine(to_ch)),
                filter: FilterMethod::NearestNeighbor,
                edges: MergeEdges::Canvas,
                ..Merging::of(&Merge::default(), 1.0, size, Masks::default())
            };
            stages.push(Stage {
                op: Op::Merge(plain),
                from: vec![ch.back, ch.back],
                to,
            });
            Some(to)
        }
        _ => None,
    };
    let own = m.back.and_then(Lookup::flat);
    let lookup = match map {
        None => own,
        Some(l) => own.map(|b| after(b, l)),
    };
    let carried = fold.zip(own).map(|(mut f, b)| {
        f.after = after(b, f.after);
        f
    });
    let shifted_self = |lookup: Option<[f64; 6]>| Merging {
        back: lookup.map(Lookup::affine),
        turn: match map {
            Some(s) => m.turn.map(|t| after(t, s)),
            None => m.turn,
        },
        mask_map,
        ..m.clone()
    };
    let (fore, merging, temp) = match &ch.fore {
        Fore::Reg(f) if by.is_none() || (map.is_none() && carried.is_none()) => {
            (*f, shifted_self(lookup), false)
        }
        Fore::Reg(f) => {
            let read = m.read_through(lookup, (ch.filter, ch.steps), size);
            let merging = Merging {
                mask_map,
                fold: carried.map(Box::new),
                ..read
            };
            (*f, merging, false)
        }
        Fore::Chain(inner) if inner.flattened => match lookup {
            None => {
                let merging = Merging {
                    back: None,
                    turn: None,
                    mask_map,
                    ..m.clone()
                };
                (ch.back, merging, false)
            }
            Some(l) => {
                let needed = match carried.as_ref() {
                    Some(cf) => needed_bounds(frame, cf.after, l, ch.filter),
                    None => {
                        let src = Bounds {
                            x0: 0,
                            y0: 0,
                            x1: target.x1 - target.x0,
                            y1: target.y1 - target.y0,
                        };
                        needed_bounds(src, l, l, ch.filter)
                    }
                };
                let inner_box = if m.edges != MergeEdges::Canvas {
                    frame
                } else {
                    match (needed, inner.dod(frame)) {
                        (Some(n), Some(d)) => n.intersect(d),
                        (Some(n), None) => n,
                        (None, Some(d)) => d,
                        (None, None) => frame,
                    }
                };
                if inner_box.is_empty() {
                    let merging = Merging {
                        back: None,
                        turn: None,
                        mask_map,
                        ..m.clone()
                    };
                    (ch.back, merging, false)
                } else if inner_box.inside_frame(frame) {
                    let f = expand(stages, regs, inner, (None, None, None), frame, size);
                    let merging = if by.is_none() && carried.is_none() {
                        shifted_self(Some(l))
                    } else {
                        let read = m.read_through(Some(l), (ch.filter, ch.steps), size);
                        Merging {
                            mask_map,
                            fold: carried.map(Box::new),
                            ..read
                        }
                    };
                    (f, merging, true)
                } else {
                    let inner_box = inner_box.clamped(needed.unwrap_or(frame));
                    let f = expand(
                        stages,
                        regs,
                        inner,
                        (Some(inner_box.shift()), None, None),
                        inner_box,
                        size,
                    );
                    let unshift = inner_box.unshift();
                    let shifted_l = after(unshift, l);
                    let shifted_fold = carried.map(|mut cf| {
                        cf.after = after(unshift, cf.after);
                        cf
                    });
                    let merging = if by.is_none() && shifted_fold.is_none() {
                        shifted_self(Some(shifted_l))
                    } else {
                        let read = m.read_through(Some(shifted_l), (ch.filter, ch.steps), size);
                        Merging {
                            mask_map,
                            fold: shifted_fold.map(Box::new),
                            ..read
                        }
                    };
                    (f, merging, true)
                }
            }
        },
        Fore::Chain(inner) => match lookup {
            None => {
                let merging = Merging {
                    back: None,
                    turn: None,
                    mask_map,
                    ..m.clone()
                };
                (ch.back, merging, false)
            }
            Some(_)
                if m.edges != MergeEdges::Canvas
                    && carried.as_ref().is_some_and(|f| f.steps.len() >= MAX_FOLDS) =>
            {
                let f = expand(stages, regs, inner, (None, None, None), frame, size);
                let merging = if by.is_none() && carried.is_none() {
                    shifted_self(lookup)
                } else {
                    let read = m.read_through(lookup, (ch.filter, ch.steps), size);
                    Merging {
                        mask_map,
                        fold: carried.map(Box::new),
                        ..read
                    }
                };
                (f, merging, true)
            }
            Some(l) => {
                let next_fold = match (carried, m.edges != MergeEdges::Canvas) {
                    (Some(mut f), true) => {
                        let place = f.after;
                        f.steps.push(FoldStep {
                            place,
                            edges: m.edges,
                        });
                        f.after = UNMOVED;
                        Some(f)
                    }
                    (Some(f), false) => Some(f),
                    (None, true) => Some(Fold {
                        steps: vec![FoldStep {
                            place: l,
                            edges: m.edges,
                        }],
                        after: UNMOVED,
                        frame: [size.0, size.1],
                    }),
                    (None, false) => None,
                };
                let f = expand(
                    stages,
                    regs,
                    inner,
                    (Some(l), Some(ch), next_fold),
                    target,
                    size,
                );
                let merging = Merging {
                    back: Some(Lookup::affine(UNMOVED)),
                    turn: None,
                    filter: FilterMethod::NearestNeighbor,
                    mask_map,
                    ..m.clone()
                };
                (f, merging, true)
            }
        },
    };
    let to = regs.taken_sized(target_size);
    stages.push(Stage {
        op: Op::Merge(merging),
        from: vec![back.unwrap_or(ch.back), fore],
        to,
    });
    if let Some(b) = back {
        regs.freed(b, true);
    }
    regs.freed(fore, temp);
    to
}

fn materialize(
    stages: &mut Vec<Stage>,
    regs: &mut Registers,
    ch: &Chained,
    size: (f64, f64),
) -> usize {
    let reads = ch.all_reads();
    let last: Vec<bool> = reads.iter().map(|&r| regs.read(r)).collect();
    let out = expand(
        stages,
        regs,
        ch,
        (None, None, None),
        Bounds::frame(size),
        size,
    );
    let mut freed = Vec::new();
    for (r, last) in reads.into_iter().zip(last) {
        if last && !freed.contains(&r) {
            regs.freed(r, true);
            freed.push(r);
        }
    }
    out
}

fn plain(stages: &mut Vec<Stage>, regs: &mut Registers, m: Fore, size: (f64, f64)) -> usize {
    match m {
        Fore::Reg(r) => r,
        Fore::Chain(ch) => {
            let r = materialize(stages, regs, &ch, size);
            regs.hold(r, 1);
            r
        }
    }
}

impl Merge {
    pub fn lookup(&self, size: (f64, f64)) -> Option<[f64; 6]> {
        self.lookup_sized(size, size)
    }

    pub fn lookup_sized(&self, (bw, bh): (f64, f64), (fw, fh): (f64, f64)) -> Option<[f64; 6]> {
        let s = self.scale();
        if s <= 0.0 || !s.is_finite() {
            return None;
        }
        let [cx, cy] = self.middle();
        let c = [cx * bw, (1.0 - cy) * bh];
        let m = [fw / 2.0, fh / 2.0];
        let (sin, cos) = self.turn().to_radians().sin_cos();
        let [fx, fy] =
            [self.flip_horizontal, self.flip_vertical].map(|f| if f { -1.0 } else { 1.0 });
        let (a, from, to) = match self.invert_transform {
            false => (
                [[fx * cos / s, -fx * sin / s], [fy * sin / s, fy * cos / s]],
                c,
                m,
            ),
            true => (
                [[fx * cos * s, fy * sin * s], [-fx * sin * s, fy * cos * s]],
                m,
                c,
            ),
        };
        let row = |k: usize| {
            [
                a[k][0],
                a[k][1],
                to[k] - a[k][0] * from[0] - a[k][1] * from[1],
            ]
        };
        let [x, y] = [row(0), row(1)];
        Some([x[0], x[1], x[2], y[0], y[1], y[2]])
    }

    pub fn unturned(&self, (w, h): (f64, f64)) -> [f64; 6] {
        let c = [w / 2.0, h / 2.0];
        let (sin, cos) = self.turn().to_radians().sin_cos();
        [
            cos,
            -sin,
            c[0] - cos * c[0] + sin * c[1],
            sin,
            cos,
            c[1] - sin * c[0] - cos * c[1],
        ]
    }
}

impl Program {
    pub fn clear() -> Self {
        Self {
            stages: vec![Stage {
                op: Op::Clear,
                from: Vec::new(),
                to: 0,
            }],
            out: 0,
            sizes: Vec::new(),
        }
    }

    pub fn is_plain(&self) -> bool {
        self.stages.is_empty() && self.out == 0
    }

    pub fn registers(&self) -> usize {
        let used = self
            .stages
            .iter()
            .flat_map(|s| s.from.iter().chain([&s.to]));
        used.chain([&self.out]).max().map_or(1, |r| r + 1)
    }

    pub fn register_sizes(&self, canvas: (u32, u32)) -> Vec<(u32, u32)> {
        let count = self.registers().saturating_sub(1);
        (1..=count)
            .map(|r| self.sizes.get(r).copied().flatten().unwrap_or(canvas))
            .collect()
    }
}

struct Registers {
    left: Vec<usize>,
    sizes: Vec<Option<(u32, u32)>>,
    free: Vec<usize>,
}

impl Registers {
    fn new(media: bool) -> Self {
        Self {
            left: vec![0],
            sizes: vec![None],
            free: if media { Vec::new() } else { vec![0] },
        }
    }

    fn hold(&mut self, r: usize, uses: usize) {
        self.left[r] += uses;
    }

    fn idle(&self, r: usize) -> bool {
        self.left[r] == 0
    }

    fn read(&mut self, r: usize) -> bool {
        self.left[r] = self.left[r].saturating_sub(1);
        self.left[r] == 0
    }

    fn taken_sized(&mut self, size: Option<(u32, u32)>) -> usize {
        if let Some(pos) = self.free.iter().rposition(|&r| self.sizes[r] == size) {
            return self.free.remove(pos);
        }
        self.left.push(0);
        self.sizes.push(size);
        self.left.len() - 1
    }

    fn opt_size(&self, r: usize) -> Option<(u32, u32)> {
        self.sizes.get(r).copied().flatten()
    }

    fn size_of(&self, r: usize, fallback: (f64, f64)) -> (f64, f64) {
        match self.opt_size(r) {
            Some((w, h)) => (f64::from(w), f64::from(h)),
            None => fallback,
        }
    }

    fn taken(&mut self) -> usize {
        self.taken_sized(None)
    }

    fn freed(&mut self, r: usize, last: bool) {
        if last {
            self.free.push(r);
        }
    }

    fn written_sized(&mut self, from: usize, size: Option<(u32, u32)>) -> usize {
        match self.read(from) {
            true => from,
            false => self.taken_sized(size),
        }
    }
}

fn released(regs: &mut Registers, came: &[Option<usize>]) {
    for &r in came.iter().flatten() {
        let last = regs.read(r);
        regs.freed(r, last);
    }
}

fn masked(
    stages: &mut Vec<Stage>,
    regs: &mut Registers,
    made: usize,
    (shaped, mixed): (Masks, f64),
    (opt_size, size): (Option<(u32, u32)>, (f64, f64)),
) -> usize {
    if shaped.is_empty() && mixed == 1.0 {
        return made;
    }
    let clear = regs.taken_sized(opt_size);
    stages.push(Stage {
        op: Op::Clear,
        from: Vec::new(),
        to: clear,
    });
    let out = regs.taken_sized(opt_size);
    stages.push(Stage {
        op: Op::Merge(Merging::of(&Merge::default(), mixed, size, shaped)),
        from: vec![clear, made],
        to: out,
    });
    regs.freed(clear, true);
    regs.freed(made, regs.idle(made));
    out
}

pub fn composed(
    c: &Composition,
    (w, h): (f64, f64),
    (frame, source): (i64, f64),
    held: &[i64],
) -> Program {
    let Some((order, uses)) = c.picture_order() else {
        return Program::clear();
    };
    let on = OnFrame {
        size: [w, h],
        middle: [w / 2.0, h / 2.0],
        turn: 0.0,
        frame,
        held: 0,
        fit: [0.0, 0.0, w, h],
        canvas: [w, h],
        back: frame_back((w, h)),
    };
    let work = |n: &Node, shaped: Masks, mix: f64, held: i64, (ww, wh): (f64, f64)| {
        let mut working = match &n.tool {
            _ if n.pass_through => return None,
            Tool::Blur(b) => Working::of_blur(b, mix, ww)?,
            Tool::Effect(kind) => {
                let effect = Effect {
                    kind: kind.clone(),
                    blend: Some(mix),
                    ..EffectType::of(kind).made()
                };
                let at = OnFrame {
                    size: [ww, wh],
                    middle: [ww / 2.0, wh / 2.0],
                    fit: [0.0, 0.0, ww, wh],
                    canvas: [ww, wh],
                    back: frame_back((ww, wh)),
                    held,
                    ..on
                };
                let mut working = Working::of(&effect, &at)?;
                if let (Work::Blur(b), false) = (&mut working.work, n.blur_alpha) {
                    b.across[3] = 0.0;
                    b.down[3] = 0.0;
                }
                if let Work::Convert(c) = &mut working.work {
                    c.pre_divide_post_multiply = n.pre_divide_post_multiply;
                }
                working
            }
            _ => return None,
        };
        working.masks = shaped;
        Some(working)
    };
    let media = order.iter().any(|&i| c.nodes[i].tool == Tool::MediaIn);
    let mut regs = Registers::new(media);
    let holds = held_back(c, &order, &uses);
    let mut made: Vec<Option<Fore>> = vec![None; c.nodes.len()];
    let mut stages = Vec::new();
    let mut out = None;
    for i in order {
        let n = &c.nodes[i];
        let inputs: Vec<Option<Fore>> = n
            .pictures()
            .map(|from| {
                from.and_then(|name| c.index(name))
                    .and_then(|j| made[j].clone())
            })
            .collect();
        let own_opt_size = match &n.tool {
            t if t.image().is_some() => t.image().and_then(|img| img.custom_size((w, h))),
            Tool::Blur(_) | Tool::Effect(_) | Tool::Merge(_) => inputs
                .first()
                .and_then(|f| f.as_ref())
                .and_then(reg_of)
                .and_then(|r| regs.opt_size(r)),
            _ => None,
        };
        let own_size = own_opt_size
            .map(|(ow, oh)| (f64::from(ow), f64::from(oh)))
            .unwrap_or((w, h));
        let fore_opt_size = inputs
            .get(1)
            .and_then(|f| f.as_ref())
            .and_then(reg_of)
            .and_then(|r| regs.opt_size(r));
        let custom_merge = matches!(&n.tool, Tool::Merge(_))
            && (own_opt_size.is_some() || fore_opt_size.is_some());
        let mut bitmap_pics: Vec<usize> = Vec::new();
        let mut shapes_on = |input: NodeInput, target_size: (f64, f64)| -> Vec<Shaping> {
            c.masks_on(n, input)
                .into_iter()
                .filter(|m| !m.pass_through)
                .filter_map(|m| match &m.tool {
                    Tool::Bitmap(b) => {
                        let from = m
                            .input
                            .as_deref()
                            .and_then(|src| c.index(src))
                            .and_then(|j| made[j].clone())
                            .map(|f| {
                                let r = plain(&mut stages, &mut regs, f, (w, h));
                                bitmap_pics.push(r);
                                r
                            });
                        Some(Shaping::of_bitmap(b, from, target_size.0))
                    }
                    _ => {
                        let mask = m.tool.mask()?;
                        let bases =
                            MaskBase::all(m, c, target_size, &|p: &Pattern| p.area_at(source));
                        Some(Shaping::of(mask, &m.tool, target_size, &bases))
                    }
                })
                .collect()
        };
        let effect_shapes = shapes_on(NodeInput::EffectMask, own_size);
        let noise_maps = match &n.tool {
            Tool::FastNoise(_) => [
                shapes_on(NodeInput::DetailMap, own_size),
                shapes_on(NodeInput::BrightnessMap, own_size),
            ],
            _ => [Vec::new(), Vec::new()],
        };
        let pictured = c
            .mask_picture(n)
            .map(|p| c.index(&p.name).and_then(|j| made[j].clone()));
        let pictured = pictured.map(|m| m.map(|m| plain(&mut stages, &mut regs, m, (w, h))));
        let picture = pictured.map(|r| match r {
            Some(r) => (r, false),
            None => {
                let r = regs.taken_sized(own_opt_size);
                stages.push(Stage {
                    op: Op::Clear,
                    from: Vec::new(),
                    to: r,
                });
                (r, true)
            }
        });
        let shaped = Masks {
            shapes: effect_shapes,
            picture: picture.map(|(from, _)| Picturing::of(n, from)),
        };
        let multiplied =
            n.multiply_by_mask && n.tool.multiplies() && n.tool.operates() && !n.pass_through;
        let (shaped, mix, outer) = match multiplied && !shaped.is_empty() {
            true => (Masks::default(), 1.0, Some((shaped, n.mixed()))),
            false => (shaped, n.mixed(), None),
        };
        let slot = (!custom_merge)
            .then(|| chain_slot(n, &inputs, (&shaped, mix)))
            .flatten();
        let mut chain = None;
        let mut came: Vec<Option<usize>> = Vec::new();
        for (k, input) in inputs.into_iter().enumerate() {
            came.push(match input {
                Some(Fore::Chain(ch)) if Some(k) == slot => {
                    chain = Some(Fore::Chain(ch));
                    None
                }
                Some(m) => Some(plain(&mut stages, &mut regs, m, (w, h))),
                None => None,
            });
        }
        let first = came.first().copied().flatten();
        let gives: Vec<bool> = came.iter().map(Option::is_some).collect();
        let mut taken = |k: usize| match Some(k) == slot {
            true => chain.take(),
            false => came.get(k).copied().flatten().map(Fore::Reg),
        };
        let built = match &n.tool {
            Tool::Merge(m) if !n.pass_through && !custom_merge => match (first, taken(1)) {
                (Some(b), Some(f)) => Some(merge_tree(m, (b, f), (shaped.clone(), mix), (w, h))),
                _ => None,
            },
            Tool::Tracker(t) if t.operation() == TrackerOperation::MatchMove && !n.pass_through => {
                match (taken(0), taken(1)) {
                    (Some(b), f) if t.merged() == TrackerMerge::BgOnly || f.is_some() => {
                        let undone = matched(t, (w, h), (c.start, source));
                        tracker_tree(t, (b, f), undone, (shaped.clone(), mix), (w, h))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let result = match &n.tool {
            _ if built.is_some() => None,
            Tool::MediaIn if n.pass_through => Some(0),
            Tool::MediaIn => Some(masked(
                &mut stages,
                &mut regs,
                0,
                (shaped, mix),
                (None, (w, h)),
            )),
            Tool::MediaOut => {
                out = first.map(|r| match regs.opt_size(r) {
                    None => r,
                    Some(_) => {
                        let fore_size = regs.size_of(r, (w, h));
                        let last = regs.read(r);
                        let clear = regs.taken();
                        stages.push(Stage {
                            op: Op::Clear,
                            from: Vec::new(),
                            to: clear,
                        });
                        let placed = regs.taken();
                        stages.push(Stage {
                            op: Op::Merge(Merging::of_sized(
                                &Merge::default(),
                                1.0,
                                (w, h),
                                fore_size,
                                Masks::default(),
                            )),
                            from: vec![clear, r],
                            to: placed,
                        });
                        regs.freed(clear, true);
                        regs.freed(r, last);
                        placed
                    }
                });
                None
            }
            Tool::TextPlus(_) if n.pass_through => {
                released(&mut regs, &came);
                None
            }
            Tool::TextPlus(t) => {
                let mut stack = None;
                let tool_imaged = |e: &ShadingElement| e.uses_tool_image();
                let pictured = |e: &ShadingElement| {
                    let k = usize::from(e.element).checked_sub(1)?;
                    came.get(k).copied().flatten()
                };
                let drawn: Vec<ShadingElement> = (t.drawn_with_overrides().into_iter())
                    .map(|mut e| {
                        if e.coloring() == ColorType::Image {
                            match e.source() {
                                ImageSource::Tool if pictured(&e).is_none() => {
                                    e.color_type = None;
                                }
                                ImageSource::Clip if e.file().is_none() => {
                                    e.color_type = None;
                                }
                                ImageSource::Clip => {
                                    e.clip_offset = Some(e.offset_frame().saturating_add(frame));
                                }
                                ImageSource::Tool | ImageSource::Brush => {}
                            }
                        }
                        e
                    })
                    .collect();
                let groups: Vec<Vec<ShadingElement>> = match t.sorting() {
                    SortBy::Distance if !drawn.is_empty() => vec![drawn],
                    _ if t.has_char_order_override() && !drawn.is_empty() => vec![drawn],
                    _ => drawn.into_iter().map(|e| vec![e]).collect(),
                };
                for elements in groups {
                    let to = regs.taken();
                    let text = (**t).clone();
                    let images: Vec<bool> = elements.iter().map(tool_imaged).collect();
                    let from = (elements.iter().filter(|e| tool_imaged(e)))
                        .filter_map(pictured)
                        .collect();
                    stages.push(Stage {
                        op: Op::Text(Box::new(Inking {
                            text,
                            elements,
                            images,
                        })),
                        from,
                        to,
                    });
                    stack = Some(match stack {
                        None => to,
                        Some(back) => {
                            let out = regs.taken();
                            let none = Masks::default();
                            let over = Merging::of(&Merge::default(), 1.0, (w, h), none);
                            stages.push(Stage {
                                op: Op::Merge(over),
                                from: vec![back, to],
                                to: out,
                            });
                            regs.freed(back, true);
                            regs.freed(to, true);
                            out
                        }
                    });
                }
                let to = stack.unwrap_or_else(|| {
                    let to = regs.taken();
                    stages.push(Stage {
                        op: Op::Clear,
                        from: Vec::new(),
                        to,
                    });
                    to
                });
                released(&mut regs, &came);
                Some(masked(
                    &mut stages,
                    &mut regs,
                    to,
                    (shaped, mix),
                    (None, (w, h)),
                ))
            }
            Tool::Background(b) if n.pass_through || !b.image.active_at(frame) => None,
            Tool::Background(b) => {
                let to = regs.taken_sized(own_opt_size);
                let painting = Painting::of(b, own_size);
                stages.push(Stage {
                    op: Op::Make(
                        Box::new(Making::Background(painting)),
                        GeneratorPost::of(&b.image),
                    ),
                    from: Vec::new(),
                    to,
                });
                Some(masked(
                    &mut stages,
                    &mut regs,
                    to,
                    (shaped, mix),
                    (own_opt_size, own_size),
                ))
            }
            Tool::DaySky(s) if n.pass_through || !s.image.active_at(frame) => None,
            Tool::DaySky(s) => {
                let to = regs.taken_sized(own_opt_size);
                stages.push(Stage {
                    op: Op::Make(
                        Box::new(Making::DaySky(Skying::of(s))),
                        GeneratorPost::of(&s.image),
                    ),
                    from: Vec::new(),
                    to,
                });
                Some(masked(
                    &mut stages,
                    &mut regs,
                    to,
                    (shaped, mix),
                    (own_opt_size, own_size),
                ))
            }
            Tool::Mandelbrot(m) if n.pass_through || !m.image.active_at(frame) => None,
            Tool::Mandelbrot(m) => {
                let to = regs.taken_sized(own_opt_size);
                let escaping = Escaping::of(m, own_size);
                stages.push(Stage {
                    op: Op::Make(
                        Box::new(Making::Mandelbrot(escaping)),
                        GeneratorPost::of(&m.image),
                    ),
                    from: Vec::new(),
                    to,
                });
                Some(masked(
                    &mut stages,
                    &mut regs,
                    to,
                    (shaped, mix),
                    (own_opt_size, own_size),
                ))
            }
            Tool::Plasma(p) if n.pass_through || !p.image.active_at(frame) => None,
            Tool::Plasma(p) => {
                let to = regs.taken_sized(own_opt_size);
                let rippling = Rippling::of(p, own_size);
                stages.push(Stage {
                    op: Op::Make(
                        Box::new(Making::Plasma(rippling)),
                        GeneratorPost::of(&p.image),
                    ),
                    from: Vec::new(),
                    to,
                });
                Some(masked(
                    &mut stages,
                    &mut regs,
                    to,
                    (shaped, mix),
                    (own_opt_size, own_size),
                ))
            }
            Tool::FastNoise(f) if n.pass_through || !f.image.active_at(frame) => None,
            Tool::FastNoise(f) => {
                let maps = noise_maps.map(|shapes| {
                    let shaped = Masks {
                        shapes,
                        picture: None,
                    };
                    if shaped.is_empty() {
                        return None;
                    }
                    let white = regs.taken_sized(own_opt_size);
                    let lit = Background {
                        top_left: Some([1.0; 4]),
                        ..Background::default()
                    };
                    stages.push(Stage {
                        op: Op::Make(
                            Box::new(Making::Background(Painting::of(&lit, own_size))),
                            GeneratorPost::default(),
                        ),
                        from: Vec::new(),
                        to: white,
                    });
                    Some(masked(
                        &mut stages,
                        &mut regs,
                        white,
                        (shaped, 1.0),
                        (own_opt_size, own_size),
                    ))
                });
                let to = regs.taken_sized(own_opt_size);
                let from: Vec<usize> = maps.iter().flatten().copied().collect();
                let noising = Noising::of(f, own_size, frame, maps.map(|m| m.is_some()));
                stages.push(Stage {
                    op: Op::Make(
                        Box::new(Making::Noise(noising)),
                        GeneratorPost::of(&f.image),
                    ),
                    from: from.clone(),
                    to,
                });
                for r in from {
                    regs.freed(r, true);
                }
                Some(masked(
                    &mut stages,
                    &mut regs,
                    to,
                    (shaped, mix),
                    (own_opt_size, own_size),
                ))
            }
            t if !t.gives_from(&gives) => {
                released(&mut regs, &came);
                None
            }
            Tool::Merge(m) if !n.pass_through && custom_merge => {
                match (first, came.get(1).copied().flatten()) {
                    (Some(b), Some(f)) => {
                        let back_size = regs.size_of(b, (w, h));
                        let fore_size = regs.size_of(f, (w, h));
                        let last = [regs.read(b), regs.read(f)];
                        let to = regs.taken_sized(own_opt_size);
                        stages.push(Stage {
                            op: Op::Merge(Merging::of_sized(m, mix, back_size, fore_size, shaped)),
                            from: vec![b, f],
                            to,
                        });
                        regs.freed(b, last[0] && f != b);
                        regs.freed(f, last[1]);
                        Some(to)
                    }
                    (Some(b), None) => {
                        regs.read(b);
                        Some(b)
                    }
                    (None, f) => {
                        if let Some(f) = f {
                            let last = regs.read(f);
                            regs.freed(f, last);
                        }
                        None
                    }
                }
            }
            Tool::Tracker(t) if t.operation().takes_corners() && !n.pass_through => {
                first.map(|b| {
                    let f = came.get(1).copied().flatten();
                    let merge = t.merged();
                    let undo =
                        cornered(t, (w, h), source).filter(|_| merge != TrackerMerge::BgOnly);
                    let (Some(undo), Some(f)) = (undo, f) else {
                        regs.read(b);
                        if let Some(f) = f {
                            let last = regs.read(f);
                            regs.freed(f, last && f != b);
                        }
                        return b;
                    };
                    let base = Merge {
                        edges: Some(MergeEdges::Canvas),
                        filter_method: None,
                        window_method: None,
                        ..t.merging()
                    };
                    let moved =
                        |back: Lookup, replaces: bool, (shaped, mix): (Masks, f64)| Merging {
                            back: Some(back),
                            replaces,
                            widens: false,
                            ..Merging::of(&base, mix, (w, h), shaped)
                        };
                    let last = [regs.read(b), regs.read(f)];
                    let mut to = regs.taken();
                    let partner = match merge {
                        TrackerMerge::BgOverFg => Some(b),
                        TrackerMerge::FgOnly => Some(f),
                        _ => None,
                    }
                    .filter(|_| !shaped.is_empty() || mix != 1.0);
                    let (inner, kept_by) = match partner {
                        Some(p) => ((Masks::default(), 1.0), Some((p, shaped))),
                        None => ((shaped, mix), None),
                    };
                    let (merging, from) = match merge {
                        TrackerMerge::BgOverFg => {
                            (moved(Lookup::affine(UNMOVED), false, inner), vec![f, b])
                        }
                        _ => (
                            moved(undo, merge != TrackerMerge::FgOverBg, inner),
                            vec![b, f],
                        ),
                    };
                    stages.push(Stage {
                        op: Op::Merge(merging),
                        from,
                        to,
                    });
                    if let Some((p, shaped)) = kept_by {
                        let out = regs.taken();
                        let kept = Merging {
                            replaces: true,
                            ..Merging::of(&Merge::default(), mix, (w, h), shaped)
                        };
                        stages.push(Stage {
                            op: Op::Merge(kept),
                            from: vec![p, to],
                            to: out,
                        });
                        regs.freed(to, true);
                        to = out;
                    }
                    regs.freed(b, last[0] && f != b);
                    regs.freed(f, last[1]);
                    to
                })
            }
            Tool::Merge(_) | Tool::Tracker(_) => first.inspect(|&b| {
                regs.read(b);
                if let Some(f) = came.get(1).copied().flatten() {
                    let last = regs.read(f);
                    regs.freed(f, last && f != b);
                }
            }),
            _ => first.map(|r| {
                match work(n, shaped, mix, held.get(i).copied().unwrap_or(0), own_size) {
                    None => {
                        regs.read(r);
                        r
                    }
                    Some(working) => {
                        let to = regs.written_sized(r, own_opt_size);
                        stages.push(Stage {
                            op: Op::Work(working),
                            from: vec![r],
                            to,
                        });
                        to
                    }
                }
            }),
        };
        let result = match built {
            Some(tree)
                if holds[i] && outer.is_none() && picture.is_none() && bitmap_pics.is_empty() =>
            {
                for r in tree.all_reads() {
                    regs.hold(r, uses[i] - 1);
                }
                Some(Fore::Chain(Box::new(tree)))
            }
            Some(tree) => Some(Fore::Reg(materialize(
                &mut stages,
                &mut regs,
                &tree,
                (w, h),
            ))),
            None => result.map(Fore::Reg),
        };
        let result = match (result, outer) {
            (Some(Fore::Reg(r)), Some(outer)) => Some(Fore::Reg(masked(
                &mut stages,
                &mut regs,
                r,
                outer,
                (own_opt_size, own_size),
            ))),
            (result, _) => result,
        };
        if let Some((r, own)) = picture {
            let last = own || regs.read(r);
            let kept = matches!(result, Some(Fore::Reg(k)) if k == r);
            regs.freed(r, last && !kept);
        }
        for r in bitmap_pics {
            let last = regs.read(r);
            let kept = matches!(result, Some(Fore::Reg(k)) if k == r);
            regs.freed(r, last && !kept);
        }
        if let Some(Fore::Reg(r)) = result {
            regs.hold(r, uses[i]);
        }
        made[i] = result;
    }
    match out {
        Some(out) => Program {
            stages,
            out,
            sizes: regs.sizes,
        },
        None => Program::clear(),
    }
}
