use crate::gui::node_editor::Edge;
use crate::gui::node_editor::End;
use crate::gui::node_editor::Inlet;
use crate::gui::node_editor::Link;
use crate::gui::node_editor::MASK_KNOT;
use crate::gui::node_editor::Outlet;
use crate::gui::node_editor::RGB_KNOT;
use crate::gui::node_editor::Shot;
use crate::gui::node_editor::Side;
use crate::gui::node_editor::Spot;
use crate::gui::node_editor::Tile;
use crate::gui::node_editor::Wire;
use crate::gui::theme;
use crate::gui::workspace::NodeShots;
use egui::Stroke;
use egui::Ui;
use serde_json::Value;
use serde_json::json;
use vidcut_edit::ops::grade::GradeOf;
use vidcut_edit::ops::grade_mattes;
use vidcut_edit::ops::grade_mattes::Choices;
use vidcut_edit::request::GradeAdd;
use vidcut_edit::request::GradeMixer;
use vidcut_edit::request::NodeZoom;
use vidcut_project::model::BlendMode;
use vidcut_project::model::Grade;
use vidcut_project::model::GradeLink;
use vidcut_project::model::GradeNode;
use vidcut_project::model::GradeTool;
use vidcut_project::model::SharedNode;
use vidcut_project::shortcuts::Action;
use vidcut_project::shortcuts::Bindings;

use super::model::{
    ADD_MENU, ADDS, FieldAct, KEY_PORT, MATTE_NAMES, MATTE_SLOT, MIXER_ADD_MENU, NodeAct, Port,
    SPLIT_NAMES, badges, key_out, key_slot, outlet_slot, output_of,
};
use super::qualifiers::{command, from_number, kind, params, port, to_number};

#[derive(Clone, Copy)]
pub(super) struct ShotPlace {
    pub(super) start: u32,
    pub(super) stand_in: Option<u32>,
}

pub(super) fn place_at(whole: &Grade, layer: usize) -> ShotPlace {
    ShotPlace {
        start: whole.layer_start(layer),
        stand_in: None,
    }
}

pub(super) fn shot_node(g: &Grade, n: u32, at: ShotPlace) -> u32 {
    at.stand_in
        .unwrap_or_else(|| at.start + g.stacked_node(1, n))
}

pub(super) fn shot_of(shots: &NodeShots, g: &Grade, n: u32, at: ShotPlace) -> Shot {
    let n = shot_node(g, n, at);
    let cell = shots.cells.iter().find(|(k, ..)| *k == n);
    Shot {
        picture: cell.and_then(|&(_, uv, size)| Some((shots.texture?, uv, size))),
    }
}

