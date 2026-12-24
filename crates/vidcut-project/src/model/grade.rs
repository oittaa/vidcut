use std::borrow::Cow;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::effect_keys::Keyed;

use super::*;

/// A grade: the nodes of the color page. The picture comes in, goes through
/// the nodes that the inputs join, and goes out from the link `output`.
/// A node's number is its place in `nodes`, from 1. The number 0 is the
/// picture that comes into the grade. While a corrector or a splitter has
/// an empty input, a parallel mixer, a layer mixer or a combiner has no
/// input with a link, or nothing goes out, the grade does nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Grade {
    /// The nodes, in the order of their numbers.
    pub nodes: Vec<GradeNode>,
    /// What goes out. Left out when nothing goes out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<GradeLink>,
    /// The Alpha Output of a clip grade. Left out when the grade has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<AlphaOutput>,
    /// The grades of node stack layers 2 and up of a clip grade, in order.
    /// This grade is layer 1. Each layer takes the picture that the layer
    /// before it gives. A layer that is not here has one corrector at its
    /// usual values. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Grade>,
    /// The grades of the layers above the project's `node_stack_layers`
    /// count, in order. They do not act. A higher count gives them back.
    /// Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_layers: Vec<Grade>,
}

/// A link into an input: the node that it leaves and the output of that
/// node. A key that goes into an RGB input or the output is a gray
/// picture: R, G and B are the key. A picture that goes into a key input
/// gives its Rec. 709 luma, 0.2126 R + 0.7152 G + 0.0722 B, as the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GradeLink {
    /// The number of the node, or 0 for the picture that comes into the
    /// grade.
    pub node: u32,
    /// The link leaves a key output of the node, not its RGB output. A
    /// corrector, a key mixer and a matte node have a key output. Left out
    /// when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub key: bool,
    /// The order in which the links were made: a link made later has a
    /// higher number. After each new node, the nodes get their numbers in
    /// the order of a walk from the picture that comes in, one step of
    /// links at a time, with the links of each node in this order. Left
    /// out at 0.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub made: u32,
    /// The RGB output of a splitter that the link leaves: 0 red, 1 green,
    /// 2 blue. With `key`, the key output of a matte node: 0 alpha, 1 red,
    /// 2 green, 3 blue. Left out at 0, the one output of the other nodes.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub output: u8,
}

/// An Alpha Output: its link gives the alpha of the clip, in place of the
/// alpha of its media. A key goes in as it is, clamped to 0 to 1, and a
/// picture gives its Rec. 709 luma. The colors stay as the output gives
/// them, and the clip goes over the tracks below as color x alpha + below
/// x (1 - alpha). The last node stack layer with an Alpha Output gives the
/// alpha. A layer with none keeps the alpha of the layer before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct AlphaOutput {
    /// What goes in. Left out when nothing goes in: then the alpha is 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<GradeLink>,
}

impl GradeLink {
    pub fn same_output(self, other: Self) -> bool {
        (self.node, self.key, self.output) == (other.node, other.key, other.output)
    }

    pub fn new(node: u32, key: bool) -> Self {
        Self {
            node,
            key,
            made: 0,
            output: 0,
        }
    }

    pub fn picture(node: u32) -> Self {
        Self::new(node, false)
    }

    pub fn key(node: u32) -> Self {
        Self::new(node, true)
    }

    pub fn split(node: u32, output: u8) -> Self {
        Self {
            output,
            ..Self::new(node, false)
        }
    }

    pub fn matte_key(node: u32, output: u8) -> Self {
        Self {
            output,
            ..Self::new(node, true)
        }
    }

    pub fn leaves_picture_of(&self, node: u32) -> bool {
        self.node == node && !self.key
    }
}

impl Grade {
    pub fn usual(frame: [f64; 2]) -> Self {
        let source = Some(GradeLink::picture(0));
        Self {
            nodes: vec![GradeNode::corrector(source, [0.0, 0.0], frame)],
            output: Some(GradeLink::picture(1)),
            ..Self::default()
        }
    }

    pub fn empty() -> Self {
        Self {
            output: Some(GradeLink::picture(0)),
            ..Self::default()
        }
    }