pub(super) fn tiles(g: &Grade, shots: Option<(&NodeShots, ShotPlace)>) -> Vec<Tile<Port>> {
    let input = |slot: usize, name: String| Inlet {
        slot,
        side: Side::Left,
        knot: RGB_KNOT,
        name,
    };
    let key_input = |slot: usize, name: String| Inlet {
        slot,
        side: Side::Left,
        knot: MASK_KNOT,
        name,
    };
    let outlet = |slot: usize, name: &str| Outlet {
        slot,
        name: name.into(),
        color: if key_out(slot) { MASK_KNOT } else { RGB_KNOT },
    };
    let mut out = vec![Tile {
        key: Port::Source,
        label: "Source".into(),
        place: [0.0; 2],
        faded: false,
        switch: false,
        drops: false,
        note: String::new(),
        badges: Vec::new(),
        locked: None,
        outlets: vec![outlet(0, "Source")],
        inlets: Vec::new(),
        edge: Some(Edge::Left),
        shot: None,
        views: None,
    }];
    for (d, n) in g.nodes.iter().zip(1u32..) {
        let (label, inlets, outlets, shot) = match &d.tool {
            GradeTool::Corrector(_) => (
                format!("{n:02}"),
                vec![
                    input(0, "RGB Input".into()),
                    key_input(KEY_PORT, "Key Input".into()),
                ],
                vec![outlet(0, "RGB Output"), outlet(KEY_PORT, "Key Output")],
                shots.map(|(s, at)| shot_of(s, g, n, at)),
            ),
            GradeTool::KeyMixer { .. } => (
                kind(&d.tool).to_string(),
                (0..d.inputs.len())
                    .map(|i| key_input(i, format!("Input Link {}", i + 1)))
                    .collect(),
                vec![outlet(KEY_PORT, "Key Output")],
                None,
            ),
            GradeTool::Splitter => (
                kind(&d.tool).to_string(),
                vec![input(0, "RGB Input".into())],
                (0u8..)
                    .zip(SPLIT_NAMES)
                    .map(|(j, name)| outlet(outlet_slot(j), name))
                    .collect(),
                None,
            ),
            GradeTool::Combiner => (
                kind(&d.tool).to_string(),
                (SPLIT_NAMES.iter().enumerate())
                    .map(|(i, name)| input(i, (*name).into()))
                    .collect(),
                vec![outlet(0, "RGB Output")],
                None,
            ),
            GradeTool::Matte(_) => (
                d.label.clone(),
                Vec::new(),
                (0u8..)
                    .zip(MATTE_NAMES)
                    .map(|(j, name)| outlet(key_slot(j), name))
                    .chain([outlet(0, "RGB")])
                    .collect(),
                shots.map(|(s, at)| shot_of(s, g, n, at)),
            ),
            GradeTool::Compound { .. } => (
                kind(&d.tool).to_string(),
                vec![input(0, "RGB Input".into())],
                vec![outlet(0, "RGB Output")],
                None,
            ),
            tool => (
                kind(tool).to_string(),
                (0..d.inputs.len())
                    .map(|i| input(i, format!("Input {}", i + 1)))
                    .collect(),
                vec![outlet(0, "RGB Output")],
                None,
            ),
        };
        let note = match d.tool {
            GradeTool::Matte(_) => String::new(),
            _ => d.label.clone(),
        };
        out.push(Tile {
            key: Port::Node(n),
            label,
            place: d.place,
            faded: !d.on,
            switch: matches!(d.tool, GradeTool::Corrector(_) | GradeTool::Compound { .. }),
            drops: matches!(d.tool, GradeTool::Corrector(_) | GradeTool::Compound { .. }),
            note,
            badges: badges(d),
            locked: Some(d.locked),
            outlets,
            inlets,
            edge: None,
            shot,
            views: None,
        });
    }
    out.push(Tile {
        key: Port::Output,
        label: "Output".into(),
        place: [0.0; 2],
        faded: false,
        switch: false,
        drops: false,
        note: String::new(),
        badges: Vec::new(),
        locked: None,
        outlets: Vec::new(),
        inlets: vec![input(0, "Output".into())],
        edge: Some(Edge::Right),
        shot: None,
        views: None,
    });
    if g.alpha.is_some() {
        out.push(Tile {
            key: Port::Alpha,
            label: "Alpha Output".into(),
            place: [0.0; 2],
            faded: false,
            switch: false,
            drops: false,
            note: String::new(),
            badges: Vec::new(),
            locked: None,
            outlets: Vec::new(),
            inlets: vec![key_input(0, "Alpha Output".into())],
            edge: Some(Edge::Under),
            shot: None,
            views: None,
        });
    }
    out
}

pub(super) fn wires(g: &Grade) -> Vec<Wire<Port>> {
    let dim = Stroke::new(1.5, theme::colors().text_dim);
    let wire = |l: GradeLink, (to, slot): (Port, usize)| Wire {
        from: port(l.node),
        out: if l.key {
            key_slot(l.output)
        } else {
            outlet_slot(l.output)
        },
        to,
        slot,
        drops: !l.key && inlet(g, to, slot) == Some(false),
        line: match l.key {
            true => Stroke::new(1.5, MASK_KNOT),
            false => dim,
        },
    };
    let mut out = Vec::new();
    for (d, n) in g.nodes.iter().zip(1u32..) {
        for (slot, l) in d.inputs.iter().enumerate() {
            if let Some(l) = l {
                out.push(wire(*l, (Port::Node(n), slot)));
            }
        }
        if let Some(l) = d.key_from {
            out.push(wire(l, (Port::Node(n), KEY_PORT)));
        }
    }
    if let Some(l) = g.output {
        out.push(wire(l, (Port::Output, 0)));
    }
    if let Some(l) = g.alpha.and_then(|a| a.link) {
        out.push(wire(l, (Port::Alpha, 0)));
    }
    out
}

pub(super) fn inlet(g: &Grade, to: Port, slot: usize) -> Option<bool> {
    match to {
        Port::Node(n) => Some(match &g.node(n)?.tool {
            GradeTool::KeyMixer { .. } => true,
            GradeTool::Corrector(_) => slot == KEY_PORT,
            _ => false,
        }),
        Port::Output => Some(false),
        Port::Alpha => g.alpha.map(|_| true),
        Port::Source => None,
    }
}

pub(super) fn link_of((from, out): (Port, usize)) -> Option<GradeLink> {
    let (key, output) = match out {
        KEY_PORT => (true, 0),
        s if s > MATTE_SLOT => (true, u8::try_from(s - MATTE_SLOT).ok()?),
        s => (false, output_of(s)),
    };
    from_number(from).map(|node| GradeLink {
        output,
        ..GradeLink::new(node, key)
    })
}

pub(super) fn gives(g: &Grade, from: Port, key: bool) -> bool {
    match (from, key) {
        (Port::Source, false) => true,
        (Port::Node(n), key) => g.node(n).is_some_and(|d| match &d.tool {
            GradeTool::Corrector(_) | GradeTool::Matte(_) => true,
            GradeTool::KeyMixer { .. } => key,
            _ => !key,
        }),
        _ => false,
    }
}

pub(super) fn linked_now(g: &Grade, to: Port, slot: usize) -> Option<GradeLink> {
    match to {
        Port::Node(n) => {
            let d = g.node(n)?;
            match (&d.tool, slot) {
                (GradeTool::Corrector(_), KEY_PORT) => d.key_from,
                _ => d.inputs.get(slot).copied().flatten(),
            }
        }
        Port::Output => g.output,
        Port::Alpha => g.alpha.and_then(|a| a.link),
        Port::Source => None,
    }
}

pub(super) fn connect(
    of: &GradeOf,
    (to, slot): (Port, Option<usize>),
    from: Option<GradeLink>,
) -> Option<Value> {
    let slot = if to == Port::Alpha { Some(1) } else { slot };
    let mut more = json!({ "node": to_number(to)? });
    if let Some(s) = slot {
        more["input"] = json!(s);
    }
    if let Some(f) = from {
        more["from"] = json!(f.node);
        if f.key {
            more["key"] = json!(true);
        }
        if f.output > 0 {
            more["output"] = json!(f.output);
        }
    }
    Some(command("grade.connect", params(of, "clip", more)))
}

pub(super) fn grade_links(g: &Grade, of: &GradeOf, l: &Link<Port>) -> Vec<Value> {
    let onto = |dst: Port, key: bool| -> Option<Option<usize>> {
        let tool = match dst {
            Port::Node(n) => &g.node(n)?.tool,
            Port::Output => return (!key).then_some(Some(0)),
            Port::Alpha => return g.alpha.map(|_| Some(0)),
            Port::Source => return None,
        };
        match (tool, key) {
            (GradeTool::Matte(_), _) => None,
            (GradeTool::Corrector(_), true) => Some(Some(KEY_PORT)),
            (GradeTool::Corrector(_) | GradeTool::Compound { .. }, false) => Some(Some(0)),
            (GradeTool::KeyMixer { .. }, true) => Some(None),
            (GradeTool::KeyMixer { .. }, false) | (_, true) => None,
            (_, false) => Some(None),
        }
    };
    let new = match (&l.anchor, &l.spot) {
        (End::Output(src, out), Spot::Knot(End::Input(dst, s))) => {
            inlet(g, *dst, *s).map(|_| (*dst, Some(*s), (*src, *out)))
        }
        (End::Output(src, out), Spot::Tile(dst)) => match l.pulled {
            Some((pd, ps)) if pd == *dst => Some((*dst, Some(ps), (*src, *out))),
            _ => onto(*dst, key_out(*out)).map(|s| (*dst, s, (*src, *out))),
        },
        (End::Input(dst, s), Spot::Knot(End::Output(src, out))) => {
            inlet(g, *dst, *s).map(|_| (*dst, Some(*s), (*src, *out)))
        }
        (End::Input(dst, s), Spot::Tile(src)) => inlet(g, *dst, *s)
            .filter(|key| gives(g, *src, *key))
            .map(|key| (*dst, Some(*s), (*src, if key { KEY_PORT } else { 0 }))),
        _ => None,
    };
    let new = new.filter(|(d, _, (s, _))| d != s);
    let mut out = Vec::new();
    if let Some((pd, ps)) = l.pulled
        && new.is_none_or(|(d, s, _)| d != pd || s != Some(ps))
    {
        out.extend(connect(of, (pd, Some(ps)), None));
    }
    if let Some((d, s, src)) = new
        && let Some(from) = link_of(src)
        && s.is_none_or(|s| !linked_now(g, d, s).is_some_and(|l| l.same_output(from)))
    {
        out.extend(connect(of, (d, s), Some(from)));
    }
    out
}