    pub fn every_node(&self) -> impl Iterator<Item = &GradeNode> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(g) = stack.pop() {
            for layer in g.kept_layers.iter().rev().chain(g.layers.iter().rev()) {
                stack.push(layer);
            }
            for d in &g.nodes {
                out.push(d);
                if let Some(inner) = d.tool.compound() {
                    stack.push(inner);
                }
            }
        }
        out.into_iter()
    }

    pub fn visit_nodes_mut(&mut self, f: &mut impl FnMut(&mut GradeNode)) {
        for d in &mut self.nodes {
            f(d);
            if let Some(inner) = d.tool.compound_mut() {
                inner.visit_nodes_mut(f);
            }
        }
        for layer in self.layers.iter_mut().chain(&mut self.kept_layers) {
            layer.visit_nodes_mut(f);
        }
    }

    pub fn each_follow<'a>(&'a self, f: &mut impl FnMut(&'a PathFollow)) {
        for d in &self.nodes {
            d.windows
                .iter()
                .filter_map(|w| w.follow.as_ref())
                .for_each(&mut *f);
            if let Some(inner) = d.tool.compound() {
                inner.each_follow(f);
            }
        }
        for layer in self.layers.iter().chain(&self.kept_layers) {
            layer.each_follow(f);
        }
    }

    pub fn each_follow_mut(&mut self, f: &mut impl FnMut(&mut Option<PathFollow>)) {
        self.visit_nodes_mut(&mut |d| {
            for w in &mut d.windows {
                f(&mut w.follow);
            }
        });
    }

    pub fn unshared(&mut self) {
        self.visit_nodes_mut(&mut |d| d.shared = None);
    }

    pub fn is_usual(&self, frame: [f64; 2]) -> bool {
        if self.nodes.len() != 1
            || !self.layers.is_empty()
            || !self.kept_layers.is_empty()
            || self.alpha.is_some()
        {
            return false;
        }
        let mut copy = self.clone();
        if let Some(o) = &mut copy.output {
            o.made = 0;
        }
        for l in copy.nodes[0].inputs.iter_mut().flatten() {
            l.made = 0;
        }
        copy == Self::usual(frame)
    }

    pub fn layer(&self, n: usize, frame: [f64; 2]) -> Grade {
        match n {
            0 | 1 => self.own(),
            _ => (self.layers.get(n - 2).cloned()).unwrap_or_else(|| Self::usual(frame)),
        }
    }

    fn own(&self) -> Grade {
        Grade {
            nodes: self.nodes.clone(),
            output: self.output,
            alpha: self.alpha,
            layers: Vec::new(),
            kept_layers: Vec::new(),
        }
    }

    pub fn with_layer(&self, n: usize, grade: Grade, frame: [f64; 2]) -> Grade {
        let mut whole = self.padded(n, frame);
        match n {
            0 | 1 => {
                (whole.nodes, whole.output, whole.alpha) = (grade.nodes, grade.output, grade.alpha)
            }
            _ => whole.layers[n - 2] = grade,
        }
        whole.trim(frame);
        whole
    }

    pub(crate) fn padded(&self, n: usize, frame: [f64; 2]) -> Grade {
        let mut whole = self.clone();
        if whole.layers.len() + 1 < n {
            whole.layers.resize_with(n - 1, || Self::usual(frame));
        }
        whole
    }

    pub fn below(&self, n: usize, top: Grade, frame: [f64; 2]) -> Grade {
        let mut whole = self.padded(n, frame);
        whole.layers.truncate(n.saturating_sub(1));
        whole.kept_layers.clear();
        match n {
            0 | 1 => (whole.nodes, whole.output, whole.alpha) = (top.nodes, top.output, top.alpha),
            _ => whole.layers[n - 2] = top,
        }
        whole
    }

    fn trim(&mut self, frame: [f64; 2]) {
        while self.kept_layers.last().is_some_and(|l| l.is_usual(frame)) {
            self.kept_layers.pop();
        }
        if self.kept_layers.is_empty() {
            while self.layers.last().is_some_and(|l| l.is_usual(frame)) {
                self.layers.pop();
            }
        }
    }

    pub fn counted(&mut self, count: usize, frame: [f64; 2]) {
        let mut all = std::mem::take(&mut self.layers);
        all.append(&mut self.kept_layers);
        let shown = count.saturating_sub(1);
        if all.len() > shown {
            self.kept_layers = all.split_off(shown);
        }
        self.layers = all;
        self.trim(frame);
    }

    pub fn reset_layers(&mut self, frame: [f64; 2]) {
        let shown = self.layers.len();
        *self = Grade {
            layers: vec![Self::usual(frame); shown],
            kept_layers: std::mem::take(&mut self.kept_layers),
            ..Self::usual(frame)
        };
        self.trim(frame);
    }

    pub fn layer_start(&self, n: usize) -> u32 {
        match n {
            0 | 1 => 0,
            _ => (0..n - 2).fold(self.expanded_len(), |at, i| {
                at + self.layers.get(i).map_or(1, Grade::expanded_len)
            }),
        }
    }

    fn expanded_len(&self) -> u32 {
        match self.has_compound() {
            true => expand_compounds(self.own(), 0).last(),
            false => self.last(),
        }
    }

    pub fn ends_mut(&mut self) -> impl Iterator<Item = &mut Option<GradeLink>> {
        std::iter::once(&mut self.output).chain(self.alpha.as_mut().map(|a| &mut a.link))
    }

    fn has_compound(&self) -> bool {
        self.nodes
            .iter()
            .any(|d| matches!(d.tool, GradeTool::Compound { .. }))
            || self.layers.iter().any(Grade::has_compound)
    }

    pub fn stacked(&self) -> Cow<'_, Grade> {
        if self.layers.is_empty() && !self.has_compound() {
            return Cow::Borrowed(self);
        }
        let mut whole = expand_compounds(self.own(), 0);
        for layer in &self.layers {
            let layer = expand_compounds(layer.clone(), 0);
            let (start, below) = (whole.last(), whole.output);
            let moved = |l: GradeLink| match l.node {
                0 => below,
                n => Some(GradeLink {
                    node: n + start,
                    ..l
                }),
            };
            whole.nodes.extend(layer.nodes.iter().map(|d| GradeNode {
                inputs: d.inputs.iter().map(|l| l.and_then(moved)).collect(),
                key_from: d.key_from.and_then(moved),
                ..d.clone()
            }));
            if let Some(a) = layer.alpha {
                whole.alpha = Some(AlphaOutput {
                    link: a.link.and_then(moved),
                });
            }
            whole.output = layer.output.and_then(moved);
        }
        Cow::Owned(whole)
    }

    pub fn node(&self, number: u32) -> Option<&GradeNode> {
        self.nodes.get((number as usize).checked_sub(1)?)
    }

    pub fn stacked_node(&self, layer: usize, node: u32) -> u32 {
        let base = self.layer_start(layer);
        let target = match layer {
            0 | 1 => self,
            _ => match self.layers.get(layer - 2) {
                Some(l) => l,
                None => return base + node,
            },
        };
        if !target.has_compound() {
            return base + node;
        }
        let mut at = base;
        for (i, d) in target.nodes.iter().enumerate() {
            let k = i as u32 + 1;
            if k == node {
                return at + 1;
            }
            at += match &d.tool {
                GradeTool::Compound { grade } => {
                    if d.on {
                        let sub = expand_compounds(grade.stacked().into_owned(), 1);
                        if sub.output.is_some() { sub.last() } else { 0 }
                    } else {
                        0
                    }
                }
                _ => 1,
            };
        }
        base + node
    }

    pub fn node_mut(&mut self, number: u32) -> Option<&mut GradeNode> {
        self.nodes.get_mut((number as usize).checked_sub(1)?)
    }

    pub fn corrector(&self, number: u32) -> Option<&Corrector> {
        match &self.node(number)?.tool {
            GradeTool::Corrector(c) => Some(c),
            _ => None,
        }
    }

    pub fn last(&self) -> u32 {
        self.nodes.len() as u32
    }
}

fn expand_compounds(g: Grade, depth: usize) -> Grade {
    if depth >= 16
        || !g
            .nodes
            .iter()
            .any(|d| matches!(d.tool, GradeTool::Compound { .. }))
    {
        return g;
    }
    enum Mapped {
        Single(u32),
        Bypass(Option<GradeLink>),
        Expanded {
            start: u32,
            output: Option<GradeLink>,
            in_link: Option<GradeLink>,
            nodes: Vec<GradeNode>,
        },
    }
    let mut mapped: Vec<Mapped> = Vec::with_capacity(g.nodes.len());
    let mut next_id = 1u32;
    for d in &g.nodes {
        match &d.tool {
            GradeTool::Compound { grade: inner } => {
                let in_link = d.inputs.first().copied().flatten();
                if !d.on {
                    mapped.push(Mapped::Bypass(in_link));
                } else {
                    let sub = expand_compounds(inner.stacked().into_owned(), depth + 1);
                    if sub.nodes.is_empty() || sub.output.is_none() {
                        mapped.push(Mapped::Bypass(in_link));
                    } else {
                        let start = next_id - 1;
                        next_id += sub.nodes.len() as u32;
                        mapped.push(Mapped::Expanded {
                            start,
                            output: sub.output,
                            in_link,
                            nodes: sub.nodes,
                        });
                    }
                }
            }
            _ => {
                let id = next_id;
                next_id += 1;
                mapped.push(Mapped::Single(id));
            }
        }
    }
    fn resolve(mapped: &[Mapped], link: Option<GradeLink>, hops: usize) -> Option<GradeLink> {
        let l = link?;
        if l.node == 0 || hops >= mapped.len() + 2 {
            return Some(l);
        }
        match mapped.get((l.node - 1) as usize)? {
            Mapped::Single(id) => Some(GradeLink { node: *id, ..l }),
            Mapped::Bypass(src) => resolve(mapped, *src, hops + 1),
            Mapped::Expanded {
                start,
                output,
                in_link,
                ..
            } => {
                let out = (*output)?;
                if out.node == 0 {
                    resolve(mapped, *in_link, hops + 1)
                } else {
                    Some(GradeLink {
                        node: out.node + start,
                        output: out.output,
                        key: l.key,
                        made: l.made,
                    })
                }
            }
        }
    }
    let mut flat_nodes: Vec<GradeNode> = Vec::with_capacity(next_id as usize - 1);
    for (d, m) in g.nodes.iter().zip(&mapped) {
        match m {
            Mapped::Single(_) => {
                flat_nodes.push(GradeNode {
                    inputs: d.inputs.iter().map(|&l| resolve(&mapped, l, 0)).collect(),
                    key_from: resolve(&mapped, d.key_from, 0),
                    ..d.clone()
                });
            }
            Mapped::Bypass(_) => {}
            Mapped::Expanded {
                start,
                in_link,
                nodes,
                ..
            } => {
                let resolved_in = resolve(&mapped, *in_link, 0);
                let remap_inner = |l: Option<GradeLink>| match l? {
                    l if l.node == 0 => resolved_in,
                    l => Some(GradeLink {
                        node: l.node + start,
                        ..l
                    }),
                };
                for sub_d in nodes {
                    flat_nodes.push(GradeNode {
                        inputs: sub_d.inputs.iter().map(|&l| remap_inner(l)).collect(),
                        key_from: remap_inner(sub_d.key_from),
                        ..sub_d.clone()
                    });
                }
            }
        }
    }
    Grade {
        nodes: flat_nodes,
        output: resolve(&mapped, g.output, 0),
        alpha: g.alpha.map(|a| AlphaOutput {
            link: resolve(&mapped, a.link, 0),
        }),
        layers: Vec::new(),
        kept_layers: Vec::new(),
    }
}