pub(super) fn leads(g: &Grade, n: u32) -> bool {
    g.node(n)
        .is_some_and(|d| !matches!(d.tool, GradeTool::Splitter | GradeTool::Combiner))
}

pub(super) fn grade_pick(mut picked: Vec<u32>, current: Option<u32>) -> (Vec<u32>, bool) {
    let Some(c) = current else {
        return (picked, false);
    };
    let held = picked.contains(&c);
    picked.retain(|n| *n != c);
    let loose = !held && !picked.is_empty();
    picked.push(c);
    (picked, loose)
}

pub(super) fn node_menu(
    ui: &mut Ui,
    (d, shared, group): (&GradeNode, Option<&[SharedNode]>, bool),
    (keys, mattes): (&Bindings, Option<&Choices>),
    act: &mut Option<NodeAct>,
) {
    let key = |a: Action| keys.first(a).unwrap_or_default();
    let mut pick = |ui: &mut Ui, on: bool, button: egui::Button, a: NodeAct| {
        if ui.add_enabled(on, button).clicked() {
            *act = Some(a);
            ui.close();
        }
    };
    if d.takes_keys() {
        let reset = egui::Button::new("Reset Node Grade");
        pick(ui, true, reset, NodeAct::Reset);
    }
    let own = matches!(
        d.tool,
        GradeTool::Corrector(_) | GradeTool::Matte(_) | GradeTool::Compound { .. }
    );
    if !own {
        add_menu(ui, (d, shared, keys), &mut pick);
    }
    let delete = || egui::Button::new("Delete Node").shortcut_text(key(Action::DeleteNode));
    let (morph, to) = match &d.tool {
        GradeTool::Corrector(_) => {
            pick(
                ui,
                true,
                egui::Button::new("Reset Node Grade"),
                NodeAct::Reset,
            );
            if d.effect.is_some() {
                pick(
                    ui,
                    !d.locked,
                    egui::Button::new("Remove Effect"),
                    NodeAct::RemoveEffect,
                );
            }
            pick(ui, true, egui::Button::new("Node Label"), NodeAct::Label);
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            add_menu(ui, (d, shared, keys), &mut pick);
            if let Some(list) = shared {
                shared_menu(ui, (d, list, group), &mut pick);
            }
            let off = egui::Button::selectable(!d.on, "Disable Node");
            pick(ui, true, off, NodeAct::Toggle);
            let free = d.inputs.iter().all(Option::is_none);
            pick(
                ui,
                !free,
                egui::Button::new("Extract Node"),
                NodeAct::Extract,
            );
            pick(ui, true, delete(), NodeAct::Delete);
            if let Some(list) = mattes {
                matte_menu(ui, ("Add Matte", None), list, &mut pick, NodeAct::AddMatte);
            }
            return;
        }
        GradeTool::Matte(m) => {
            pick(ui, true, egui::Button::new("Node Label"), NodeAct::Label);
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            add_menu(ui, (d, shared, keys), &mut pick);
            pick(ui, true, delete(), NodeAct::Delete);
            let lum = egui::Button::selectable(m.lum, "Use Lum for Alpha Output");
            pick(ui, true, lum, NodeAct::Lum);
            if let Some(list) = mattes {
                let now = Some(m.media.as_str());
                matte_menu(
                    ui,
                    ("Select Matte", now),
                    list,
                    &mut pick,
                    NodeAct::SelectMatte,
                );
            }
            return;
        }
        GradeTool::KeyMixer { .. } => {
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            pick(ui, true, delete(), NodeAct::Delete);
            let more = egui::Button::new("Add One Input");
            pick(ui, true, more, NodeAct::AddInput);
            let less = egui::Button::new("Remove One Input");
            pick(ui, true, less, NodeAct::RemoveInput);
            return;
        }
        GradeTool::Splitter | GradeTool::Combiner => {
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            pick(ui, true, delete(), NodeAct::Delete);
            return;
        }
        GradeTool::Compound { .. } => {
            pick(ui, true, egui::Button::new("Node Label"), NodeAct::Label);
            let lock = egui::Button::selectable(d.locked, "Lock Node");
            pick(ui, true, lock, NodeAct::Lock);
            add_menu(ui, (d, shared, keys), &mut pick);
            let off = egui::Button::selectable(!d.on, "Disable Node");
            pick(ui, true, off, NodeAct::Toggle);
            let free = d.inputs.iter().all(Option::is_none);
            pick(
                ui,
                !free,
                egui::Button::new("Extract Node"),
                NodeAct::Extract,
            );
            pick(ui, true, delete(), NodeAct::Delete);
            return;
        }
        GradeTool::ParallelMixer => ("Morph Into Layer Mixer Node", GradeMixer::LayerMixer),
        GradeTool::LayerMixer { .. } => ("Morph Into Parallel Node", GradeMixer::ParallelMixer),
    };
    let lock = egui::Button::selectable(d.locked, "Lock Node");
    pick(ui, true, lock, NodeAct::Lock);
    pick(ui, true, delete(), NodeAct::Delete);
    pick(
        ui,
        true,
        egui::Button::new("Add One Input"),
        NodeAct::AddInput,
    );
    pick(
        ui,
        true,
        egui::Button::new("Remove One Input"),
        NodeAct::RemoveInput,
    );
    pick(ui, true, egui::Button::new(morph), NodeAct::Morph(to));
    if let GradeTool::LayerMixer { mode } = &d.tool {
        ui.menu_button("Composite Mode", |ui| {
            for m in BlendMode::ALL {
                let text = crate::gui::placing::mode_label(m.into());
                let item = egui::Button::selectable(m == *mode, text);
                pick(ui, true, item, NodeAct::Mode(m));
            }
        });
    }
}