/// A node of a grade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeNode {
    #[serde(flatten)]
    pub tool: GradeTool,
    /// What comes into each input, in order, or null for nothing. A
    /// corrector and a splitter have one input, an RGB input. A combiner
    /// has three: red, green and blue. A mixer has one or more. The inputs
    /// of a key mixer are key inputs.
    pub inputs: Vec<Option<GradeLink>>,
    /// Off, a corrector passes on the picture that comes into it, and a
    /// layer mixer mixes in `normal`. A parallel mixer mixes the same way
    /// off and on. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// Its place in the node editor, `[x, y]` in node widths across and
    /// node heights down.
    pub place: [f64; 2],
    /// The label above the node in the node editor. Left out when it has
    /// none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The keyframes of a corrector or a key mixer, in the order of their
    /// frames, one at most on a frame. Each holds every value of the node
    /// but its windows, which have keyframes of their own. Before the first
    /// keyframe, the node has its own values. Left out when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<GradeKey>,
    /// Its keyframes have held different values since its first keyframe
    /// came. The node editor then shows a keyframe badge. Left out when
    /// not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
    /// How the key of a corrector or a key mixer goes out. The other
    /// mixers have none. Left out at its usual value.
    #[serde(default, skip_serializing_if = "KeyOutput::is_usual")]
    pub key: KeyOutput,
    /// What comes into the key input of a corrector. Left out when nothing
    /// comes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_from: Option<GradeLink>,
    /// How the key input of a corrector takes the key that comes in. Left
    /// out at its usual value.
    #[serde(default, skip_serializing_if = "KeyInput::is_usual")]
    pub key_input: KeyInput,
    /// The qualifier of a corrector. Left out at its usual value.
    #[serde(default, skip_serializing_if = "Qualifier::is_usual")]
    pub qualifier: Qualifier,
    /// A locked node keeps its grade: the values, the keyframes and the
    /// Key Output of a corrector, and the kind and mode of a mixer. It can
    /// still go, move, switch off and on, and take links. Left out when
    /// not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Auto-Keyframe of a corrector or a key mixer: a change to the node
    /// on a frame where it has no keyframe first adds a Dynamic keyframe
    /// there. That keyframe holds the values that the picture has on its
    /// frame. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_key: bool,
    /// The windows of a corrector, in the order of the window list. They
    /// make the key of the corrector. A corrector has a linear, a circle, a
    /// polygon and a gradient window first, off at first, which stay. The
    /// windows that `grade.window.add` adds come after them. A mixer has
    /// none, and leaves it out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<GradeWindow>,
    /// The Magic Mask of a corrector. Left out when it has no clicks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic_mask: Option<MagicMask>,
    /// The effect in a corrector. It runs before the corrector's primary
    /// adjustments and curves, and its result blends with the node's key.
    /// Left out when the node has no effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<Effect>,
    /// The number of the shared node that this corrector is a copy of.
    /// Left out when it is not a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<u64>,
}

impl GradeNode {
    pub fn corrector(input: Option<GradeLink>, place: [f64; 2], frame: [f64; 2]) -> Self {
        Self {
            tool: GradeTool::Corrector(Box::default()),
            inputs: vec![input],
            on: true,
            place,
            label: String::new(),
            keys: Vec::new(),
            animated: false,
            key: KeyOutput::default(),
            key_from: None,
            key_input: KeyInput::default(),
            qualifier: Qualifier::default(),
            locked: false,
            auto_key: false,
            windows: GradeWindow::fixed(frame),
            magic_mask: None,
            effect: None,
            shared: None,
        }
    }

    pub fn shared_part(&self) -> Self {
        Self {
            inputs: Vec::new(),
            place: [0.0; 2],
            key_from: None,
            magic_mask: None,
            shared: None,
            ..self.clone()
        }
    }

    pub fn take_shared(&mut self, part: &Self) {
        let mut d = Self {
            inputs: std::mem::take(&mut self.inputs),
            place: self.place,
            key_from: self.key_from,
            magic_mask: self.magic_mask.take(),
            shared: self.shared,
            ..part.clone()
        };
        std::mem::swap(self, &mut d);
    }

    pub fn mixer(tool: GradeTool, inputs: Vec<Option<GradeLink>>, place: [f64; 2]) -> Self {
        Self {
            tool,
            inputs,
            on: true,
            place,
            label: String::new(),
            keys: Vec::new(),
            animated: false,
            key: KeyOutput::default(),
            key_from: None,
            key_input: KeyInput::default(),
            qualifier: Qualifier::default(),
            locked: false,
            auto_key: false,
            windows: Vec::new(),
            magic_mask: None,
            effect: None,
            shared: None,
        }
    }

    pub fn links(&self) -> impl Iterator<Item = GradeLink> + '_ {
        self.inputs.iter().flatten().copied().chain(self.key_from)
    }

    pub fn takes_keys(&self) -> bool {
        matches!(self.tool, GradeTool::KeyMixer { .. })
    }

    pub fn takes_keyframes(&self) -> bool {
        matches!(
            self.tool,
            GradeTool::Corrector(_) | GradeTool::KeyMixer { .. }
        )
    }

    pub fn is_animated(&self) -> bool {
        let own = |k: &GradeKey| match &self.tool {
            GradeTool::Corrector(c) => k.values != **c,
            GradeTool::KeyMixer { mix } => k.mix != *mix,
            _ => false,
        };
        let changes = |k: &GradeKey| {
            own(k)
                || k.key != self.key
                || k.key_input != self.key_input
                || k.qualifier != self.qualifier
        };
        let keyed = |w: &GradeWindow| w.keys.iter().any(|k| k.window != w.untracked());
        (!self.keys.is_empty() && (self.animated || self.keys.iter().any(changes)))
            || self.windows.iter().any(keyed)
            || self.effect.as_ref().is_some_and(Effect::has_keys)
    }
}

/// A window of a corrector. The windows that are on make the key of the
/// corrector: the windows of one shape join first, then the shapes, in
/// the order circle, linear, polygon, curve, gradient. A mask takes its key away
/// from the key of the others. The place of a window is in pixels of the
/// timeline frame, from its middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeWindow {
    #[serde(flatten)]
    pub shape: WindowShape,
    /// Off, the window is not in the key. The first windows of a corrector
    /// are off at first, and an added window is on. Left out when on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
    /// The name in the window list. Left out when it has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The window gives 1 minus its key. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// The window takes its key away from the key of the other windows,
    /// and alone gives 1 minus its key. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mask: bool,
    /// From 0. Up to 50, the shape grows to its usual size. Above 50, it
    /// grows by 0.06 of that size a step, a circle by 0.08. Usual: 50.
    pub size: f64,
    /// From 0 to 100. Above 50 the shape is wider, and below 50 it is
    /// taller. A linear window and a circle only. Usual: 50.
    pub aspect: f64,
    /// To the right by 81.92 pixels of the timeline a step. Usual: 50.
    pub pan: f64,
    /// Up by 81.92 pixels of the timeline a step. Usual: 50.
    pub tilt: f64,
    /// Degrees, clockwise. Usual: 0.
    pub rotate: f64,
    /// The share of the key of the window, from 0 to 100. Usual: 100.
    pub opacity: f64,
    /// Where the picture under the window moves. The key of the window
    /// moves with it. Only the `windows` of a node have it, and a gradient
    /// has none. Left out when the window has no track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<WindowTrack>,
    /// A tracked motion path on a clip that this window follows. Only the
    /// `windows` of a node have it, and a gradient has none. Left out when the
    /// window follows no path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow: Option<PathFollow>,
    /// The keyframes of Frame mode, by frame. Each adds to the window
    /// values on its frame. Between two keyframes, the change blends
    /// linearly. Before the first and after the last, it holds. With `keys`,
    /// they make one list: each `keys` entry holds its own window there, and
    /// next to a Frame mode keyframe the window blends linearly. Only the
    /// `windows` of a node have them. Left out when the window has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<WindowMove>,
    /// The keyframes of the window, in the order of their frames, one at
    /// most on a frame. Before the first keyframe, the window has its own
    /// values. Only the `windows` of a node have them. Left out when it has
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<WindowKey>,
    /// Auto-Keyframe of the window: a change to it on a frame where it has
    /// no keyframe first adds a Dynamic keyframe there. Only the `windows`
    /// of a node have it. Left out when off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_key: bool,
}