pub(super) fn add_menu(
    ui: &mut Ui,
    (d, shared, keys): (&GradeNode, Option<&[SharedNode]>, &Bindings),
    pick: &mut impl FnMut(&mut Ui, bool, egui::Button, NodeAct),
) {
    let adds: &[(GradeAdd, &str)] = match &d.tool {
        GradeTool::Corrector(_) => &ADD_MENU,
        GradeTool::Splitter => &MIXER_ADD_MENU[1..],
        GradeTool::Matte(_) => &MIXER_ADD_MENU[..1],
        _ => &MIXER_ADD_MENU,
    };
    let keyed = d.takes_keys();
    ui.menu_button("Add Node", |ui| {
        for &(add, text) in adds {
            let action = ADDS.iter().find(|(_, a)| *a == add && !keyed);
            let shown = (action.and_then(|(a, _)| keys.first(*a))).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(shown);
            pick(ui, true, button, NodeAct::Add(add));
        }
        let serial = adds.iter().any(|(a, _)| *a == GradeAdd::Serial);
        if let Some(list) = shared.filter(|l| serial && !l.is_empty()) {
            ui.separator();
            for s in list {
                let item = egui::Button::new(s.node.raw().label.as_str());
                pick(ui, true, item, NodeAct::AddShared(s.number));
            }
        }
    });
}