/// A keyframe of a window: the window values on one frame. The numbers
/// blend as the values of a corrector do. `on`, `invert`, `mask` and `name`
/// change on the frame of the next keyframe, and so do the points of a
/// list of another length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowKey {
    /// On a clip, the source frame, counted as the `frame` of a `Keyframe`
    /// is. On the timeline grade, the frame of the timeline.
    pub frame: i64,
    pub kind: GradeKeyKind,
    /// How the blend to the next keyframe starts, as the `start` of a
    /// `GradeKey`.
    pub start: u8,
    /// How the blend to the next keyframe ends, as the `end` of a
    /// `GradeKey`.
    pub end: u8,
    /// The window on this frame, with no `track`, `moves`, `keys` or
    /// `auto_key`.
    pub window: GradeWindow,
    /// A mark of Add EDL Marks on Tracks, as the `edl` of a `GradeKey`.
    /// Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edl: bool,
}

/// A keyframe of Frame mode: what it adds to the window values on its frame.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowMove {
    /// The source frame, counted as the `frame` of a `GradeKey` is.
    pub frame: i64,
    pub size: f64,
    pub aspect: f64,
    pub pan: f64,
    pub tilt: f64,
    pub rotate: f64,
    pub opacity: f64,
    /// What it adds to the `soft` values of the shape, in their order. Left
    /// out when it adds to none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub soft: Vec<f64>,
    /// What it adds to the `inside` softness of a polygon or a curve.
    pub inside: f64,
    /// What it adds to the `outside` softness of a polygon or a curve.
    pub outside: f64,
    /// What it adds to each point of the shape, in the order of `points`. A
    /// point of a curve counts as three: its in handle, the point and its
    /// out handle. A shape with another number of points takes none of
    /// them. Left out when it moves none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<[f64; 2]>,
}

/// The track of a window: one matrix for each frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowTrack {
    /// The source frame of the first matrix, counted as the `frame` of a
    /// `GradeKey` is.
    pub first: i64,
    /// One matrix for each frame from `first` on: 3 by 3, row by row. It
    /// moves a place of the window to its place on that frame. A place is
    /// in pixels of the timeline, x to the right and y up from the place of
    /// a window at `pan` 50 and `tilt` 50. Null for a frame with no data:
    /// that frame blends the matrices next to it linearly, number by number.
    /// The first and the last are not null. A frame before `first` takes the
    /// first matrix, and a frame after the last takes the last. From 1 to
    /// 1000000 matrices.
    pub matrices: Arc<Vec<Option<[f64; 9]>>>,
}

pub type CurvePoint = [[f64; 2]; 3];

/// The shape of a window, with its softness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum WindowShape {
    /// A shape with four corners. A new one is a rectangle, 0.4 of the
    /// frame wide and 0.4 of the frame high at size 50.
    Linear {
        /// The softness of the left, the top, the right and the bottom
        /// side: 16 pixels of the timeline a step. Usual: 1.25 each.
        soft: [f64; 4],
        /// The corners `[x, y]`: bottom left, top left, top right and
        /// bottom right, in frame widths and frame heights from the middle
        /// of the window, y up. Size, Aspect and Rotate act about their
        /// mean. A new linear window has them at 0.2 of the frame.
        points: [[f64; 2]; 4],
    },
    /// A round shape with a radius of 0.15 of the frame width at size 50.
    Circle {
        /// The softness of the edge: 16 pixels of the timeline a step. A
        /// new circle gets 0.015 of the frame diagonal.
        soft: f64,
    },
    /// A shape with straight sides.
    Polygon {
        /// The corners `[x, y]`, in frame widths and frame heights from the
        /// middle of the window, y up. A new polygon has its corners at
        /// 0.25 of the frame.
        points: Vec<[f64; 2]>,
        /// The softness inside the edge: 0.04 of the frame diagonal a step.
        /// Usual: 0.
        inside: f64,
        /// The softness outside the edge: 0.04 of the frame diagonal a
        /// step. Usual: 0.
        outside: f64,
    },
    /// A shape with curved sides: a closed path of cubic Bezier segments.
    Curve {
        /// The points, each `[in handle, point, out handle]`, each `[x, y]`
        /// in frame widths and frame heights from the middle of the window,
        /// y up. A segment goes from a point by its out handle and the in
        /// handle of the next point. The last point joins the first. A new
        /// curve has no points.
        points: Vec<CurvePoint>,
        /// A blur of the edge: 0.005 of the frame height a step. Usual: 0.
        soft: f64,
        /// The softness inside the edge: 0.001414 of the frame width a
        /// step. Usual: 0.
        inside: f64,
        /// The softness outside the edge: 0.004243 of the frame width a
        /// step. Usual: 0.
        outside: f64,
        /// The inner softness point of each point, as a move `[x, y]` from
        /// that point, in the units of `points`. Left out while `inside`
        /// gives the inner edge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        inner: Option<Vec<[f64; 2]>>,
        /// The outer softness point of each point, as `inner`. Left out
        /// while `outside` gives the outer edge.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outer: Option<Vec<[f64; 2]>>,
    },
    /// A line through the middle of the window. The key is 1 above it and
    /// goes to 0 below it.
    Gradient {
        /// The softness below the line: 100 pixels of the timeline a step.
        /// Usual: 2.
        soft: f64,
    },
}

/// The shape of a new window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowKind {
    Linear,
    Circle,
    Polygon,
    Curve,
    Gradient,
}

impl WindowKind {
    pub const ALL: [Self; 5] = [
        Self::Linear,
        Self::Circle,
        Self::Polygon,
        Self::Curve,
        Self::Gradient,
    ];
}

impl WindowShape {
    pub fn kind(&self) -> WindowKind {
        match self {
            Self::Linear { .. } => WindowKind::Linear,
            Self::Circle { .. } => WindowKind::Circle,
            Self::Polygon { .. } => WindowKind::Polygon,
            Self::Curve { .. } => WindowKind::Curve,
            Self::Gradient { .. } => WindowKind::Gradient,
        }
    }
}

impl GradeWindow {
    pub fn new(kind: WindowKind, [w, h]: [f64; 2]) -> Self {
        let shape = match kind {
            WindowKind::Linear => WindowShape::Linear {
                soft: [1.25; 4],
                points: [[-0.2, -0.2], [-0.2, 0.2], [0.2, 0.2], [0.2, -0.2]],
            },
            WindowKind::Circle => WindowShape::Circle {
                soft: 0.015 * w.hypot(h) / 16.0,
            },
            WindowKind::Polygon => WindowShape::Polygon {
                points: vec![[-0.25, -0.25], [-0.25, 0.25], [0.25, 0.25], [0.25, -0.25]],
                inside: 0.0,
                outside: 0.0,
            },
            WindowKind::Curve => WindowShape::Curve {
                points: Vec::new(),
                soft: 0.0,
                inside: 0.0,
                outside: 0.0,
                inner: None,
                outer: None,
            },
            WindowKind::Gradient => WindowShape::Gradient { soft: 2.0 },
        };
        Self {
            shape,
            on: true,
            name: String::new(),
            invert: false,
            mask: false,
            size: 50.0,
            aspect: 50.0,
            pan: 50.0,
            tilt: 50.0,
            rotate: 0.0,
            opacity: 100.0,
            track: None,
            follow: None,
            moves: Vec::new(),
            keys: Vec::new(),
            auto_key: false,
        }
    }

    pub(crate) fn fixed(frame: [f64; 2]) -> Vec<Self> {
        WindowKind::ALL
            .map(|kind| Self {
                on: false,
                ..Self::new(kind, frame)
            })
            .into()
    }
}

/// The key that a corrector or a key mixer gives out. A corrector with no
/// window, no qualifier and no key input has the key 1 everywhere. The key
/// out is `gain` times the key plus `offset`, or 1 minus that with
/// `invert`, kept from 0 to 1. The corrector changes its input by that
/// share of its change. A layer mixer puts the whole change of the
/// corrector over the inputs before it, by that share.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyOutput {
    /// From 0 to 2. Usual: 1.
    pub gain: f64,
    /// From -1 to 1. Usual: 0.
    pub offset: f64,
    /// Usual: off.
    pub invert: bool,
}

impl Default for KeyOutput {
    fn default() -> Self {
        Self {
            gain: 1.0,
            offset: 0.0,
            invert: false,
        }
    }
}

impl KeyOutput {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn of(&self, key: f64) -> f64 {
        scaled_key((self.gain, self.offset, self.invert), key).clamp(0.0, 1.0)
    }
}

pub(super) fn scaled_key((gain, offset, invert): (f64, f64, bool), key: f64) -> f64 {
    let v = gain * key + offset;
    if invert { 1.0 - v } else { v }
}

/// The Magic Mask of a corrector. Clicks on a person or a thing make a
/// mask of that subject on the frame of the clicks. The mask, the windows
/// and the qualifier of the corrector make its key together: the key is
/// where all of them are. On a frame with no map, the mask is empty.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MagicMask {
    /// The clicks, in the order that they came. With no click, the mask
    /// keeps only Invert Mask, Quality and the Matte Finesse.
    pub clicks: Vec<MaskClick>,
    /// Invert Mask: the mask is where the subjects are not. Left out when
    /// off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
    /// Quality: the model that makes the maps. Left out for `faster`.
    #[serde(default, skip_serializing_if = "MaskQuality::is_usual")]
    pub quality: MaskQuality,
    /// Matte Finesse: the changes of the mask after the maps. Left out when
    /// all its values are the defaults.
    #[serde(default, skip_serializing_if = "MaskFinesse::is_usual")]
    pub finesse: MaskFinesse,
    /// The reference frame: the frame of the first click on the mask when
    /// it had no click. Tracks start on it. It stays after a delete of that
    /// click. Left out before the first click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<i64>,
    /// The first and the last frame that the tracks reached. Left out
    /// before a track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracked: Option<[i64; 2]>,
    /// The first and the last tracked frame whose maps are current. The
    /// other tracked frames need a track again. Left out when no tracked
    /// frame is current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<[i64; 2]>,
    /// One map for each subject on each frame that has clicks of it that
    /// are on, and on each frame that a track of it reached. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub maps: Vec<MaskMap>,
    /// The paint strokes, in the order that they came, 256 at most. Each
    /// acts on its frame only, after the maps and before the Matte Finesse.
    /// Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<MaskStroke>,
}

/// A paint stroke of a Magic Mask: a line with round ends and a hard edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskStroke {
    /// The source frame of the stroke, counted as the `frame` of a
    /// `GradeKey` is.
    pub frame: i64,
    /// The points of its middle line, 1 to 2048, each `[x, y]` from 0 to 1
    /// across and down the frame. One point gives a round dot.
    pub points: Vec<[f64; 2]>,
    /// Its width, from 0 to 1, as a part of the frame width. A stroke is at
    /// least one pixel wide.
    pub width: f64,
    /// A Subtract Paint Stroke: the mask is 0 under it. Left out for an Add
    /// Paint Stroke, under which the mask is 1.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subtract: bool,
}

impl MagicMask {
    pub fn stale(&self) -> impl Iterator<Item = i64> + '_ {
        let [a, b] = self.tracked.unwrap_or([1, 0]);
        let current = self.current;
        (a..=b).filter(move |f| current.is_none_or(|[c, d]| !(c..=d).contains(f)))
    }
}

/// The Quality of a Magic Mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskQuality {
    /// A looser mask, made quickly by SAM 2.1 tiny.
    #[default]
    Faster,
    /// More detail, made by SAM 2.1 large.
    Better,
}

impl MaskQuality {
    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// The Matte Finesse of a Magic Mask. Mode works first, then Blur Radius,
/// then In/Out Ratio, then Black Clip and White Clip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskFinesse {
    /// Mode: what Radius does to the edge of the mask.
    pub mode: MorphMode,
    /// Shape: the shape that the edge moves by.
    pub shape: MorphShape,
    /// Radius: how many pixels of the timeline frame the edge moves, from 0
    /// to 5. 0 for no change.
    pub radius: u32,
    /// Iterations: how many times Mode works, from 1 to 30.
    pub iterations: u32,
    /// Blur Radius: a blur of the mask, from 0 to 2000. 0 for none.
    pub blur_radius: f64,
    /// In/Out Ratio, from -100 to 100. Below 0 the soft edge goes toward 0,
    /// as Black Clip does. Above 0 it goes toward 1, as White Clip does.
    pub in_out_ratio: f64,
    /// Black Clip, from 0 to 100: the values below it go to 0, and the
    /// others spread out to 1.
    pub black_clip: f64,
    /// White Clip, from 0 to 100: the values above it go to 1, and the
    /// others spread out from 0.
    pub white_clip: f64,
}

impl Default for MaskFinesse {
    fn default() -> Self {
        Self {
            mode: MorphMode::Shrink,
            shape: MorphShape::Circle,
            radius: 0,
            iterations: 1,
            blur_radius: 0.0,
            in_out_ratio: 0.0,
            black_clip: 0.0,
            white_clip: 100.0,
        }
    }
}

impl MaskFinesse {
    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// What the Radius of a Matte Finesse does to the edge of a mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MorphMode {
    /// The mask gets smaller: each value is the lowest under the shape.
    Shrink,
    /// The mask gets larger: each value is the highest under the shape.
    Grow,
    /// Shrink, then Grow: small light parts go.
    Opening,
    /// Grow, then Shrink: small dark holes go.
    Closing,
}

/// The shape that the edge of a mask moves by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MorphShape {
    /// A square of side 2 × Radius + 1.
    Square,
    /// The pixels no more than Radius from the middle.
    Circle,
    /// The pixels whose steps across and down add up to no more than
    /// Radius.
    Diamond,
}

/// A click of the Magic Mask.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskClick {
    /// The source frame of the click, counted as the `frame` of a
    /// `GradeKey` is.
    pub frame: i64,
    /// The place of the click, `[x, y]`, from 0 to 1 across and down the
    /// frame.
    pub at: [f64; 2],
    /// A negative click takes the part under it away from its subject.
    /// Left out for a positive click.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negative: bool,
    /// The subject of the click, from 1. The mask is all the subjects
    /// together.
    pub subject: u32,
    /// Off, the click does not act. Left out when on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub on: bool,
}

/// The map of one subject on one frame. The model gives 256 by 256 values
/// over the frame. The mask is where these values, scaled to the frame
/// size, are above 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MaskMap {
    /// The source frame of the map.
    pub frame: i64,
    /// The subject of the map.
    pub subject: u32,
    /// The name of the map in the mask store of the cache folder.
    pub name: String,
    /// The frame of the clicks that a track carried to this frame. Left
    /// out for a map of the clicks on its own frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<i64>,
}