pub(super) fn matte_menu(
    ui: &mut Ui,
    (title, now): (&str, Option<&str>),
    list: &Choices,
    pick: &mut impl FnMut(&mut Ui, bool, egui::Button, NodeAct),
    act: fn(usize) -> NodeAct,
) {
    let mut item = |ui: &mut Ui, (i, m): (usize, &grade_mattes::Item)| {
        let button = egui::Button::selectable(now == Some(m.id.as_str()), m.name.as_str());
        pick(ui, true, button, act(i));
    };
    ui.menu_button(title, |ui| {
        let mut all = list.all().enumerate();
        all.next().into_iter().for_each(|i| item(ui, i));
        ui.separator();
        if !list.clip.is_empty() {
            all.by_ref().take(list.clip.len()).for_each(|i| item(ui, i));
            ui.separator();
        }
        let on = list.timeline.iter().any(|m| now == Some(m.id.as_str()));
        ui.add_enabled_ui(!list.timeline.is_empty(), |ui| {
            let arrow = egui::containers::menu::SubMenuButton::arrow_atom(None);
            let button = egui::Button::selectable(on, "Timeline Mattes").right_text(arrow);
            egui::containers::menu::SubMenuButton::from_button(button)
                .ui(ui, |ui| all.for_each(|i| item(ui, i)));
        });
    });
}

pub(super) fn shared_menu(
    ui: &mut Ui,
    (d, list, group): (&GradeNode, &[SharedNode], bool),
    pick: &mut impl FnMut(&mut Ui, bool, egui::Button, NodeAct),
) {
    if d.shared.is_none() {
        let save = egui::Button::new("Save as Shared Node");
        pick(ui, true, save, NodeAct::Share);
    }
    if !list.is_empty() {
        ui.menu_button("Delete Shared Node", |ui| {
            for s in list {
                let item = egui::Button::new(s.node.raw().label.as_str());
                pick(ui, true, item, NodeAct::DeleteShared(s.number));
            }
        });
    }
    if d.shared.is_some() && !group {
        let convert = egui::Button::new("Convert to Corrector");
        pick(ui, true, convert, NodeAct::Unshare);
    }
}

pub(super) fn field_menu(
    ui: &mut Ui,
    act: &mut Option<FieldAct>,
    (clip, alpha): (bool, Option<bool>),
) {
    let mut pick = |ui: &mut Ui, text: &str, a: FieldAct| {
        if ui.button(text).clicked() {
            *act = Some(a);
            ui.close();
        }
    };
    pick(ui, "Reset All Grades and Nodes", FieldAct::ResetAll);
    ui.add_enabled_ui(clip, |ui| {
        pick(ui, "Reset All Node Stack Layers", FieldAct::ResetLayers);
    });
    pick(ui, "Reset Grades and Keep Nodes", FieldAct::KeepNodes);
    ui.menu_button("Add Node", |ui| {
        pick(ui, "Corrector", FieldAct::Corrector);
        pick(ui, "Key Mixer", FieldAct::KeyMixer);
        pick(ui, "Splitter", FieldAct::Splitter);
        pick(ui, "Combiner", FieldAct::Combiner);
    });
    ui.add_enabled_ui(alpha == Some(false), |ui| {
        pick(ui, "Add Alpha Output", FieldAct::AlphaAdd);
    });
    if alpha == Some(true) {
        pick(ui, "Remove Alpha Output", FieldAct::AlphaRemove);
    }
    ui.separator();
    for (text, zoom) in [
        ("Zoom In", NodeZoom::In),
        ("Zoom Out", NodeZoom::Out),
        ("Zoom to Window", NodeZoom::Fit),
        ("Original Size", NodeZoom::Original),
    ] {
        pick(ui, text, FieldAct::Zoom(zoom));
    }
    pick(ui, "Toggle Display Mode", FieldAct::Wide);
    pick(ui, "Cleanup Node Graph", FieldAct::Cleanup);
}