/// A keyframe of a corrector or a key mixer: every value of the node on
/// one frame, but the windows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GradeKey {
    /// On a clip, the source frame, counted as the `frame` of a `Keyframe`
    /// is. On the timeline grade, the frame of the timeline.
    pub frame: i64,
    pub kind: GradeKeyKind,
    /// How the blend to the next keyframe starts, from 0 to 10. 0 holds
    /// the values up to the next keyframe. 1 starts at one speed. 2 to 6
    /// start slowly, and 7 to 10 start fast.
    pub start: u8,
    /// How the blend to the next keyframe ends, from 0 to 10. 0 holds the
    /// values up to the next keyframe. 1 ends at one speed. 2 to 6 end
    /// slowly, and 7 to 10 end fast.
    pub end: u8,
    /// The values of a corrector on this frame. Left out at their usual
    /// values, and on a key mixer.
    #[serde(default, skip_serializing_if = "Corrector::is_usual")]
    pub values: Corrector,
    /// The Key Output of the node on this frame. Gain and offset blend as
    /// the values do. Invert changes on the frame of the next keyframe.
    /// Left out at its usual value.
    #[serde(default, skip_serializing_if = "KeyOutput::is_usual")]
    pub key: KeyOutput,
    /// The Key Input of a corrector on this frame. Gain, offset and the
    /// blur blend as the values do. Invert and mask change on the frame of
    /// the next keyframe. Left out at its usual value, and on a key mixer.
    #[serde(default, skip_serializing_if = "KeyInput::is_usual")]
    pub key_input: KeyInput,
    /// The qualifier of a corrector on this frame. The numbers blend as the
    /// values do. The mode, the switches, `invert`, `key_invert` and `mask`
    /// change on the frame of the next keyframe. Left out at its usual
    /// value, and on a key mixer.
    #[serde(default, skip_serializing_if = "Qualifier::is_usual")]
    pub qualifier: Qualifier,
    /// How each input of a key mixer takes its key on this frame, in the
    /// order of the inputs. Gain and offset blend as the values do. Invert
    /// and matte change on the frame of the next keyframe. A corrector
    /// leaves it out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix: Vec<KeyMix>,
    /// A mark of Add EDL Marks on Tracks, on an edit of the timeline.
    /// Delete EDL Marks on Tracks removes only these marks. Left out when
    /// not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edl: bool,
}

/// What a keyframe does up to the next keyframe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GradeKeyKind {
    /// Its values stay. The next keyframe changes them on its frame.
    Static,
    /// Its values blend into the values of the next keyframe, as its
    /// `start` and `end` shape the blend.
    #[default]
    Dynamic,
}

/// The `start` and `end` of each new keyframe of a grade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DynamicsProfile {
    /// From 0 to 10, as a keyframe's `start`.
    pub start: u8,
    /// From 0 to 10, as a keyframe's `end`.
    pub end: u8,
}

impl Default for DynamicsProfile {
    fn default() -> Self {
        Self { start: 1, end: 1 }
    }
}

impl DynamicsProfile {
    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::default()
    }
}

/// What a node of a grade does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum GradeTool {
    /// A primary correction of the picture on its input.
    Corrector(Box<Corrector>),
    /// It adds the change of each input to the picture that all inputs come
    /// from: the nearest node on the path of each input, or the source. An
    /// input that is that picture itself adds nothing.
    ParallelMixer,
    /// Each input goes over the mix of the inputs before it with `mode`, as
    /// a clip goes over the tracks below it. With `normal`, the last input
    /// shows.
    LayerMixer {
        /// How each input mixes with the inputs before it. Usual: `normal`.
        #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
        mode: BlendMode,
    },
    /// It mixes the keys of its inputs into one key at its key output. The
    /// inputs in Mask add first, in input order. Then each input in Matte
    /// limits the mix. `key` of the node acts on the mix. A key mixer takes
    /// no picture and gives none.
    KeyMixer {
        /// How each input takes its key, one for each input, in input
        /// order.
        mix: Vec<KeyMix>,
    },
    /// It splits the picture on its one input into its channels. RGB
    /// output 0 gives red, 1 green and 2 blue, each as a gray picture: R, G
    /// and B are that channel. It has no key input and no key output.
    Splitter,
    /// It joins three pictures into one: red from input 0, green from
    /// input 1 and blue from input 2. The alpha comes from the first input
    /// that has a link. An input with no link gives 0 to its channel. At
    /// least one input needs a link. It has no key input or key output.
    Combiner,
    /// It gives the picture of a file on each frame of the clip. It has no
    /// input. Its RGB output gives the colors of the file. Its key outputs
    /// give the alpha (`output` 0), red (1), green (2) and blue (3) of the
    /// file. The picture fits into the frame, in the middle, and each
    /// output is 0 outside the picture. On a clip frame, the matte frame
    /// follows its timing (`Offset`, `Loop` and `Freeze`) from the source
    /// frame of the clip, counted from the first frame of its file. Only
    /// a clip grade has it.
    Matte(MatteNode),
    /// A compound node holding a self-contained node graph. Its input feeds
    /// the inner graph's source and its output gives the inner graph's output.
    Compound {
        /// The self-contained node graph inside the compound node.
        grade: Box<Grade>,
    },
}

/// Frame timing of a matte node. Each field is left out at its usual value.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct MatteTiming {
    /// Whole frames added to the clip source frame, or the held frame when
    /// `freeze` is on. Usual: 0.
    #[serde(default, skip_serializing_if = "MatteTiming::is_zero")]
    pub offset: i64,
    /// Wrap frames outside the matte length modulo its frame count. Off,
    /// frames outside the matte give 0 on every output. Usual: on.
    #[serde(
        rename = "loop",
        default = "MatteTiming::loops",
        skip_serializing_if = "Clone::clone"
    )]
    pub loop_matte: bool,
    /// Hold the frame at `offset` on every frame of the clip. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub freeze: bool,
}

impl Default for MatteTiming {
    fn default() -> Self {
        Self {
            offset: 0,
            loop_matte: true,
            freeze: false,
        }
    }
}

impl MatteTiming {
    fn is_zero(v: &i64) -> bool {
        *v == 0
    }

    fn loops() -> bool {
        true
    }

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn frame_at(&self, source: i64, frames: i64) -> Option<i64> {
        let frames = frames.max(1);
        let raw = match self.freeze {
            true => self.offset,
            false => source.saturating_add(self.offset),
        };
        match self.loop_matte {
            true => Some(raw.rem_euclid(frames)),
            false => (0..frames).contains(&raw).then_some(raw),
        }
    }
}

/// Transform of an unlocked matte node. Each field is left out at its usual value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatteTransform {
    /// Horizontal shift in 1/4096 of the frame width; positive moves right.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pan: f64,
    /// Vertical shift in 1/4096 of the frame height; positive moves up.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tilt: f64,
    /// Uniform scale about the middle of the frame, from 0.25 to 4. Usual: 1.
    #[serde(
        default = "MatteTransform::unit",
        skip_serializing_if = "MatteTransform::is_unit"
    )]
    pub zoom: f64,
    /// Degrees the matte turns clockwise about the middle of the frame.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotate: f64,
    /// Horizontal scale about the middle of the frame, from 0.25 to 4.
    /// Usual: 1.
    #[serde(
        default = "MatteTransform::unit",
        skip_serializing_if = "MatteTransform::is_unit"
    )]
    pub width: f64,
    /// Vertical scale about the middle of the frame, from 0.25 to 4.
    /// Usual: 1.
    #[serde(
        default = "MatteTransform::unit",
        skip_serializing_if = "MatteTransform::is_unit"
    )]
    pub height: f64,
    /// Mirror the matte left to right. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    /// Turn the matte upside down. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
}

impl Default for MatteTransform {
    fn default() -> Self {
        Self {
            pan: 0.0,
            tilt: 0.0,
            zoom: 1.0,
            rotate: 0.0,
            width: 1.0,
            height: 1.0,
            flip_horizontal: false,
            flip_vertical: false,
        }
    }
}

impl MatteTransform {
    const PAN_UNIT: f64 = 4096.0;
    pub const SCALE: (f64, f64) = Sizing::SCALE;
    pub const REACH: f64 = Sizing::REACH * Self::PAN_UNIT;

    fn unit() -> f64 {
        1.0
    }

    fn is_unit(v: &f64) -> bool {
        *v == 1.0
    }

    pub(crate) fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub fn as_sizing(&self) -> Sizing {
        Sizing {
            pan: self.pan / Self::PAN_UNIT,
            tilt: self.tilt / Self::PAN_UNIT,
            zoom: self.zoom,
            rotate: self.rotate,
            width: self.width,
            height: self.height,
            pitch: 0.0,
            yaw: 0.0,
            flip_horizontal: self.flip_horizontal,
            flip_vertical: self.flip_vertical,
        }
    }
}

/// The file of a matte node, how its alpha goes out, and its Key palette settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MatteNode {
    /// The pool item of the file: the clip's own item, a clip matte of it,
    /// or a timeline matte. While the item is out of the pool, or with no
    /// item, each output gives 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaId>,
    /// The alpha output gives the Rec. 709 luma of the colors. Off, it
    /// gives the alpha of the file, or 1 for a file with no alpha.
    pub lum: bool,
    /// On, the matte follows the clip's Edit transform and ignores
    /// `transform`. Off, the matte ignores the Edit transform and applies
    /// `transform`. Left out at its usual value (on).
    #[serde(default = "MatteNode::locked", skip_serializing_if = "Clone::clone")]
    pub lock: bool,
    /// Frame timing of the matte (`offset`, `loop`, `freeze`). Left out at
    /// its usual value.
    #[serde(default, skip_serializing_if = "MatteTiming::is_usual")]
    pub timing: MatteTiming,
    /// Transform applied when `lock` is off. Kept while `lock` is on. Left
    /// out at its usual value.
    #[serde(default, skip_serializing_if = "MatteTransform::is_usual")]
    pub transform: MatteTransform,
}

impl MatteNode {
    fn locked() -> bool {
        true
    }

    pub fn new(media: MediaId, lum: bool) -> Self {
        Self {
            media: Some(media),
            lum,
            lock: true,
            timing: MatteTiming::default(),
            transform: MatteTransform::default(),
        }
    }

    pub(crate) fn active_transform(&self) -> Option<MatteTransform> {
        (!self.lock).then_some(self.transform)
    }
}

impl GradeTool {
    pub fn is_mixer(&self) -> bool {
        !matches!(self, Self::Corrector(_))
    }

    pub fn matte(&self) -> Option<&MatteNode> {
        match self {
            Self::Matte(m) => Some(m),
            _ => None,
        }
    }

    pub fn compound(&self) -> Option<&Grade> {
        match self {
            Self::Compound { grade } => Some(grade),
            _ => None,
        }
    }

    pub(crate) fn compound_mut(&mut self) -> Option<&mut Grade> {
        match self {
            Self::Compound { grade } => Some(grade),
            _ => None,
        }
    }

    pub(crate) fn key_outputs(&self) -> u8 {
        match self {
            Self::Corrector(_) | Self::KeyMixer { .. } => 1,
            Self::Matte(_) => MATTE_KEYS,
            _ => 0,
        }
    }

    pub fn takes_inputs(&self) -> bool {
        matches!(
            self,
            Self::ParallelMixer | Self::LayerMixer { .. } | Self::KeyMixer { .. }
        )
    }

    pub fn outputs(&self) -> u8 {
        match self {
            Self::Splitter => SPLIT_OUTPUTS,
            _ => 1,
        }
    }
}

pub const SPLIT_OUTPUTS: u8 = 3;

pub const MATTE_KEYS: u8 = 4;

pub const COMBINER_INPUTS: usize = 3;

/// A primary correction: the numbers of the Primaries palette and the
/// Curves palette. Each value keeps its own channel order, `[red, green,
/// blue]`, with the master or the luma last where it has one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Corrector {
    /// Lift of red, green, blue and the master. Usual: 0.
    pub lift: [f64; 4],
    /// Gamma of red, green, blue and the master. Usual: 0.
    pub gamma: [f64; 4],
    /// Gain of red, green, blue and the master. Usual: 1.
    pub gain: [f64; 4],
    /// Offset of red, green and blue. Usual: 25.
    pub offset: [f64; 3],
    /// Contrast about the pivot, from 0 to 2. Usual: 1.
    pub contrast: f64,
    /// The pivot of the contrast, from 0 to 1. Usual: 0.435.
    pub pivot: f64,
    /// Saturation, from 0 (gray) to 100 (double). Usual: 50.
    pub saturation: f64,
    /// Hue, from 0 to 100. 0 and 100 turn the colors half around. Usual: 50.
    pub hue: f64,
    /// How much the luma stays, from 0 to 100. Usual: 100.
    pub lum_mix: f64,
    /// Warmer above 0 and cooler below, from -4000 to 4000. Usual: 0.
    pub temp: f64,
    /// More magenta above 0 and more green below, from -100 to 100. Usual: 0.
    pub tint: f64,
    /// Saturation that changes pale colors more, from -100 to 100. Usual: 0.
    pub color_boost: f64,
    /// Lighter or darker shadow areas, from -100 to 100. Usual: 0.
    pub shadows: f64,
    /// Lighter or darker highlight areas, from -100 to 100. Usual: 0.
    pub highlights: f64,
    /// More or less contrast of the midtone detail, from -100 to 100.
    /// Usual: 0.
    pub midtone_detail: f64,
    /// The Shadow wheel of the Log mode, red, green and blue. Usual: 0.
    pub log_shadow: [f64; 3],
    /// The Midtone wheel of the Log mode, red, green and blue. Usual: 0.
    pub log_midtone: [f64; 3],
    /// The Highlight wheel of the Log mode, red, green and blue. Usual: 0.
    pub log_highlight: [f64; 3],
    /// Where the Shadow range of the Log mode ends, above 0 and below
    /// `high_range`. Usual: 0.333.
    pub low_range: f64,
    /// Where the Highlight range of the Log mode starts, below 1. Usual:
    /// 0.55.
    pub high_range: f64,
    /// The Custom curves of red, green, blue and luma. Each curve is a list
    /// of points `[input, output]`, from 0 to 1, in the order of their
    /// inputs. The first point is the black point and the last point is the
    /// white point. A curve has 1024 points at most. Usual: `[0, 0]` and
    /// `[1, 1]`.
    pub curves: CustomCurves,
    /// Custom Bezier handle offsets of the Custom curves (`Editable Splines`).
    /// For each channel, either empty (automatic handles) or one
    /// `[[dx_in, dy_in], [dx_out, dy_out]]` pair per anchor in `curves`.
    /// Left out when all channels use automatic handles.
    #[serde(default, skip_serializing_if = "custom_handles_empty")]
    pub curve_handles: CustomCurveHandles,
    /// The Intensity of each Custom curve, red, green, blue and luma, from 0
    /// (no change) to 100 (the whole curve). Usual: 100.
    pub curve_intensity: [f64; 4],
    /// Soft Clip of the Custom curves for red, green and blue. Left out when
    /// all four parameters on every channel are at their defaults.
    #[serde(default, skip_serializing_if = "SoftClip::is_usual")]
    pub soft_clip: SoftClip,
    /// The Hue vs Hue curve: a list of points `[hue, rotate]`, with hues
    /// that go up. A hue is from 0 to below 1: 0 red, 1/6 yellow, 1/3
    /// green, 1/2 cyan, 2/3 blue and 5/6 magenta. The rotate is from -180
    /// to 180 degrees. The curve goes on past 1 to the first point. With no
    /// point, the curve changes nothing. Usual: no point.
    pub hue_vs_hue: Vec<[f64; 2]>,
    /// The Hue vs Sat curve: a list of points `[hue, saturation]`, with the
    /// hues of `hue_vs_hue`. The saturation is a gain from 0 to 2, 1 for no
    /// change. Usual: no point.
    pub hue_vs_sat: Vec<[f64; 2]>,
    /// The Hue vs Lum curve: a list of points `[hue, lum]`, with the hues of
    /// `hue_vs_hue`. The lum is a gain of the luma from 0 to 2, 1 for no
    /// change. Usual: no point.
    pub hue_vs_lum: Vec<[f64; 2]>,
    /// The Lum vs Sat curve: a list of points `[luma, saturation]`, with
    /// lumas from 0 to 1 that go up. The first point is at 0 and the last
    /// point at 1. The saturation is a gain from 0 to 2. Usual: `[0, 1]` and
    /// `[1, 1]`.
    pub lum_vs_sat: Vec<[f64; 2]>,
    /// The Sat vs Sat curve: a list of points `[saturation, gain]`, with
    /// saturations from 0 to 1 that go up. A primary or a secondary color
    /// has the saturation 1. The first point is at 0 and the last point is
    /// at 1. The gain of the saturation is from 0 to 2. Usual: `[0, 1]` and
    /// `[1, 1]`.
    pub sat_vs_sat: Vec<[f64; 2]>,
    /// The Sat vs Lum curve: a list of points `[saturation, lum]`, with the
    /// saturations of `sat_vs_sat`. The lum is a gain of the luma, from 0
    /// to 2. Usual: `[0, 1]` and `[1, 1]`.
    pub sat_vs_lum: Vec<[f64; 2]>,
    /// The Auto Color tool of the node or viewer Tools. Left out until
    /// Auto Color runs on this corrector, and after its reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_color: Option<AutoColor>,
}

/// The Auto Color tool of a corrector, with its own exposure, tone and
/// white balance numbers, apart from the Primaries palette.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoColor {
    /// The tool changes the picture. Off, it keeps its values.
    pub on: bool,
    /// Six exposure and tone numbers of the Auto Color tool.
    pub exposure: [f64; 6],
    /// Three white balance numbers of the Auto Color tool.
    pub white: [f64; 3],
}

impl Default for Corrector {
    fn default() -> Self {
        Self {
            lift: [0.0; 4],
            gamma: [0.0; 4],
            gain: [1.0; 4],
            offset: [25.0; 3],
            contrast: 1.0,
            pivot: 0.435,
            saturation: 50.0,
            hue: 50.0,
            lum_mix: 100.0,
            temp: 0.0,
            tint: 0.0,
            color_boost: 0.0,
            shadows: 0.0,
            highlights: 0.0,
            midtone_detail: 0.0,
            log_shadow: [0.0; 3],
            log_midtone: [0.0; 3],
            log_highlight: [0.0; 3],
            low_range: 0.333,
            high_range: 0.55,
            curves: std::array::from_fn(|_| NEUTRAL_CURVE.to_vec()),
            curve_handles: std::array::from_fn(|_| Vec::new()),
            curve_intensity: [FULL_INTENSITY; 4],
            soft_clip: SoftClip::default(),
            hue_vs_hue: Vec::new(),
            hue_vs_sat: Vec::new(),
            hue_vs_lum: Vec::new(),
            lum_vs_sat: FLAT_CURVE.to_vec(),
            sat_vs_sat: FLAT_CURVE.to_vec(),
            sat_vs_lum: FLAT_CURVE.to_vec(),
            auto_color: None,
        }
    }
}

pub type CustomCurves = [Vec<[f64; 2]>; 4];

type CurveHandles = Vec<[[f64; 2]; 2]>;

pub type CustomCurveHandles = [CurveHandles; 4];

pub(crate) const DEFAULT_ANCHORS: [f64; 4] = [0.2, 0.4, 0.6, 0.8];

pub fn custom_handles_empty(handles: &CustomCurveHandles) -> bool {
    handles.iter().all(Vec::is_empty)
}

/// Soft Clip parameters of the Custom curves, per RGB channel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SoftClip {
    /// Low clip threshold per channel (red, green, blue), from 0 to 1.
    /// 0.5 maps to 0.0 (full range -0.25 to 0.25). Usual: 0.5.
    pub low: [f64; 3],
    /// Low soft knee per channel (red, green, blue), from 0 to 2
    /// (knee half-width 0 to 0.5). Usual: 0.
    pub low_soft: [f64; 3],
    /// High clip threshold per channel (red, green, blue), from 0 to 1.
    /// 0.5 maps to 1.0 (full range 0.75 to 1.25). Usual: 0.5.
    pub high: [f64; 3],
    /// High soft knee per channel (red, green, blue), from 0 to 2
    /// (knee half-width 0 to 0.5). Usual: 0.
    pub high_soft: [f64; 3],
}

impl Default for SoftClip {
    fn default() -> Self {
        Self {
            low: [Self::THRESHOLD_DEFAULT; 3],
            low_soft: [0.0; 3],
            high: [Self::THRESHOLD_DEFAULT; 3],
            high_soft: [0.0; 3],
        }
    }
}

impl SoftClip {
    pub const THRESHOLD_DEFAULT: f64 = 0.5;
    pub const SOFT_MOST: f64 = 2.0;

    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn channel_active(&self, c: usize) -> bool {
        self.low[c] != Self::THRESHOLD_DEFAULT
            || self.high[c] != Self::THRESHOLD_DEFAULT
            || self.low_soft[c] != 0.0
            || self.high_soft[c] != 0.0
    }

    pub(crate) fn any_active(&self) -> bool {
        (0..3).any(|c| self.channel_active(c))
    }
}

pub const NEUTRAL_CURVE: [[f64; 2]; 2] = [[0.0, 0.0], [1.0, 1.0]];

pub const FULL_INTENSITY: f64 = 100.0;

pub const MOST_CURVE_POINTS: usize = 1024;

pub const FLAT_CURVE: [[f64; 2]; 2] = [[0.0, 1.0], [1.0, 1.0]];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HslCurve {
    HueVsHue,
    HueVsSat,
    HueVsLum,
    LumVsSat,
    SatVsSat,
    SatVsLum,
}

impl HslCurve {
    pub const ALL: [HslCurve; 6] = [
        HslCurve::HueVsHue,
        HslCurve::HueVsSat,
        HslCurve::HueVsLum,
        HslCurve::LumVsSat,
        HslCurve::SatVsSat,
        HslCurve::SatVsLum,
    ];

    pub fn field(self) -> &'static str {
        match self {
            HslCurve::HueVsHue => "hue_vs_hue",
            HslCurve::HueVsSat => "hue_vs_sat",
            HslCurve::HueVsLum => "hue_vs_lum",
            HslCurve::LumVsSat => "lum_vs_sat",
            HslCurve::SatVsSat => "sat_vs_sat",
            HslCurve::SatVsLum => "sat_vs_lum",
        }
    }

    pub fn around(self) -> bool {
        matches!(
            self,
            HslCurve::HueVsHue | HslCurve::HueVsSat | HslCurve::HueVsLum
        )
    }

    pub fn range(self) -> (f64, f64) {
        match self {
            HslCurve::HueVsHue => (-HALF_TURN, HALF_TURN),
            _ => (0.0, 2.0),
        }
    }

    pub fn neutral(self) -> f64 {
        match self {
            HslCurve::HueVsHue => 0.0,
            _ => 1.0,
        }
    }

    pub fn usual(self) -> Vec<[f64; 2]> {
        match self.around() {
            true => Vec::new(),
            false => FLAT_CURVE.to_vec(),
        }
    }
}

const HALF_TURN: f64 = 180.0;

impl Corrector {
    pub fn is_usual(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn changes_nothing(&self) -> bool {
        let tool = self.auto_tool().is_none();
        tool && Self {
            auto_color: None,
            ..self.clone()
        } == Self::default()
    }

    pub(crate) fn auto_tool(&self) -> Option<&AutoColor> {
        self.auto_color.as_ref().filter(|a| a.on)
    }

    pub fn hsl(&self, c: HslCurve) -> &Vec<[f64; 2]> {
        match c {
            HslCurve::HueVsHue => &self.hue_vs_hue,
            HslCurve::HueVsSat => &self.hue_vs_sat,
            HslCurve::HueVsLum => &self.hue_vs_lum,
            HslCurve::LumVsSat => &self.lum_vs_sat,
            HslCurve::SatVsSat => &self.sat_vs_sat,
            HslCurve::SatVsLum => &self.sat_vs_lum,
        }
    }

    pub fn hsl_mut(&mut self, c: HslCurve) -> &mut Vec<[f64; 2]> {
        match c {
            HslCurve::HueVsHue => &mut self.hue_vs_hue,
            HslCurve::HueVsSat => &mut self.hue_vs_sat,
            HslCurve::HueVsLum => &mut self.hue_vs_lum,
            HslCurve::LumVsSat => &mut self.lum_vs_sat,
            HslCurve::SatVsSat => &mut self.sat_vs_sat,
            HslCurve::SatVsLum => &mut self.sat_vs_lum,
        }
    }

    pub(crate) fn hsl_changed(&self) -> bool {
        HslCurve::ALL.iter().any(|c| *self.hsl(*c) != c.usual())
    }
}
