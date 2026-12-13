use serde_json::{Value, json};

use crate::composition::{Corner, Frames, cleaned, gradient_stops_at};
use crate::effect_keys::Keyed;
use crate::error::{Error, Result};
use crate::model::{
    Background, BackgroundFill, CharacterShading, CharacterStyle, CharacterStyleKey, Composition,
    Connect, DaySky, Ease, EffectValue, FastNoise, GradientKey, GradientStop, ImageFormat,
    Mandelbrot, MotionPath, Node, NoiseColoring, NumberConnect, PathSample, Pattern, PatternKind,
    Plasma, Project, ShadingElement, TextModifier, TimelineSpace, Tool, ToolType, Tracker,
    TrackerOperation,
};
use crate::request::{NodeChange, NodeInput, PatternTrim};

use super::effect::{given, kind_applied, take_fields, taken};
use super::locate;
use super::picture::{node_checked, takes};

fn comp_of<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut Composition> {
    let (ti, ci) = locate(p, id)?;
    takes(p, ti, &p.tracks.at(ti).clips[ci])?;
    let start = Frames::of(p, &p.tracks.at(ti).clips[ci]).zero;
    if p.tracks.at(ti).clips[ci].generates() {
        return Err(Error::invalid(format!(
            "{id} is a generator, which takes no composition"
        )));
    }
    let picture = (p.tracks.content_mut(ti, ci).picture).get_or_insert_with(Default::default);
    Ok(picture.composition.get_or_insert_with(|| Composition {
        start,
        ..Composition::plain()
    }))
}

fn kept<'a>(p: &'a mut Project, id: &str) -> Result<&'a mut Composition> {
    let (ti, ci) = locate(p, id)?;
    p.tracks
        .content_mut(ti, ci)
        .picture
        .as_mut()
        .and_then(|x| x.composition.as_mut())
        .ok_or_else(|| Error::not_found(format!("{id} has no composition")))
}

fn found(c: &Composition, id: &str, name: &str) -> Result<usize> {
    c.index(name).ok_or_else(|| {
        Error::not_found(format!(
            "{id}'s composition has no node {name}; picture.get lists them"
        ))
    })
}

fn one_of(c: &Composition, tool: &Tool, id: &str) -> Result<()> {
    let once = tool.is_media();
    match once && c.nodes.iter().any(|n| n.tool == *tool) {
        true => Err(Error::invalid(format!(
            "{id}'s composition has a {} node already",
            tool.label()
        ))),
        false => Ok(()),
    }
}

fn shifted(c: &mut Composition, from: [f64; 2]) {
    let [x, y] = from;
    let taken = c
        .nodes
        .iter()
        .any(|n| (n.place[0] - x).abs() < 0.5 && (n.place[1] - y).abs() < 0.5);
    if taken {
        for n in &mut c.nodes {
            if n.place[0] > x - 0.5 && (n.place[1] - y).abs() < 0.5 {
                n.place[0] += 1.0;
            }
        }
    }
}

fn above(c: &Composition, [x, mut y]: [f64; 2]) -> [f64; 2] {
    y -= 1.0;
    while c
        .nodes
        .iter()
        .any(|n| (n.place[0] - x).abs() < 0.5 && (n.place[1] - y).abs() < 0.5)
    {
        y -= 1.0;
    }
    [x, y]
}

fn apart(c: &Composition) -> [f64; 2] {
    let low = c.nodes.iter().map(|n| n.place[1]).fold(0.0, f64::max);
    [0.0, low + 1.0]
}

fn insert(c: &mut Composition, mut node: Node, after: Option<&str>, id: &str) -> Result<()> {
    let after = match after {
        Some(a) => Some(c.nodes[found(c, id, a)?].clone()),
        None => None,
    };
    match after {
        Some(a) if node.tool.flows() && a.tool.gives_picture() => {
            let spot = [a.place[0] + 1.0, a.place[1]];
            shifted(c, spot);
            node.place = spot;
            let inputs = NodeInput::ALL.into_iter().filter(|i| i.carries_picture());
            for input in inputs {
                for n in &mut c.nodes {
                    if n.join(input) == Some(a.name.as_str()) {
                        *n.join_mut(input) = Some(node.name.clone());
                    }
                }
            }
            node.input = Some(a.name);
        }
        Some(a) if node.tool.is_mask() && a.tool.is_mask() => {
            node.place = above(c, a.place);
            let inputs = NodeInput::ALL.into_iter().filter(|i| !i.carries_picture());
            for input in inputs {
                for n in &mut c.nodes {
                    if n.join(input) == Some(a.name.as_str()) {
                        *n.join_mut(input) = Some(node.name.clone());
                    }
                }
            }
            node.effect_mask = Some(a.name);
        }
        Some(a) if node.tool.is_mask() && a.tool.takes(NodeInput::EffectMask) => {
            node.place = above(c, a.place);
            let held = a.effect_mask.as_deref().and_then(|m| c.node(m));
            node.effect_mask = held.filter(|m| m.tool.is_mask()).map(|m| m.name.clone());
            if let Some(i) = c.index(&a.name) {
                c.nodes[i].effect_mask = Some(node.name.clone());
            }
        }
        _ => node.place = apart(c),
    }
    c.nodes.push(node);
    Ok(())
}

fn tidied(p: &mut Project, id: &str) -> Result<()> {
    let (ti, ci) = locate(p, id)?;
    let mut c = p.tracks.clip_mut(ti, ci);
    if let Some(picture) = c.picture.take() {
        c.picture = super::picture::checked(&picture)?;
    }
    Ok(())
}

pub fn add(p: &mut Project, id: &str, tool: ToolType, after: Option<&str>) -> Result<Value> {
    let c = comp_of(p, id)?;
    let made = tool.made();
    one_of(c, &made, id)?;
    let name = c.free_name(made.base());
    let behind = match after {
        Some(a) => Some(&c.nodes[found(c, id, a)?]),
        None => None,
    };
    let merged = made.makes() && behind.is_some_and(|a| !a.tool.is_mask());
    let mut node = Node::new(&name, made, [0.0, 0.0]);
    let answer = match merged {
        false => {
            insert(c, node, after, id)?;
            json!({ "clip": id, "node": name })
        }
        true => {
            let merge = c.free_name(ToolType::Merge.made().base());
            let mut joined = Node::new(&merge, ToolType::Merge.made(), [0.0, 0.0]);
            joined.foreground = Some(name.clone());
            insert(c, joined, after, id)?;
            let place = c.node(&merge).map_or([0.0, 0.0], |m| m.place);
            node.place = above(c, place);
            c.nodes.push(node);
            json!({ "clip": id, "node": name, "merge": merge, "nodes": [merge] })
        }
    };
    tidied(p, id)?;
    Ok(answer)
}

pub fn copied(p: &mut Project, id: &str, name: &str) -> Result<Node> {
    let c = kept(p, id)?;
    Ok(c.nodes[found(c, id, name)?].clone())
}

fn kept_paths(n: &mut Node, takes: bool) {
    if let Some(t) = n.tool.tracker_mut().filter(|_| !takes) {
        for pattern in &mut t.patterns {
            pattern.path = None;
        }
    }
}

fn kept_connect(d: &Composition, n: &mut Node, copied: &dyn Fn(&str) -> Option<String>) {
    let tracker = |name: &str| d.node(name).and_then(|t| t.tool.tracker()).is_some();
    let moved =
        |old: &str| Some(copied(old).unwrap_or_else(|| old.to_string())).filter(|t| tracker(t));
    n.connect = n.connect.take().and_then(|k| {
        let tracker = moved(&k.tracker)?;
        Some(Connect { tracker, ..k })
    });
    if n.connect.is_some() {
        n.center_to_usual();
    }
    n.connect_numbers = (std::mem::take(&mut n.connect_numbers).into_iter())
        .filter_map(|k| {
            let tracker = moved(&k.tracker)?;
            Some(NumberConnect { tracker, ..k })
        })
        .collect();
    let values: Vec<EffectValue> = n.connect_numbers.iter().map(|k| k.value).collect();
    for v in values {
        n.value_to_usual(v);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Landing<'a> {
    After(&'a str),
    At([f64; 2]),
    Over(&'a str),
    Apart,
}

fn replaced(c: &mut Composition, mut node: Node, name: &str) {
    let Some(i) = c.index(name) else {
        return;
    };
    let old = c.nodes.remove(i);
    node.place = old.place;
    for input in NodeInput::ALL {
        let kept = old.join(input).filter(|_| node.tool.takes(input));
        *node.join_mut(input) = kept.map(str::to_string);
    }
    let patterns = node.tool.tracker().map(|t| t.patterns.len());
    for n in &mut c.nodes {
        for input in NodeInput::ALL {
            if n.join(input) == Some(name) {
                let fits = n.tool.takes_from(input, &node.tool);
                *n.join_mut(input) = fits.then(|| node.name.clone());
            }
        }
        if let Some(k) = n.connect.as_mut().filter(|k| k.tracker == name) {
            let kept = patterns.is_some_and(|m| k.pattern.is_none_or(|q| q as usize <= m));
            match kept {
                true => k.tracker = node.name.clone(),
                false => n.connect = None,
            }
        }
        n.connect_numbers
            .retain(|k| k.tracker != name || patterns.is_some());
        for k in n.connect_numbers.iter_mut().filter(|k| k.tracker == name) {
            k.tracker = node.name.clone();
        }
    }
    c.nodes.insert(i, node);
}

pub fn paste(p: &mut Project, id: &str, nodes: Vec<Node>, to: Landing) -> Result<Value> {
    let nodes = nodes.iter().map(node_checked).collect::<Result<Vec<_>>>()?;
    let takes = p.clip(id).is_some_and(super::motion::takes);
    let c = comp_of(p, id)?;
    let spot = match to {
        Landing::After(a) => {
            let a = &c.nodes[found(c, id, a)?];
            [a.place[0] + 1.0, a.place[1]]
        }
        Landing::Over(r) => {
            if nodes.len() != 1 {
                return Err(Error::usage("comp.paste with `replace` takes one node"));
            }
            c.nodes[found(c, id, r)?].place
        }
        Landing::At(at) if at.iter().all(|v| v.is_finite()) => at,
        Landing::At(_) => {
            return Err(Error::invalid("a node's place is two finite numbers"));
        }
        Landing::Apart => apart(c),
    };
    let mut d = c.clone();
    let start = d.nodes.len();
    for n in &nodes {
        one_of(&d, &n.tool, id)?;
        let mut node = n.clone();
        if d.node(&node.name).is_some() {
            node.name = d.copy_name(&node.name);
        }
        d.nodes.push(node);
    }
    let names: Vec<String> = d.nodes[start..].iter().map(|n| n.name.clone()).collect();
    let Some(last) = names.last().cloned() else {
        return Err(Error::usage("comp.paste has no node to paste"));
    };
    let copied = |old: &str| {
        let i = nodes.iter().position(|n| n.name == old)?;
        names.get(i).cloned()
    };
    for k in start..d.nodes.len() {
        let mut node = d.nodes[k].clone();
        kept_paths(&mut node, takes);
        kept_connect(&d, &mut node, &copied);
        d.nodes[k] = node;
    }
    if let [_] = names.as_slice()
        && let Some(mut node) = d.nodes.pop()
    {
        for input in NodeInput::ALL {
            *node.join_mut(input) = None;
        }
        match to {
            Landing::After(a) => insert(&mut d, node, Some(a), id)?,
            Landing::Over(r) => replaced(&mut d, node, r),
            Landing::At(_) => {
                node.place = spot;
                d.nodes.push(node);
            }
            Landing::Apart => insert(&mut d, node, None, id)?,
        }
    } else {
        let renamed = |old: Option<&str>| {
            let i = nodes.iter().position(|n| Some(n.name.as_str()) == old)?;
            names.get(i).cloned()
        };
        let corner = nodes.iter().fold([f64::INFINITY; 2], |a, n| {
            [a[0].min(n.place[0]), a[1].min(n.place[1])]
        });
        for (k, n) in nodes.iter().enumerate() {
            let m = &mut d.nodes[start + k];
            for input in NodeInput::ALL {
                *m.join_mut(input) = renamed(n.join(input));
            }
            m.place = [
                n.place[0] - corner[0] + spot[0],
                n.place[1] - corner[1] + spot[1],
            ];
        }
    }
    *c = d;
    tidied(p, id)?;
    Ok(json!({ "clip": id, "node": last, "nodes": names }))
}

pub fn connect(
    p: &mut Project,
    id: &str,
    name: &str,
    input: NodeInput,
    from: Option<&str>,
) -> Result<()> {
    let c = kept(p, id)?;
    let i = found(c, id, name)?;
    let tool = c.nodes[i].tool.clone();
    if !tool.takes(input) {
        return Err(Error::invalid(format!(
            "{name} ({}) has no {}",
            tool.label(),
            input.label()
        )));
    }
    if let Some(from) = from {
        let source = &c.nodes[found(c, id, from)?].tool;
        if !tool.takes_from(input, source) {
            return Err(Error::invalid(format!(
                "{from} ({}) does not fit: a picture input takes a node that gives a picture, the effect mask of a tool takes a mask or a picture, and the other mask inputs take a mask",
                source.label()
            )));
        }
    }
    *c.nodes[i].join_mut(input) = from.map(str::to_string);
    if let Some(at) = c.loops() {
        return Err(Error::invalid(format!(
            "that join makes a loop through {at}"
        )));
    }
    Ok(())
}

pub fn rename(p: &mut Project, id: &str, name: &str, to: &str) -> Result<Value> {
    let c = kept(p, id)?;
    let i = found(c, id, name)?;
    let next = cleaned(to);
    if next.is_empty() {
        return Err(Error::invalid(format!(
            "{to:?} has no letters: a name keeps letters, digits and _, with no digit first"
        )));
    }
    if next != name && c.node(&next).is_some() {
        return Err(Error::invalid(format!(
            "{id}'s composition has a node {next} already"
        )));
    }
    for n in &mut c.nodes {
        for input in NodeInput::ALL {
            if n.join(input) == Some(name) {
                *n.join_mut(input) = Some(next.clone());
            }
        }
        if let Some(k) = n.connect.as_mut().filter(|k| k.tracker == name) {
            k.tracker = next.clone();
        }
        for k in n.connect_numbers.iter_mut().filter(|k| k.tracker == name) {
            k.tracker = next.clone();
        }
    }
    c.nodes[i].name = next.clone();
    super::motion::tracker_renamed(p, id, name, &next);
    Ok(json!({ "clip": id, "node": next }))
}

pub fn remove(p: &mut Project, id: &str, name: &str) -> Result<()> {
    let c = kept(p, id)?;
    let gone = c.nodes.remove(found(c, id, name)?);
    let through = match gone.tool.is_mask() {
        true => NodeInput::EffectMask,
        false => NodeInput::Input,
    };
    let next = gone.join(through).filter(|_| gone.tool.takes(through));
    let next_tool = next.and_then(|n| c.node(n)).map(|n| n.tool.clone());
    for n in &mut c.nodes {
        if n.connect.as_ref().is_some_and(|k| k.tracker == name) {
            n.connect = None;
        }
        n.connect_numbers.retain(|k| k.tracker != name);
        for input in NodeInput::ALL {
            if n.join(input) == Some(name) {
                let fits = next_tool
                    .as_ref()
                    .is_some_and(|t| n.tool.takes_from(input, t));
                *n.join_mut(input) = next.filter(|_| fits).map(str::to_string);
            }
        }
    }
    tidied(p, id)?;
    super::motion::tracker_removed(p, id, name);
    Ok(())
}

fn pair_center(raw: Option<Vec<f64>>, what: &str, to: &mut Option<[f64; 2]>) -> Result<()> {
    if let Some(c) = raw {
        let [x, y] = c[..] else {
            return Err(Error::invalid(format!(
                "a {what}'s center is two numbers, [x, y]"
            )));
        };
        *to = Some([x, y]);
    }
    Ok(())
}

fn applied(
    n: &Node,
    change: &NodeChange,
    timeline: TimelineSpace,
    frame: Option<i64>,
) -> Result<Node> {
    let mut next = n.clone();
    let mut left = change.clone();
    take_fields!(&mut left => &mut next; taken: pass_through, locked, place);
    if let Some(connect) = left.connect.take() {
        next.connect = connect;
        if next.connect.is_some() {
            next.center_to_usual();
        }
    }
    if let Some(numbers) = left.connect_numbers.take() {
        next.connect_numbers = numbers;
        let values: Vec<EffectValue> = next.connect_numbers.iter().map(|k| k.value).collect();
        for v in values {
            next.value_to_usual(v);
        }
    }
    if next.tool.works() {
        given(&mut left.blend, &mut next.blend);
    }
    if next.tool.multiplies() {
        taken(&mut left.multiply_by_mask, &mut next.multiply_by_mask);
    }
    if next.tool.takes_picture_mask() {
        take_fields!(&mut left => &mut next; given: mask_channel, mask_range, mask_clip);
    }
    if matches!(
        &next.tool,
        Tool::Effect(crate::model::EffectKind::GaussianBlur(_))
    ) {
        taken(&mut left.values.blur_alpha, &mut next.blur_alpha);
    }
    if matches!(
        &next.tool,
        Tool::Effect(crate::model::EffectKind::ColorSpaceTransform(_))
    ) {
        taken(
            &mut left.pre_divide_post_multiply,
            &mut next.pre_divide_post_multiply,
        );
    }
    let polygon = matches!(next.tool, Tool::Polygon(_));
    let rectangle = matches!(next.tool, Tool::Rectangle(_));
    match &mut next.tool {
        Tool::Blur(b) => {
            take_fields!(&mut left => b;
                given: filter, y_size, passes, clipping, channels;
                taken: lock_xy
            );
            given(&mut left.values.size, &mut b.size);
        }
        Tool::Effect(kind) => kind_applied(kind, &mut left.values, timeline)?,
        Tool::Ellipse(m) | Tool::Rectangle(m) | Tool::Polygon(m) => {
            take_fields!(&mut left => m;
                given: level, soft_edge, filter, passes, border_width, paint_mode, clipping;
                taken: solid, show_view_controls
            );
            taken(&mut left.values.invert, &mut m.invert);
            pair_center(left.values.center.take(), "mask", &mut m.center)?;
            if polygon {
                take_fields!(&mut left => m;
                    given: fill_method, z_rotation, x_rotation, y_rotation;
                    taken: points
                );
                given(&mut left.values.size, &mut m.size);
            } else {
                take_fields!(&mut left => m; given: width, height, angle);
            }
            if rectangle {
                take_fields!(&mut left => m; given: corner_radius, join_style);
            }
        }
        Tool::Bitmap(b) => {
            take_fields!(&mut left => b;
                given: level, soft_edge, filter, passes, paint_mode, clipping
            );
            take_fields!(&mut left => b;
                map: mask_channel => channel, mask_range => range, mask_clip => clip
            );
            taken(&mut left.values.invert, &mut b.invert);
        }
        Tool::Tracker(t) => {
            let k = left.pattern.take().unwrap_or(1);
            let touched = left.pattern_name.is_some()
                || left.pattern_enabled.is_some()
                || left.pattern_center.is_some()
                || left.pattern_width.is_some()
                || left.pattern_height.is_some()
                || left.pattern_offset.is_some()
                || left.search_width.is_some()
                || left.search_height.is_some()
                || left.pattern_channel.is_some()
                || left.pattern_handle
                || left.remove_pattern;
            if touched {
                let i = (k as usize)
                    .checked_sub(1)
                    .filter(|i| *i < t.patterns.len());
                let Some(i) = i else {
                    return Err(super::motion::no_pattern(&n.name, k, t.patterns.len()));
                };
                let pattern = &mut t.patterns[i];
                taken(&mut left.pattern_name, &mut pattern.name);
                taken(&mut left.pattern_enabled, &mut pattern.enabled);
                take_fields!(&mut left => pattern; map:
                    pattern_center => center, pattern_width => width, pattern_height => height,
                    pattern_offset => offset, search_width => search_width,
                    search_height => search_height, pattern_channel => channel
                );
                left.pattern_handle = false;
                if left.remove_pattern {
                    t.remove_pattern(i);
                    t.pivot_tracker = match t.pivot_pattern().cmp(&k) {
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => {
                            Some(t.pivot_pattern() - 1).filter(|p| *p != 1)
                        }
                        std::cmp::Ordering::Less => t.pivot_tracker,
                    };
                    t.corners = t.corners_without(k);
                    left.remove_pattern = false;
                }
            }
            if left.add_pattern {
                t.push_pattern(t.next_pattern(PatternKind::Model));
                left.add_pattern = false;
            }
            if left.add_point {
                t.push_pattern(t.next_pattern(PatternKind::Point));
                left.add_point = false;
            }
            if left.operation.is_some_and(TrackerOperation::takes_corners) {
                while t.patterns.len() < Tracker::CORNER_PATTERNS.len() {
                    t.push_pattern(t.next_pattern(PatternKind::Model));
                }
            }
            take_fields!(&mut left => t;
                given: operation, mapping_type, corners, merge, edges, filter_method,
                       window_method, apply_mode, operator, subtractive_additive, pivot_type,
                       pivot_tracker, pivot, reference_time, custom_time, intermediate_points,
                       fade_frames, adaptive_mode, match_tolerance, path_center, find;
                taken: flatten_transform, match_position, match_rotation, match_scaling
            );
        }
        Tool::Merge(m) => {
            pair_center(left.values.center.take(), "merge", &mut m.center)?;
            given(&mut left.values.size, &mut m.size);
            take_fields!(&mut left => m;
                given: angle, edges, filter_method, window_method, apply_mode, operator,
                       subtractive_additive, alpha_gain, burn_in, clamp_coverage, reference_width,
                       reference_height, foreground_z_offset, background_subtractive_additive;
                taken: flip_horizontal, flip_vertical, invert_transform, flatten_transform,
                       auto_resolution, depth_merge
            );
        }
        Tool::TextPlus(t) => {
            if let Some(mods) = left.modifiers.take() {
                t.modifiers = mods;
            }
            if let Some(m) = left.modifier.take() {
                modifier_applied(t, m, &mut left, frame)?;
            } else {
                pair_center(left.values.center.take(), "text", &mut t.center)?;
                given(&mut left.values.size, &mut t.size);
                take_fields!(&mut left => t;
                    given: font, style, tracking, line_spacing, vertical_anchor, horizontal_anchor,
                           vertical_justify, horizontal_justify, layout_type, width, height,
                           wrap_to_box, fit_characters, layout_size, position_on_path, word_spacing,
                           x_rotation, y_rotation, rotation_order, sort_by, center_z, perspective,
                           angle;
                    taken: text, clip_to_box, path, tabs
                );
                take_fields!(&mut left => t; map:
                    character_pivot => character.pivot, character_angle => character.angle,
                    character_shear_x => character.shear_x, character_shear_y => character.shear_y,
                    character_size_x => character.size_x, character_size_y => character.size_y,
                    character_pivot_z => character.pivot_z,
                    character_x_rotation => character.x_rotation,
                    character_y_rotation => character.y_rotation,
                    character_rotation_order => character.rotation_order,
                    word_pivot => word.pivot, word_angle => word.angle,
                    word_shear_x => word.shear_x, word_shear_y => word.shear_y,
                    word_size_x => word.size_x, word_size_y => word.size_y,
                    word_pivot_z => word.pivot_z, word_x_rotation => word.x_rotation,
                    word_y_rotation => word.y_rotation, word_rotation_order => word.rotation_order,
                    line_pivot => line.pivot, line_angle => line.angle,
                    line_shear_x => line.shear_x, line_shear_y => line.shear_y,
                    line_size_x => line.size_x, line_size_y => line.size_y,
                    line_pivot_z => line.pivot_z, line_x_rotation => line.x_rotation,
                    line_y_rotation => line.y_rotation, line_rotation_order => line.rotation_order
                );
                shading_applied(t.element_mut(element_of(&mut left)?), &mut left)?;
            }
        }
        Tool::Background(b) => background_applied(b, &mut left),
        Tool::FastNoise(f) => noise_applied(f, &mut left)?,
        Tool::Plasma(p) => plasma_applied(p, &mut left),
        Tool::Mandelbrot(m) => mandelbrot_applied(m, &mut left),
        Tool::DaySky(s) => sky_applied(s, &mut left),
        Tool::MediaIn | Tool::MediaOut => {}
    }
    if left != NodeChange::default() {
        return Err(Error::invalid(format!(
            "comp.set has a value that {} ({}) doesn't have",
            n.name,
            n.tool.label()
        )));
    }
    Ok(next)
}

fn background_applied(b: &mut Background, left: &mut NodeChange) {
    take_fields!(left => b;
        given: fill, gradient_type, start, end, interpolation_space, repeat, sub_pixel;
        taken: stops
    );
    given(&mut left.values.offset, &mut b.offset);
    for c in Corner::ALL {
        let from = match c {
            Corner::TopLeft => &mut left.top_left,
            Corner::TopRight => &mut left.top_right,
            Corner::BottomLeft => &mut left.bottom_left,
            Corner::BottomRight => &mut left.bottom_right,
        };
        given(from, b.corner_mut(c));
    }
    image_applied(&mut b.image, left);
}

fn image_applied(image: &mut ImageFormat, left: &mut NodeChange) {
    if let Some(mut i) = left.image.take() {
        take_fields!(&mut i => image;
            given: width, height, pixel_aspect, process_mode, depth, color_space;
            taken: auto_resolution, remove_curve
        );
        if let Some(v) = i.global_in.take() {
            image.global_in = v;
        }
        if let Some(v) = i.global_out.take() {
            image.global_out = v;
        }
    }
}

fn noise_applied(f: &mut FastNoise, left: &mut NodeChange) -> Result<()> {
    pair_center(left.values.center.take(), "fast noise", &mut f.center)?;
    take_fields!(left => f;
        given: detail, brightness, contrast, scale, y_scale, angle, seethe, seethe_rate, coloring,
               color1, color2, interpolation_space, repeat, sub_pixel;
        taken: discontinuous, inverted, lock_xy, stops
    );
    given(&mut left.values.offset, &mut f.offset);
    image_applied(&mut f.image, left);
    Ok(())
}

fn plasma_applied(p: &mut Plasma, left: &mut NodeChange) {
    let changes = [
        (
            &mut left.circle1_shape,
            &mut left.circle1_center,
            &mut left.circle1_scale,
        ),
        (
            &mut left.circle2_shape,
            &mut left.circle2_center,
            &mut left.circle2_scale,
        ),
        (
            &mut left.circle3_shape,
            &mut left.circle3_center,
            &mut left.circle3_scale,
        ),
        (
            &mut left.circle4_shape,
            &mut left.circle4_center,
            &mut left.circle4_scale,
        ),
    ];
    for (c, (shape, center, scale)) in p.circles.iter_mut().zip(changes) {
        given(shape, &mut c.shape);
        given(center, &mut c.center);
        given(scale, &mut c.scale);
    }
    take_fields!(left => p;
        given: scale, circle_operation, phase, red_phase, green_phase, blue_phase, alpha_phase
    );
    image_applied(&mut p.image, left);
}

fn mandelbrot_applied(m: &mut Mandelbrot, left: &mut NodeChange) {
    take_fields!(left => m;
        given: x_position, y_position, zoom, escape_limit, iterations, gradient_method,
               gradient_curve, red_repetitions, green_repetitions, blue_repetitions,
               alpha_repetitions, red_phase, green_phase, blue_phase, alpha_phase
    );
    given(&mut left.values.rotation, &mut m.rotation);
    image_applied(&mut m.image, left);
}

fn sky_applied(s: &mut DaySky, left: &mut NodeChange) {
    take_fields!(left => s;
        given: latitude, longitude, time, turbidity, exposure, horizon_brightness,
               horizon_luminance, circumsolar_intensity, circumsolar_width, backscattered_light,
               day, month;
        taken: tone_mapping
    );
    image_applied(&mut s.image, left);
}

fn element_of(change: &mut NodeChange) -> Result<u8> {
    let k = change.element.take().unwrap_or(1);
    match (1..=ShadingElement::ELEMENTS).contains(&k) {
        true => Ok(k),
        false => Err(Error::invalid("a text's shading elements are 1 to 8")),
    }
}

fn shading_applied(s: &mut ShadingElement, left: &mut NodeChange) -> Result<()> {
    if let Some(c) = left.values.color.take() {
        let [r, g, b] = c[..] else {
            return Err(Error::invalid("a text's color is three numbers, [r, g, b]"));
        };
        s.color = Some([r, g, b]);
    }
    given(&mut left.values.opacity, &mut s.opacity);
    if let Some(path) = left.image_file.take() {
        s.image_file = Some(path.to_string_lossy().into_owned());
    }
    take_fields!(left => s;
        given: enabled, appearance, thickness, join_style, border_level, extend_horizontal,
               extend_vertical, round, softness_x, softness_y, softness_glow, softness_blend,
               color_type, mapping_level, mapping_angle, mapping_size, mapping_aspect,
               shading_mapping, image_sampling, image_edges, image_source,
               clip_offset, clip_extend, brush, priority;
        taken: outside_only, softness_on_fill, stops
    );
    take_fields!(left => s; map:
        element_name => name, shading_offset => offset, shading_offset_z => offset_z,
        shading_pivot => transform.pivot, shading_pivot_z => transform.pivot_z,
        shading_angle => transform.angle, shading_x_rotation => transform.x_rotation,
        shading_y_rotation => transform.y_rotation, shading_shear_x => transform.shear_x,
        shading_shear_y => transform.shear_y, shading_size_x => transform.size_x,
        shading_size_y => transform.size_y
    );
    Ok(())
}

fn modifier_index(count: usize, m: u32) -> Result<usize> {
    (m as usize)
        .checked_sub(1)
        .filter(|&i| i < count)
        .ok_or_else(|| {
            Error::invalid(format!(
                "text modifier {m} does not exist (node has {count})"
            ))
        })
}

fn char_shading_patch(element: u8, left: &mut NodeChange) -> Result<CharacterShading> {
    let mut s = CharacterShading {
        element,
        ..CharacterShading::default()
    };
    if let Some(c) = left.values.color.take() {
        let [r, g, b] = c[..] else {
            return Err(Error::invalid("a text's color is three numbers, [r, g, b]"));
        };
        s.color = Some([r, g, b]);
    }
    given(&mut left.values.opacity, &mut s.opacity);
    take_fields!(left => &mut s;
        given: enabled, appearance, thickness, outside_only, join_style, border_level,
               extend_horizontal, extend_vertical, round, softness_x, softness_y, softness_glow,
               softness_blend, softness_on_fill, priority, mapping_angle, mapping_size,
               mapping_aspect
    );
    take_fields!(left => &mut s; map:
        shading_offset => offset, shading_offset_z => offset_z,
        shading_pivot => transform.pivot, shading_pivot_z => transform.pivot_z,
        shading_angle => transform.angle, shading_x_rotation => transform.x_rotation,
        shading_y_rotation => transform.y_rotation, shading_shear_x => transform.shear_x,
        shading_shear_y => transform.shear_y, shading_size_x => transform.size_x,
        shading_size_y => transform.size_y
    );
    Ok(s)
}

fn modifier_applied(
    t: &mut crate::model::TextPlus,
    m: u32,
    left: &mut NodeChange,
    frame: Option<i64>,
) -> Result<()> {
    let i = modifier_index(t.modifiers.len(), m)?;
    match &mut t.modifiers[i] {
        TextModifier::TextScramble(ts) => {
            given(&mut left.randomness, &mut ts.randomness);
        }
        TextModifier::Follower(f) => {
            given(&mut left.values.size, &mut f.size);
            take_fields!(left => f;
                given: tracking, line_spacing, vertical_anchor, horizontal_anchor, word_spacing,
                       character_offset, character_offset_z
            );
            take_fields!(left => f; map:
                character_pivot => character.pivot, character_angle => character.angle,
                character_shear_x => character.shear_x, character_shear_y => character.shear_y,
                character_size_x => character.size_x, character_size_y => character.size_y,
                character_pivot_z => character.pivot_z,
                character_x_rotation => character.x_rotation,
                character_y_rotation => character.y_rotation,
                character_rotation_order => character.rotation_order,
                word_pivot => word.pivot, word_angle => word.angle,
                word_shear_x => word.shear_x, word_shear_y => word.shear_y,
                word_size_x => word.size_x, word_size_y => word.size_y,
                word_pivot_z => word.pivot_z, word_x_rotation => word.x_rotation,
                word_y_rotation => word.y_rotation, word_rotation_order => word.rotation_order,
                line_pivot => line.pivot, line_angle => line.angle,
                line_shear_x => line.shear_x, line_shear_y => line.shear_y,
                line_size_x => line.size_x, line_size_y => line.size_y,
                line_pivot_z => line.pivot_z, line_x_rotation => line.x_rotation,
                line_y_rotation => line.y_rotation, line_rotation_order => line.rotation_order
            );
            shading_applied(f.element_mut(element_of(left)?), left)?;
        }
        TextModifier::CharacterLevelStyling(cls) => {
            let range = left.char_range.take();
            let clear = left.clear_char_styling.take().unwrap_or(false);
            let element = element_of(left)?;
            let next_styles = if clear {
                if let Some([a, b]) = range
                    && a >= b
                {
                    return Err(Error::invalid("char_range needs start less than end"));
                }
                let base = if cls.style_keys.is_empty() {
                    &cls.styles
                } else {
                    let Some(f) = frame else {
                        return Err(Error::usage(
                            "character level styling has keyframes: give `frame`",
                        ));
                    };
                    crate::text_modifiers::cls_styles_at(cls, f as f64)
                };
                crate::text_modifiers::clear_style_range(base, range)
            } else {
                let Some([start, end]) = range else {
                    return Err(Error::usage(
                        "character level styling edit needs `char_range` or `clear_char_styling`",
                    ));
                };
                if start >= end {
                    return Err(Error::invalid("char_range needs start less than end"));
                }
                let mut patch = CharacterStyle {
                    start,
                    end,
                    ..CharacterStyle::default()
                };
                given(&mut left.values.size, &mut patch.size);
                take_fields!(left => &mut patch;
                    given: font, style, tracking, underline, strikeout
                );
                take_fields!(left => &mut patch; map:
                    character_offset => offset, character_offset_z => offset_z,
                    character_pivot => transform.pivot, character_angle => transform.angle,
                    character_shear_x => transform.shear_x, character_shear_y => transform.shear_y,
                    character_size_x => transform.size_x, character_size_y => transform.size_y,
                    character_pivot_z => transform.pivot_z,
                    character_x_rotation => transform.x_rotation,
                    character_y_rotation => transform.y_rotation,
                    character_rotation_order => transform.rotation_order
                );
                let sh = char_shading_patch(element, left)?;
                if !sh.is_empty() {
                    patch.shading.push(sh);
                }
                let base = if cls.style_keys.is_empty() {
                    &cls.styles
                } else {
                    let Some(f) = frame else {
                        return Err(Error::usage(
                            "character level styling has keyframes: give `frame`",
                        ));
                    };
                    crate::text_modifiers::cls_styles_at(cls, f as f64)
                };
                crate::text_modifiers::apply_style_range(base, patch)
            };
            if cls.style_keys.is_empty() {
                cls.styles = next_styles;
            } else if let Some(f) = frame {
                match cls.style_keys.iter_mut().find(|k| k.frame == f) {
                    Some(k) => k.styles = next_styles,
                    None => {
                        cls.style_keys.push(CharacterStyleKey {
                            frame: f,
                            styles: next_styles,
                        });
                        cls.style_keys.sort_by_key(|k| k.frame);
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn probed<K: Keyed>(k: &mut K, fill: f64) -> Vec<EffectValue> {
    let values: Vec<EffectValue> = (EffectValue::ALL.into_iter())
        .filter(|v| k.takes(*v))
        .collect();
    for v in &values {
        k.write(*v, if v.switch() { fill } else { f64::NAN });
    }
    values
}

fn named<K: Keyed>(values: Vec<EffectValue>, (off, on): (&K, &K)) -> Vec<EffectValue> {
    (values.into_iter())
        .filter(|v| off.takes(*v) && !off.plain(*v).is_nan() && off.plain(*v) == on.plain(*v))
        .collect()
}

type Probe = (Node, Vec<EffectValue>, Vec<EffectValue>, Vec<EffectValue>);

fn named_values(
    n: &Node,
    change: &NodeChange,
    timeline: TimelineSpace,
    frame: Option<i64>,
) -> Result<(Vec<EffectValue>, Vec<EffectValue>, Vec<EffectValue>)> {
    let k = element_of(&mut change.clone())?;
    let m = change.modifier.filter(|_| change.modifiers.is_none());
    let i = change.pattern.unwrap_or(1).saturating_sub(1) as usize;
    let probe = |fill: f64| -> Result<Probe> {
        let mut probe = n.clone();
        let values = probed(&mut probe, fill);
        let mut mod_vals = Vec::new();
        let parts = match &mut probe.tool {
            Tool::TextPlus(t) if m.is_some() => {
                let idx = modifier_index(t.modifiers.len(), m.unwrap())?;
                match &mut t.modifiers[idx] {
                    TextModifier::TextScramble(ts) => {
                        mod_vals = probed(ts, fill);
                        Vec::new()
                    }
                    TextModifier::Follower(f) => {
                        mod_vals = probed(f.as_mut(), fill);
                        probed(f.element_mut(k), fill)
                    }
                    _ => Vec::new(),
                }
            }
            Tool::TextPlus(t) => probed(t.element_mut(k), fill),
            Tool::Tracker(t) => (t.patterns.get_mut(i)).map_or_else(Vec::new, |p| probed(p, fill)),
            _ => Vec::new(),
        };
        Ok((
            applied(&probe, change, timeline, frame)?,
            values,
            parts,
            mod_vals,
        ))
    };
    let (off, values, parts, mod_vals) = probe(0.0)?;
    let (on, _, _, _) = probe(1.0)?;
    let (parted, modded) = match (&off.tool, &on.tool) {
        (Tool::TextPlus(a), Tool::TextPlus(b)) if m.is_some() => {
            let idx = (m.unwrap() as usize).saturating_sub(1);
            match (a.modifiers.get(idx), b.modifiers.get(idx)) {
                (Some(TextModifier::TextScramble(x)), Some(TextModifier::TextScramble(y))) => {
                    (Vec::new(), named(mod_vals, (x, y)))
                }
                (Some(TextModifier::Follower(x)), Some(TextModifier::Follower(y))) => (
                    named(parts, (&x.element(k), &y.element(k))),
                    named(mod_vals, (x.as_ref(), y.as_ref())),
                ),
                _ => (Vec::new(), Vec::new()),
            }
        }
        (Tool::TextPlus(a), Tool::TextPlus(b)) => {
            (named(parts, (&a.element(k), &b.element(k))), Vec::new())
        }
        (Tool::Tracker(a), Tool::Tracker(b)) => match (a.patterns.get(i), b.patterns.get(i)) {
            (Some(a), Some(b)) => (named(parts, (a, b)), Vec::new()),
            _ => (Vec::new(), Vec::new()),
        },
        _ => (Vec::new(), Vec::new()),
    };
    Ok((named(values, (&off, &on)), parted, modded))
}

fn gradient_keyed_into(
    was_keys: &[GradientKey],
    was_stops: &[GradientStop],
    next_keys: &mut Vec<GradientKey>,
    next_stops: &[GradientStop],
    (name, frame): (&str, Option<i64>),
) -> Result<()> {
    if was_keys.is_empty() {
        return Ok(());
    }
    let Some(frame) = frame else {
        return Err(Error::usage(format!(
            "{name}'s gradient has keyframes: give `frame` for the keyframe"
        )));
    };
    let mut to = next_stops.to_vec();
    to.sort_by(|a, b| a.position.total_cmp(&b.position));
    let had = gradient_stops_at(was_keys, was_stops, frame as f64);
    if to != had {
        match next_keys.iter_mut().find(|k| k.frame == frame) {
            Some(k) => k.stops = to,
            None => {
                next_keys.push(GradientKey {
                    frame,
                    stops: to,
                    ease: None,
                });
                next_keys.sort_by_key(|k| k.frame);
            }
        }
    }
    Ok(())
}

fn keyed_into<K: Keyed>(
    was: &K,
    next: &mut K,
    named: &[EffectValue],
    (name, frame): (&str, Option<i64>),
) -> Result<()> {
    let keyed: Vec<EffectValue> = was.key_list().iter().map(|k| k.value).collect();
    for value in keyed.into_iter().filter(|v| named.contains(v)) {
        let Some(frame) = frame else {
            return Err(Error::usage(format!(
                "{name}'s {} has keyframes: give `frame` for the keyframe",
                value.name().replace('_', " ")
            )));
        };
        let to = next.point(value);
        if to != was.point_at(value, frame as f64) {
            next.put_point(value, frame, to);
        }
        next.write_point(value, was.point(value));
    }
    Ok(())
}

pub fn set(
    p: &mut Project,
    id: &str,
    name: &str,
    change: &NodeChange,
    frame: Option<i64>,
    timeline: TimelineSpace,
) -> Result<()> {
    if *change == NodeChange::default() {
        return Err(Error::usage("comp.set needs a value to change"));
    }
    let modes = NodeChange {
        place: change.place,
        pass_through: change.pass_through,
        locked: change.locked,
        ..NodeChange::default()
    };
    let unlocks = change.locked == Some(false);
    if *change != modes && !unlocks && node_of(p, id, name).is_some_and(|n| n.locked) {
        return Err(locked(name));
    }
    let mut change = change.clone();
    handle_checked(p, id, name, &change, frame)?;
    let cleared = trimmed(p, id, name, &mut change, frame)?;
    moved_path(p, id, name, &mut change, frame)?;
    left_point(p, id, name, &mut change, frame)?;
    let left = left_numbers(p, id, name, &change, frame, timeline)?;
    let pattern = change.pattern.unwrap_or(1);
    let size = p
        .clip(id)
        .map(|c| crate::composition::composition_size(p, c));
    let c = kept(p, id)?;
    let i = found(c, id, name)?;
    let n = &mut c.nodes[i];
    reference_kept(n, &mut change, size)?;
    let change = &change;
    if matches!(change.connect, Some(Some(_))) && !n.keys_of(EffectValue::Center).is_empty() {
        return Err(Error::invalid(format!(
            "{name}'s center has keyframes: first remove them (comp.key), then connect it"
        )));
    }
    let added = change.connect_numbers.iter().flatten();
    if let Some(k) = added
        .filter(|k| !n.connect_numbers.contains(k))
        .find(|k| !n.keys_of(k.value).is_empty())
    {
        return Err(Error::invalid(format!(
            "{name}'s {} has keyframes: first remove them (comp.key), then connect it",
            k.value.name()
        )));
    }
    let mut next = applied(n, change, timeline, frame)?;
    if let (Tool::Tracker(was), Tool::Tracker(t)) = (&n.tool, &mut next.tool) {
        selected(t, was, change, (pattern, frame, cleared));
    }
    let (named, parted, modded) = named_values(n, change, timeline, frame)?;
    keyed_into(&*n, &mut next, &named, (name, frame))?;
    if let Some(stops) = &change.stops {
        if stops.is_empty() {
            match &mut next.tool {
                Tool::Background(now) => {
                    now.stops.clear();
                    now.stop_keys.clear();
                }
                Tool::FastNoise(now) => {
                    now.stops.clear();
                    now.stop_keys.clear();
                }
                _ => {}
            }
        } else {
            match (&n.tool, &mut next.tool) {
                (Tool::Background(was), Tool::Background(now)) => {
                    gradient_keyed_into(
                        &was.stop_keys,
                        was.colors(),
                        &mut now.stop_keys,
                        &now.stops,
                        (name, frame),
                    )?;
                    if !was.stop_keys.is_empty() {
                        now.stops = was.stops.clone();
                    }
                }
                (Tool::FastNoise(was), Tool::FastNoise(now)) => {
                    gradient_keyed_into(
                        &was.stop_keys,
                        was.colors(),
                        &mut now.stop_keys,
                        &now.stops,
                        (name, frame),
                    )?;
                    if !was.stop_keys.is_empty() {
                        now.stops = was.stops.clone();
                    }
                }
                _ => {}
            }
        }
    }
    match (&n.tool, &mut next.tool) {
        (Tool::TextPlus(was), Tool::TextPlus(now)) if change.modifier.is_some() => {
            let idx = (change.modifier.unwrap() as usize).saturating_sub(1);
            let k = change.element.unwrap_or(1);
            match (was.modifiers.get(idx), now.modifiers.get_mut(idx)) {
                (Some(TextModifier::TextScramble(w)), Some(TextModifier::TextScramble(m))) => {
                    keyed_into(w, m, &modded, (name, frame))?;
                }
                (Some(TextModifier::Follower(w)), Some(TextModifier::Follower(m))) => {
                    keyed_into(w.as_ref(), m.as_mut(), &modded, (name, frame))?;
                    keyed_into(&w.element(k), m.element_mut(k), &parted, (name, frame))?;
                }
                _ => {}
            }
        }
        (Tool::TextPlus(was), Tool::TextPlus(now)) => {
            let k = change.element.unwrap_or(1);
            keyed_into(&was.element(k), now.element_mut(k), &parted, (name, frame))?;
        }
        (Tool::Tracker(was), Tool::Tracker(now)) if was.patterns.len() == now.patterns.len() => {
            let i = pattern.saturating_sub(1) as usize;
            if let (Some(w), Some(p)) = (was.patterns.get(i), now.patterns.get_mut(i)) {
                keyed_into(w, p, &parted, (name, frame))?;
            }
        }
        _ => {}
    }
    for (v, x) in left {
        next.write(v, x);
    }
    *n = node_checked(&next)?;
    if change.remove_pattern {
        unhooked(c, name, pattern);
    }
    tidied(p, id)?;
    if change.remove_pattern {
        super::motion::pattern_removed(p, id, name, pattern);
    }
    Ok(())
}

fn handle_checked(
    p: &Project,
    id: &str,
    name: &str,
    change: &NodeChange,
    frame: Option<i64>,
) -> Result<()> {
    if !change.pattern_handle {
        return Ok(());
    }
    let boxed = change.pattern_center.is_some()
        || change.pattern_width.is_some()
        || change.pattern_height.is_some();
    if !boxed {
        return Err(Error::usage(
            "pattern_handle moves the box: give pattern_center, pattern_width or pattern_height",
        ));
    }
    if frame.is_none() {
        return Err(Error::usage(
            "pattern_handle needs frame: it becomes the Select Time of the pattern",
        ));
    }
    let k = change.pattern.unwrap_or(1);
    let kind = p
        .clip(id)
        .and_then(|c| super::motion::pattern_of(c, name, k).ok())
        .map(Pattern::kind);
    if kind.is_some_and(|x| x != PatternKind::Point) {
        return Err(Error::invalid(format!(
            "pattern {k} of {name} has no handle: only a point pattern has one"
        )));
    }
    Ok(())
}

fn selected(
    t: &mut Tracker,
    was: &Tracker,
    change: &NodeChange,
    (k, at, cleared): (u32, Option<i64>, bool),
) {
    let had = was
        .patterns
        .len()
        .saturating_sub(usize::from(change.remove_pattern));
    let from = had.min(t.patterns.len());
    for p in &mut t.patterns[from..] {
        p.select_time = at.or(p.select_time);
        p.placed = true;
    }
    let Some(i) = (k as usize).checked_sub(1) else {
        return;
    };
    let old = was.patterns.get(i).map(Pattern::middle);
    let Some(p) = t.patterns.get_mut(i) else {
        return;
    };
    if cleared {
        p.placed = false;
        p.tracked_center = None;
    }
    let boxed = change.pattern_center.is_some()
        || change.pattern_width.is_some()
        || change.pattern_height.is_some();
    if !boxed {
        return;
    }
    if change.pattern_handle {
        p.select_time = at;
        p.placed = true;
        if p.path.is_none() && p.tracked_center.is_none() {
            p.tracked_center = old;
        }
    } else if p.path.is_none() {
        p.tracked_center = None;
    }
}

fn node_of<'a>(p: &'a Project, id: &str, name: &str) -> Option<&'a Node> {
    p.clip(id)
        .and_then(|c| c.picture.as_ref())
        .and_then(|x| x.composition.as_ref())
        .and_then(|c| c.node(name))
}

pub(super) fn locked(name: &str) -> Error {
    Error::invalid(format!(
        "{name} is locked: first unlock it (comp.set with locked false)"
    ))
}

fn reference_locked(name: &str) -> Error {
    Error::invalid(format!(
        "{name}'s reference size is the size of the picture while auto_resolution is on"
    ))
}

fn reference_kept(n: &Node, change: &mut NodeChange, size: Option<(u32, u32)>) -> Result<()> {
    let Tool::Merge(m) = &n.tool else {
        return Ok(());
    };
    let auto = change.auto_resolution.unwrap_or(m.auto_resolution);
    if auto && (change.reference_width.is_some() || change.reference_height.is_some()) {
        return Err(reference_locked(&n.name));
    }
    let Some((w, h)) = size.filter(|_| m.auto_resolution && !auto) else {
        return Ok(());
    };
    let sizes = [
        (EffectValue::ReferenceWidth, w, &mut change.reference_width),
        (
            EffectValue::ReferenceHeight,
            h,
            &mut change.reference_height,
        ),
    ];
    for (v, pixels, to) in sizes {
        if n.keys_of(v).is_empty() {
            to.get_or_insert(f64::from(pixels));
        }
    }
    Ok(())
}

fn shown_at(p: &Project, id: &str, name: &str, frame: i64) -> Option<Node> {
    let c = p.clip(id)?;
    let mut comp = c.picture.as_ref()?.composition.as_ref()?.clone();
    crate::text_modifiers::tag_clip_context(&mut comp, p, c);
    let at = Frames::of(p, c).file(frame) as f64;
    let (w, h) = crate::composition::composition_size(p, c);
    let size = (f64::from(w), f64::from(h));
    comp.sampled(frame as f64, at, size).node(name).cloned()
}

fn left_point(
    p: &Project,
    id: &str,
    name: &str,
    change: &mut NodeChange,
    frame: Option<i64>,
) -> Result<()> {
    if change.connect != Some(None) || change.values.center.is_some() {
        return Ok(());
    }
    let Some(k) = node_of(p, id, name).and_then(|n| n.connect.as_ref()) else {
        return Ok(());
    };
    let Some(frame) = frame else {
        return Err(Error::usage(format!(
            "{name} stops following {}: give `frame`, whose point its center keeps",
            k.tracker
        )));
    };
    let shown = shown_at(p, id, name, frame);
    if let Some(([x, y], _)) = shown.and_then(|n| n.read_point(EffectValue::Center)) {
        change.values.center = Some(vec![x, y]);
    }
    Ok(())
}

fn left_numbers(
    p: &Project,
    id: &str,
    name: &str,
    change: &NodeChange,
    frame: Option<i64>,
    timeline: TimelineSpace,
) -> Result<Vec<(EffectValue, f64)>> {
    let (Some(numbers), Some(n)) = (&change.connect_numbers, node_of(p, id, name)) else {
        return Ok(Vec::new());
    };
    let (named, _, _) = named_values(n, change, timeline, frame)?;
    let gone: Vec<EffectValue> = (n.connect_numbers.iter())
        .map(|k| k.value)
        .filter(|v| !numbers.iter().any(|k| k.value == *v) && !named.contains(v))
        .collect();
    let Some(first) = gone.first() else {
        return Ok(Vec::new());
    };
    let Some(frame) = frame else {
        return Err(Error::usage(format!(
            "{name}'s {} stops following a tracker: give `frame`, whose value it keeps",
            first.name()
        )));
    };
    let Some(shown) = shown_at(p, id, name, frame) else {
        return Ok(Vec::new());
    };
    Ok(gone
        .into_iter()
        .filter_map(|v| Some((v, shown.read(v)?.0)))
        .collect())
}

fn unhooked(c: &mut Composition, tracker: &str, gone: u32) {
    for n in &mut c.nodes {
        let Some(k) = n.connect.as_mut().filter(|k| k.tracker == tracker) else {
            continue;
        };
        match k.pattern.map(|q| q.cmp(&gone)) {
            Some(std::cmp::Ordering::Equal) => n.connect = None,
            Some(std::cmp::Ordering::Greater) => k.pattern = k.pattern.map(|q| q - 1),
            _ => {}
        }
    }
}

fn trimmed(
    p: &mut Project,
    id: &str,
    name: &str,
    change: &mut NodeChange,
    frame: Option<i64>,
) -> Result<bool> {
    let Some(trim) = change.pattern_trim.take() else {
        return Ok(false);
    };
    let k = change.pattern.unwrap_or(1);
    let Some(m) = path_of(p, id, name, k)? else {
        return Ok(false);
    };
    let samples = m.samples.clone();
    let at = match (trim, frame) {
        (PatternTrim::All, _) => None,
        (_, Some(frame)) => p.clip(id).map(|c| Frames::of(p, c).file(frame)),
        (_, None) => {
            return Err(Error::usage(
                "pattern_trim start and end take off the samples before or after `frame`",
            ));
        }
    };
    let clear = match (trim, at) {
        (PatternTrim::Start, Some(at)) => samples.first().map(|s| [s.frame, at - 1]),
        (PatternTrim::End, Some(at)) => samples.last().map(|s| [at + 1, s.frame]),
        _ => None,
    };
    let clear = clear.filter(|[a, b]| a <= b);
    let left = |[a, b]: [i64; 2]| samples.iter().any(|s| s.frame < a || s.frame > b);
    let edge = at.and_then(|at| m.base_at(at as f64).map(|a| sample_of(at, &a)));
    match clear {
        Some(span) if left(span) => {
            let edge = edge.as_slice();
            let to = super::motion::PathChange {
                clear: Some(span),
                samples: Some(edge).filter(|e| !e.is_empty()),
                ..Default::default()
            };
            super::motion::set(p, id, (name, k), to)?;
            Ok(false)
        }
        None if trim != PatternTrim::All => Ok(false),
        _ => {
            let kept = frame
                .filter(|_| trim == PatternTrim::All)
                .and_then(|f| p.clip(id).map(|c| Frames::of(p, c).file(f)))
                .and_then(|f| m.base_at(f as f64));
            if let Some(a) = kept {
                change.pattern_center = Some([a.center[0], 1.0 - a.center[1]]);
            }
            super::motion::remove(p, id, name, Some(&[k]))?;
            Ok(true)
        }
    }
}

fn path_of(p: &Project, id: &str, name: &str, k: u32) -> Result<Option<MotionPath>> {
    let c = p
        .clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    Ok(super::motion::pattern_of(c, name, k)?.path.clone())
}

fn moved_path(
    p: &mut Project,
    id: &str,
    name: &str,
    change: &mut NodeChange,
    frame: Option<i64>,
) -> Result<()> {
    let boxed = change.pattern_center.is_some()
        || change.pattern_width.is_some()
        || change.pattern_height.is_some();
    let Some(frame) = frame.filter(|_| boxed && !change.pattern_handle) else {
        return Ok(());
    };
    let k = change.pattern.unwrap_or(1);
    let Some(m) = path_of(p, id, name, k).ok().flatten() else {
        return Ok(());
    };
    let Some((first, last)) = m.span() else {
        return Ok(());
    };
    let Some(source) = p.clip(id).map(|c| Frames::of(p, c).file(frame)) else {
        return Ok(());
    };
    let source = if m.tracked {
        source.clamp(first, last)
    } else {
        source
    };
    let Some(now) = m.base_at(source as f64) else {
        return Ok(());
    };
    let near = [source - 1, source + 1]
        .into_iter()
        .filter(|f| (first..=last).contains(f) && !m.samples.iter().any(|s| s.frame == *f));
    let mut samples: Vec<PathSample> = near
        .filter_map(|f| Some(sample_of(f, &m.area_at(f as f64)?)))
        .collect();
    let (lo, hi) = Pattern::SIDES;
    let sides = [change.pattern_width, change.pattern_height];
    if sides.iter().flatten().any(|v| !(lo..=hi).contains(v)) {
        return Err(Error::invalid(
            "a pattern's width and height are from 0.001 to 0.5",
        ));
    }
    let sample = PathSample {
        frame: source,
        center: change
            .pattern_center
            .map_or(now.center, |[x, y]| [x, 1.0 - y]),
        size: [
            change.pattern_width.unwrap_or(now.size[0]),
            change.pattern_height.unwrap_or(now.size[1]),
        ],
        rotation: now.rotation,
    };
    samples.push(sample);
    samples.sort_by_key(|s| s.frame);
    let to = super::motion::PathChange {
        samples: Some(&samples),
        ..Default::default()
    };
    super::motion::set(p, id, (name, k), to)?;
    change.pattern_center = None;
    change.pattern_width = None;
    change.pattern_height = None;
    Ok(())
}

pub(super) fn sample_of(frame: i64, a: &crate::motion::Area) -> PathSample {
    let round = |v: f64| (v * 1e5).round() / 1e5;
    PathSample {
        frame,
        center: a.center.map(round),
        size: a.size.map(round),
        rotation: a.rotation,
    }
}

pub enum KeyPart {
    Node,
    Element(u8),
    Modifier(u32),
    ModifierElement(u32, u8),
    Pattern(u32),
}

pub fn key(
    p: &mut Project,
    id: &str,
    (name, part): (&str, KeyPart),
    frame: i64,
    (value, ease): (Option<EffectValue>, Option<Ease>),
) -> Result<Value> {
    let c = kept(p, id)?;
    let i = found(c, id, name)?;
    let n = &mut c.nodes[i];
    if n.locked {
        return Err(locked(name));
    }
    if let (Tool::Merge(m), Some(v)) = (&n.tool, value)
        && m.locks(v)
    {
        return Err(reference_locked(name));
    }
    if let (KeyPart::Node, Some(v)) = (&part, value)
        && n.linked(v)
    {
        return Err(Error::invalid(format!(
            "{name}'s {} follows a tracker, so it takes no keyframes",
            v.name().replace('_', " ")
        )));
    }
    let label = n.tool.label().to_string();
    let keyed = match part {
        KeyPart::Node if value == Some(EffectValue::Gradient) => {
            toggled_gradient(n, (name, &label), frame, ease)?
        }
        KeyPart::Node if value.is_none() => toggled_node(n, (name, &label), frame, ease)?,
        KeyPart::Node => toggled(n, (name, &label), frame, (value, ease))?,
        KeyPart::Element(k) => {
            let Tool::TextPlus(t) = &mut n.tool else {
                return Err(Error::invalid(format!(
                    "{name} ({label}) has no shading elements"
                )));
            };
            if !(1..=ShadingElement::ELEMENTS).contains(&k) {
                return Err(Error::invalid("a text's shading elements are 1 to 8"));
            }
            let what = format!("{name}'s shading element {k}");
            toggled(t.element_mut(k), (&what, &label), frame, (value, ease))?
        }
        KeyPart::Modifier(m) => {
            let Tool::TextPlus(t) = &mut n.tool else {
                return Err(Error::invalid(format!(
                    "{name} ({label}) has no text modifiers"
                )));
            };
            let idx = modifier_index(t.modifiers.len(), m)?;
            let what = format!("{name}'s modifier {m}");
            match &mut t.modifiers[idx] {
                TextModifier::TextScramble(ts) => {
                    toggled(ts, (&what, &label), frame, (value, ease))?
                }
                TextModifier::Follower(f) => {
                    toggled(f.as_mut(), (&what, &label), frame, (value, ease))?
                }
                TextModifier::CharacterLevelStyling(cls) => {
                    if value.is_some() {
                        return Err(Error::invalid(
                            "character level styling keyframes all styles together; omit `value`",
                        ));
                    }
                    if ease.is_some() {
                        return Err(Error::invalid(
                            "character level styling keyframes step without ease",
                        ));
                    }
                    match cls.style_keys.iter().position(|k| k.frame == frame) {
                        Some(pos) => {
                            let removed = cls.style_keys.remove(pos);
                            if cls.style_keys.is_empty() {
                                cls.styles = removed.styles;
                            }
                            false
                        }
                        None => {
                            let styles =
                                crate::text_modifiers::cls_styles_at(cls, frame as f64).to_vec();
                            cls.style_keys.push(CharacterStyleKey { frame, styles });
                            cls.style_keys.sort_by_key(|k| k.frame);
                            true
                        }
                    }
                }
                _ => {
                    return Err(Error::invalid(format!("{what} has no keyframeable values")));
                }
            }
        }
        KeyPart::ModifierElement(m, k) => {
            let Tool::TextPlus(t) = &mut n.tool else {
                return Err(Error::invalid(format!(
                    "{name} ({label}) has no text modifiers"
                )));
            };
            if !(1..=ShadingElement::ELEMENTS).contains(&k) {
                return Err(Error::invalid("a text's shading elements are 1 to 8"));
            }
            let idx = modifier_index(t.modifiers.len(), m)?;
            let TextModifier::Follower(f) = &mut t.modifiers[idx] else {
                return Err(Error::invalid(format!(
                    "{name}'s modifier {m} has no shading elements"
                )));
            };
            let what = format!("{name}'s modifier {m} shading element {k}");
            toggled(f.element_mut(k), (&what, &label), frame, (value, ease))?
        }
        KeyPart::Pattern(k) => {
            let Tool::Tracker(t) = &mut n.tool else {
                return Err(Error::invalid(format!("{name} ({label}) has no patterns")));
            };
            let count = t.patterns.len();
            let i = (k as usize).checked_sub(1).filter(|i| *i < count);
            let Some(i) = i else {
                return Err(super::motion::no_pattern(name, k, count));
            };
            let what = format!("pattern {k} of {name}");
            toggled(&mut t.patterns[i], (&what, &label), frame, (value, ease))?
        }
    };
    *n = node_checked(n)?;
    let mut answer = json!({ "clip": id, "node": name, "frame": frame, "keyed": keyed });
    match part {
        KeyPart::Node => {}
        KeyPart::Element(k) => answer["element"] = json!(k),
        KeyPart::Modifier(m) => answer["modifier"] = json!(m),
        KeyPart::ModifierElement(m, k) => {
            answer["modifier"] = json!(m);
            answer["element"] = json!(k);
        }
        KeyPart::Pattern(k) => answer["pattern"] = json!(k),
    }
    Ok(answer)
}

fn gradient_keys_parts(tool: &mut Tool) -> Option<(&mut Vec<GradientKey>, Vec<GradientStop>)> {
    match tool {
        Tool::Background(b) => {
            let plain = b.colors().to_vec();
            Some((&mut b.stop_keys, plain))
        }
        Tool::FastNoise(f) => {
            let plain = f.colors().to_vec();
            Some((&mut f.stop_keys, plain))
        }
        _ => None,
    }
}

fn toggled_gradient(
    n: &mut Node,
    (name, label): (&str, &str),
    frame: i64,
    ease: Option<Ease>,
) -> Result<bool> {
    let Some((keys, plain)) = gradient_keys_parts(&mut n.tool) else {
        return Err(Error::invalid(format!("{name} ({label}) has no gradient")));
    };
    let at = keys.iter().position(|k| k.frame == frame);
    match (ease, at) {
        (Some(ease), Some(i)) => {
            keys[i].ease = Some(ease).filter(|e| !e.is_linear());
            Ok(true)
        }
        (Some(_), None) => Err(Error::invalid(format!(
            "{name} has no keyframes on frame {frame}"
        ))),
        (None, Some(i)) => {
            keys.remove(i);
            Ok(false)
        }
        (None, None) => {
            let stops = gradient_stops_at(keys, &plain, frame as f64);
            keys.push(GradientKey {
                frame,
                stops,
                ease: None,
            });
            keys.sort_by_key(|k| k.frame);
            Ok(true)
        }
    }
}

fn toggled_node(
    n: &mut Node,
    (name, label): (&str, &str),
    frame: i64,
    ease: Option<Ease>,
) -> Result<bool> {
    let gradient_on = match &n.tool {
        Tool::Background(b) => b.filled() == BackgroundFill::Gradient || !b.stop_keys.is_empty(),
        Tool::FastNoise(f) => f.colored() == NoiseColoring::Gradient || !f.stop_keys.is_empty(),
        _ => false,
    };
    let on = n.has_key_at(frame);
    if let Some(ease) = ease {
        if !on {
            return Err(Error::invalid(format!(
                "{name} has no keyframes on frame {frame}"
            )));
        }
        n.ease_keys(frame, ease);
        if let Tool::TextPlus(t) = &mut n.tool {
            for s in &mut t.shading {
                s.ease_keys(frame, ease);
            }
            for m in &mut t.modifiers {
                match m {
                    TextModifier::TextScramble(ts) => ts.ease_keys(frame, ease),
                    TextModifier::Follower(f) => {
                        f.ease_keys(frame, ease);
                        for fs in &mut f.shading {
                            fs.ease_keys(frame, ease);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Tool::Tracker(tr) = &mut n.tool {
            for p in &mut tr.patterns {
                p.ease_keys(frame, ease);
            }
        }
        if let Some((keys, _)) = gradient_keys_parts(&mut n.tool)
            && let Some(k) = keys.iter_mut().find(|k| k.frame == frame)
        {
            k.ease = Some(ease).filter(|e| !e.is_linear());
        }
        return Ok(true);
    }
    if on {
        let had_numeric = n
            .key_list()
            .iter()
            .any(|k| k.keys.iter().any(|key| key.frame == frame));
        if had_numeric {
            n.toggle_keys(frame);
        }
        if let Tool::TextPlus(t) = &mut n.tool {
            for s in &mut t.shading {
                if s.has_key_at(frame) {
                    s.toggle_keys(frame);
                }
            }
            for m in &mut t.modifiers {
                match m {
                    TextModifier::TextScramble(ts) if ts.has_key_at(frame) => {
                        ts.toggle_keys(frame);
                    }
                    TextModifier::Follower(f) => {
                        if f.has_key_at(frame) {
                            f.toggle_keys(frame);
                        }
                        for fs in &mut f.shading {
                            if fs.has_key_at(frame) {
                                fs.toggle_keys(frame);
                            }
                        }
                    }
                    TextModifier::CharacterLevelStyling(cls) => {
                        cls.style_keys.retain(|k| k.frame != frame);
                    }
                    _ => {}
                }
            }
        }
        if let Tool::Tracker(tr) = &mut n.tool {
            for p in &mut tr.patterns {
                if p.has_key_at(frame) {
                    p.toggle_keys(frame);
                }
            }
        }
        if let Some((keys, _)) = gradient_keys_parts(&mut n.tool) {
            keys.retain(|k| k.frame != frame);
        }
        return Ok(false);
    }
    let keyed = toggled(n, (name, label), frame, (None, None))?;
    if gradient_on {
        toggled_gradient(n, (name, label), frame, None)?;
    }
    Ok(keyed)
}

fn toggled<K: Keyed>(
    n: &mut K,
    (name, label): (&str, &str),
    frame: i64,
    (value, ease): (Option<EffectValue>, Option<Ease>),
) -> Result<bool> {
    if n.values().is_empty() {
        return Err(Error::invalid(format!(
            "{name} ({label}) has no values to key"
        )));
    }
    if let Some(v) = value
        && !n.values().contains(&v)
    {
        return Err(Error::invalid(format!(
            "{name} ({label}) has no {}",
            v.name().replace('_', " ")
        )));
    }
    let on = match value {
        Some(v) => n.keys_of(v).iter().any(|k| k.frame == frame),
        None => n.has_key_at(frame),
    };
    let keyed = match (ease, value) {
        (Some(ease), Some(v)) if on => {
            n.ease_value_key(v, frame, ease);
            true
        }
        (Some(ease), None) if on => {
            n.ease_keys(frame, ease);
            true
        }
        (Some(_), _) => {
            return Err(Error::invalid(format!(
                "{name} has no keyframes on frame {frame}"
            )));
        }
        (None, Some(v)) => n.toggle_value_key(v, frame),
        (None, None) => n.toggle_keys(frame),
    };
    Ok(keyed)
}

pub fn looping(p: &mut Project, id: &str, on: Option<bool>, ping_pong: Option<bool>) -> Result<()> {
    let c = comp_of(p, id)?;
    c.loop_play = match (on, ping_pong) {
        (None, None) => !c.loop_play,
        (on, _) => on.unwrap_or(c.loop_play),
    };
    c.ping_pong = ping_pong.unwrap_or(c.ping_pong);
    Ok(())
}

pub fn reset(p: &mut Project, id: &str, name: &str) -> Result<()> {
    let c = kept(p, id)?;
    let i = found(c, id, name)?;
    let n = &mut c.nodes[i];
    if n.locked {
        return Err(locked(name));
    }
    *n = Node {
        name: n.name.clone(),
        tool: n.tool.made(),
        input: n.input.take(),
        foreground: n.foreground.take(),
        effect_mask: n.effect_mask.take(),
        detail_map: n.detail_map.take(),
        brightness_map: n.brightness_map.take(),
        color_images: std::mem::take(&mut n.color_images),
        pass_through: n.pass_through,
        connect: n.connect.take(),
        connect_numbers: std::mem::take(&mut n.connect_numbers),
        ..Node::new(&n.name, Tool::MediaIn, n.place)
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::model::{Node, Pattern, Tool, Tracker, TrackerOperation};
    use crate::request::NodeChange;

    #[test]
    fn rotate_clockwise_gives_each_corner_the_pattern_of_the_next_corner() {
        let t = Tracker {
            corners: Some([5, 6, 8, 7]),
            ..Tracker::made()
        };
        assert_eq!(t.turned_corners(true), [6, 7, 5, 8]);
    }

    #[test]
    fn rotate_counter_clockwise_undoes_rotate_clockwise() {
        let t = Tracker {
            corners: Some([6, 7, 5, 8]),
            ..Tracker::made()
        };
        assert_eq!(t.turned_corners(false), [5, 6, 8, 7]);
    }

    #[test]
    fn corner_positioning_adds_patterns_until_the_tracker_has_four() {
        let n = Node::new("Tracker1", Tool::Tracker(Tracker::made()), [0.0, 0.0]);
        let change = NodeChange {
            operation: Some(TrackerOperation::CornerPositioning),
            ..NodeChange::default()
        };
        let next = super::applied(&n, &change, crate::model::TimelineSpace::Sdr, None).unwrap();
        let Tool::Tracker(t) = next.tool else {
            panic!("not a tracker");
        };
        let got: Vec<_> = t
            .patterns
            .iter()
            .map(|p| (p.name.as_str(), p.center))
            .collect();
        let want = [
            ("Pattern 1", None),
            ("Pattern 2", Some([0.75, 0.75])),
            ("Pattern 3", Some([0.25, 0.25])),
            ("Pattern 4", Some([0.75, 0.25])),
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn a_handle_drag_keeps_tracked_center_at_the_place_of_the_add() {
        let mut added = Pattern::point("Point 2".into());
        added.center = Some([0.75, 0.75]);
        added.select_time = Some(10);
        added.placed = true;
        let was = Tracker::of(vec![Pattern::new("IntelliTrack 1".into()), added]);
        let mut t = was.clone();
        t.patterns[1].center = Some([0.2994186, 0.5975895]);
        let change = NodeChange {
            pattern: Some(2),
            pattern_center: Some([0.2994186, 0.5975895]),
            pattern_handle: true,
            ..NodeChange::default()
        };
        super::selected(&mut t, &was, &change, (2, Some(20), false));
        let p = &t.patterns[1];
        let got = (p.select_time, p.placed, p.tracked_center);
        assert_eq!(got, (Some(20), true, Some([0.75, 0.75])));
    }

    #[test]
    fn shading_element_softness_on_fill_defaults_off_and_omits_false() {
        let t = crate::model::TextPlus::default();
        let e = t.element(1);
        assert!(!e.softness_on_fill);
        assert!(e.plain());
        let json = serde_json::to_value(&e).unwrap();
        assert!(json.get("softness_on_fill").is_none());
    }

    #[test]
    fn comp_set_toggles_softness_on_fill_on_shading_element() {
        use serde_json::json;
        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let added = f.ok(json!({
            "method": "comp.add",
            "params": {"clip": clip, "tool": "text_plus"}
        }));
        let name = added.result["node"].as_str().unwrap().to_string();
        f.ok(json!({
            "method": "comp.set",
            "params": {"clip": clip, "node": name, "element": 1, "softness_on_fill": true}
        }));
        let node = |f: &crate::test_support::Fixture| {
            let p = f.editor.project();
            let comp = p
                .clip(&clip)
                .unwrap()
                .picture
                .as_ref()
                .unwrap()
                .composition
                .as_ref()
                .unwrap();
            let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
                panic!("not text+");
            };
            (**t).clone()
        };
        assert!(node(&f).element(1).softness_on_fill);
        assert_eq!(node(&f).shading.len(), 1);
        f.ok(json!({
            "method": "comp.set",
            "params": {"clip": clip, "node": name, "element": 1, "softness_on_fill": false}
        }));
        assert!(!node(&f).element(1).softness_on_fill);
        assert!(node(&f).shading.is_empty());
    }

    #[test]
    fn comp_cst_node_supports_pre_divide_post_multiply_and_auto_ootf() {
        use crate::model::EffectKind;
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let added = f.ok(json!({
            "method": "comp.add",
            "params": {"clip": clip, "tool": "color_space_transform"}
        }));
        let name = added.result["node"].as_str().unwrap().to_string();
        let read = |f: &crate::test_support::Fixture| {
            let comp = f
                .editor
                .project()
                .clip(&clip)
                .unwrap()
                .picture
                .as_ref()
                .unwrap()
                .composition
                .as_ref()
                .unwrap();
            let n = comp.node(&name).unwrap();
            let Tool::Effect(EffectKind::ColorSpaceTransform(t)) = &n.tool else {
                panic!("not cst node");
            };
            (n.pre_divide_post_multiply, t.forward(), t.inverse())
        };
        assert_eq!(read(&f), (true, false, false));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "input_gamma": "sony_s_log3",
                "output_gamma": "dci",
                "pre_divide_post_multiply": false
            }
        }));
        assert_eq!(read(&f), (false, true, false));
        f.ok(json!({
            "method": "comp.reset",
            "params": {"clip": clip, "node": name}
        }));
        assert_eq!(read(&f), (true, false, false));
    }

    #[test]
    fn comp_bitmap_mask_supports_reverse_range_keys_and_map_inputs() {
        use crate::effect_keys::Keyed;
        use crate::model::{EffectValue, MaskChannel};
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let bg = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        let bm = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "bitmap"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        let fn_node = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "fast_noise"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        f.ok(json!({"method": "comp.connect", "params": {"clip": clip, "node": bm, "input": "input", "from": bg}}));
        f.ok(json!({"method": "comp.connect", "params": {"clip": clip, "node": fn_node, "input": "detail_map", "from": bm}}));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": bm,
                "mask_channel": "luminance",
                "mask_range": [0.8, 0.2],
                "mask_clip": [true, false],
                "invert": true,
                "level": 0.5
            }
        }));
        f.ok(json!({"method": "comp.key", "params": {"clip": clip, "node": bm, "value": "low", "frame": 0}}));
        f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": bm, "mask_range": [0.4, 0.2], "frame": 10}}));
        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let node = comp.node(&bm).unwrap();
        let Tool::Bitmap(b) = &node.tool else {
            panic!("not bitmap");
        };
        assert_eq!(b.channel(), MaskChannel::Luminance);
        assert_eq!(b.range(), [0.8, 0.2]);
        assert_eq!(b.clip(), [true, false]);
        assert!(b.invert);
        assert_eq!(b.level(), 0.5);
        assert_eq!(node.keys_of(EffectValue::Low).len(), 2);
        let mid = node.sampled(5.0);
        let Tool::Bitmap(mid_b) = &mid.tool else {
            panic!("not bitmap");
        };
        assert!((mid_b.range()[0] - 0.6).abs() < 1e-9);
    }

    #[test]
    fn comp_background_gradient_stop_keyframes_pad_mismatched_counts() {
        use crate::effect_keys::Keyed;
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let bg = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": bg,
                "fill": "gradient",
                "stops": [
                    {"position": 0.0, "color": [0.0, 0.0, 0.0, 1.0]},
                    {"position": 1.0, "color": [1.0, 1.0, 1.0, 1.0]}
                ]
            }
        }));
        f.ok(json!({"method": "comp.key", "params": {"clip": clip, "node": bg, "value": "gradient", "frame": 0}}));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": bg,
                "frame": 10,
                "stops": [
                    {"position": 0.0, "color": [0.0, 0.0, 0.0, 1.0]},
                    {"position": 0.5, "color": [1.0, 0.0, 0.0, 1.0]},
                    {"position": 1.0, "color": [1.0, 1.0, 1.0, 1.0]}
                ]
            }
        }));
        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let mid = comp.node(&bg).unwrap().sampled(5.0);
        let Tool::Background(b) = &mid.tool else {
            panic!("not bg");
        };
        assert_eq!(b.stops.len(), 3);
        assert!((b.stops[1].position - 0.75).abs() < 1e-9);
        assert_eq!(b.stops[1].color, [1.0, 0.5, 0.5, 1.0]);
    }

    #[test]
    fn comp_generator_image_tab_sets_and_validates_fields() {
        use crate::model::{ImageColorSpace, ImageDepth, ProcessMode};
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let bg = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": bg,
                "image": {
                    "auto_resolution": false,
                    "width": 320,
                    "height": 240,
                    "pixel_aspect": [2.0, 1.0],
                    "process_mode": "ntsc_fields",
                    "depth": "float16",
                    "global_in": 5,
                    "global_out": 10,
                    "color_space": "srgb",
                    "remove_curve": true
                }
            }
        }));
        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::Background(b) = &comp.node(&bg).unwrap().tool else {
            panic!("not bg");
        };
        assert_eq!(b.image.custom_size((1920.0, 1080.0)), Some((320, 240)));
        assert_eq!(b.image.aspect(), [2.0, 1.0]);
        assert_eq!(b.image.process(), ProcessMode::NtscFields);
        assert_eq!(b.image.depth(), ImageDepth::Float16);
        assert_eq!(b.image.space(), ImageColorSpace::Srgb);
        assert!(b.image.remove_curve);
        assert!(
            !b.image.active_at(4)
                && b.image.active_at(5)
                && b.image.active_at(10)
                && !b.image.active_at(11)
        );
        assert!(
            f.err(json!({"method": "comp.set", "params": {"clip": clip, "node": bg, "image": {"global_in": 12}}}))
                .message
                .contains("global_in")
        );
        f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": bg, "image": {"global_in": null}}}));
        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::Background(b) = &comp.node(&bg).unwrap().tool else {
            panic!("not bg");
        };
        assert_eq!(b.image.global_in, None);
    }

    #[test]
    fn comp_gradient_reset_clears_stop_keys_and_stops_for_background_and_fast_noise() {
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let bg = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "background"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        let noise = f
            .ok(json!({"method": "comp.add", "params": {"clip": clip, "tool": "fast_noise"}}))
            .result["node"]
            .as_str()
            .unwrap()
            .to_string();
        let custom = json!([
            {"position": 0.0, "color": [1.0, 0.0, 0.0, 1.0]},
            {"position": 1.0, "color": [0.0, 0.0, 1.0, 1.0]}
        ]);
        for (node, kind_key, kind_val) in
            [(&bg, "fill", "gradient"), (&noise, "coloring", "gradient")]
        {
            f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": node, kind_key: kind_val, "stops": custom}}));
            f.ok(json!({"method": "comp.key", "params": {"clip": clip, "node": node, "frame": 0, "value": "gradient"}}));
            f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": node, "frame": 10, "stops": [
                {"position": 0.0, "color": [0.0, 1.0, 0.0, 1.0]},
                {"position": 1.0, "color": [1.0, 1.0, 0.0, 1.0]}
            ]}}));
            f.ok(json!({"method": "comp.set", "params": {"clip": clip, "node": node, "frame": 10, "stops": []}}));
        }
        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::Background(b) = &comp.node(&bg).unwrap().tool else {
            panic!("not bg");
        };
        assert!(b.stops.is_empty());
        assert!(b.stop_keys.is_empty());
        let Tool::FastNoise(n) = &comp.node(&noise).unwrap().tool else {
            panic!("not fast noise");
        };
        assert!(n.stops.is_empty());
        assert!(n.stop_keys.is_empty());
    }

    #[test]
    fn comp_set_stores_validates_and_roundtrips_text_plus_tab_stops() {
        use crate::model::{TabAlignment, TabStop};
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let added = f.ok(json!({
            "method": "comp.add",
            "params": {"clip": clip, "tool": "text_plus"}
        }));
        let name = added.result["node"].as_str().unwrap().to_string();
        let stops = vec![
            TabStop {
                position: -0.25,
                alignment: TabAlignment::Left,
            },
            TabStop {
                position: 0.25,
                alignment: TabAlignment::Right,
            },
        ];
        f.ok(json!({
            "method": "comp.set",
            "params": {"clip": clip, "node": name, "tabs": stops}
        }));
        let read_tabs = |p: &crate::model::Project| {
            let comp = p
                .clip(&clip)
                .unwrap()
                .picture
                .as_ref()
                .unwrap()
                .composition
                .as_ref()
                .unwrap();
            let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
                panic!("not text+");
            };
            t.tabs.clone()
        };
        assert_eq!(read_tabs(f.editor.project()), stops);
        let otio = crate::otio::export(
            f.editor.project(),
            "t",
            None,
            crate::otio::Locations::Absolute,
        )
        .unwrap();
        let imported = crate::otio::import(&otio, None).unwrap();
        let imp_comp = imported.clips[0]
            .clip
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::TextPlus(imp_t) = &imp_comp.node(&name).unwrap().tool else {
            panic!("not text+");
        };
        assert_eq!(imp_t.tabs, stops);
        let too_many: Vec<TabStop> = (0..9).map(|_| TabStop::default()).collect();
        f.err(json!({
            "method": "comp.set",
            "params": {"clip": clip, "node": name, "tabs": too_many}
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": {"clip": clip, "node": name, "tabs": []}
        }));
        assert!(read_tabs(f.editor.project()).is_empty());
    }

    #[test]
    fn comp_set_stores_and_normalizes_clip_and_brush_image_sources() {
        use crate::model::{BrushImage, ClipExtend, ColorType, ImageSource};
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(2.0, false)]);
        let clip = f.append("m1", 0, 24);
        let added = f.ok(json!({
            "method": "comp.add",
            "params": {"clip": clip, "tool": "text_plus"}
        }));
        let name = added.result["node"].as_str().unwrap().to_string();
        let read = |f: &crate::test_support::Fixture| {
            let comp = f
                .editor
                .project()
                .clip(&clip)
                .unwrap()
                .picture
                .as_ref()
                .unwrap()
                .composition
                .as_ref()
                .unwrap();
            let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
                panic!("not text+");
            };
            (**t).clone()
        };
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "element": 1,
                "color_type": "image",
                "image_source": "clip",
                "image_file": "tex.png",
                "clip_offset": 5,
                "clip_extend": "loop"
            }
        }));
        let s = read(&f).element(1);
        assert_eq!(s.coloring(), ColorType::Image);
        assert_eq!(s.source(), ImageSource::Clip);
        assert!(!s.uses_tool_image());
        assert_eq!(s.file(), Some("tex.png"));
        assert_eq!(s.offset_frame(), 5);
        assert_eq!(s.extend(), ClipExtend::Loop);
        f.err(json!({
            "method": "comp.set",
            "params": {"clip": clip, "node": name, "element": 1, "clip_offset": 2_000_000}
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "element": 1,
                "image_source": "brush",
                "brush": "checker",
                "image_file": "",
                "clip_offset": 0,
                "clip_extend": "hold"
            }
        }));
        let s = read(&f).element(1);
        assert_eq!(s.source(), ImageSource::Brush);
        assert_eq!(s.brush_image(), BrushImage::Checker);
        assert_eq!(s.file(), None);
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "element": 1,
                "color_type": "solid",
                "image_source": "tool",
                "brush": "soft_circle"
            }
        }));
        assert!(read(&f).shading.is_empty());
    }

    #[test]
    fn place_composed_keeps_brush_and_advances_clip_frame_without_tool_input() {
        use crate::model::{
            BrushImage, ColorType, Composition, ImageSource, Node, ShadingElement, TextPlus,
        };
        use crate::place::{Op, composed};

        let mut e1 = ShadingElement::new(1);
        e1.color_type = Some(ColorType::Image);
        e1.image_source = Some(ImageSource::Brush);
        e1.brush = Some(BrushImage::Rings);
        let mut e2 = ShadingElement::new(2);
        e2.enabled = Some(true);
        e2.color_type = Some(ColorType::Image);
        e2.image_source = Some(ImageSource::Clip);
        e2.image_file = Some("clip.mp4".into());
        e2.clip_offset = Some(10);
        let mut e3 = ShadingElement::new(3);
        e3.enabled = Some(true);
        e3.color_type = Some(ColorType::Image);
        let text = Node::new(
            "Text1",
            Tool::TextPlus(Box::new(TextPlus {
                text: "Hi".into(),
                shading: vec![e1, e2, e3],
                ..TextPlus::default()
            })),
            [1.0, 0.0],
        );
        let mut out = Node::new("MediaOut", Tool::MediaOut, [2.0, 0.0]);
        out.input = Some("Text1".into());
        let comp = Composition {
            nodes: vec![text, out],
            ..Composition::default()
        };
        let prog = composed(&comp, (1920.0, 1080.0), (7, 7.0), &[]);
        let inkings: Vec<_> = prog
            .stages
            .iter()
            .filter_map(|s| match &s.op {
                Op::Text(ink) => Some((&s.from, &ink.elements[0], &ink.images)),
                _ => None,
            })
            .collect();
        assert_eq!(inkings.len(), 3);
        let by = |k: u8| inkings.iter().find(|(_, e, _)| e.element == k).unwrap();
        assert_eq!(by(1).1.coloring(), ColorType::Image);
        assert_eq!(by(1).1.source(), ImageSource::Brush);
        assert!(by(1).0.is_empty());
        assert_eq!(by(1).2.as_slice(), &[false]);
        assert_eq!(by(2).1.coloring(), ColorType::Image);
        assert_eq!(by(2).1.clip_offset, Some(17));
        assert!(by(2).0.is_empty());
        assert_eq!(by(3).1.coloring(), ColorType::Solid);
    }

    #[test]
    fn text_plus_clip_image_moves_by_itself_and_tags_timeline_colors() {
        use crate::model::{
            ColorType, Composition, ImageSource, Node, ShadingElement, TextPlus, TimelineSpace,
        };
        use crate::render::{VideoPiece, flatten_video_in_colors};

        let mut e1 = ShadingElement::new(1);
        e1.color_type = Some(ColorType::Image);
        e1.image_source = Some(ImageSource::Clip);
        e1.image_file = Some("clip.mp4".into());
        let mut text = Node::new(
            "Text1",
            Tool::TextPlus(Box::new(TextPlus {
                text: "Hi".into(),
                shading: vec![e1],
                ..TextPlus::default()
            })),
            [1.0, 0.0],
        );
        let mut out = Node::new("MediaOut", Tool::MediaOut, [2.0, 0.0]);
        out.input = Some("Text1".into());
        let comp = Composition {
            nodes: vec![text.clone(), out.clone()],
            ..Composition::default()
        };
        assert!(comp.moves_by_itself());

        text.pass_through = true;
        assert!(
            !Composition {
                nodes: vec![text, out],
                ..Composition::default()
            }
            .moves_by_itself()
        );

        let mut f = crate::test_support::Fixture::new(&[(5.0, true)]);
        let id = f.append("m1", 0, 24);
        let mut p = f.editor.project().clone();
        let (ti, ci) = p.find_clip(&id).unwrap();
        p.tracks.clip_mut(ti, ci).picture =
            Some(crate::shared::Shared::new(crate::model::Picture {
                composition: Some(comp),
                ..crate::model::Picture::default()
            }));
        let plan = flatten_video_in_colors(&p, 0, 10, TimelineSpace::Pq).unwrap();
        let placed = match &plan.video[0] {
            VideoPiece::Source { placed, .. } | VideoPiece::Generated { placed, .. } => placed,
            VideoPiece::Mix { over, .. } => match &over[0].piece {
                VideoPiece::Source { placed, .. } | VideoPiece::Generated { placed, .. } => placed,
                other => panic!("unexpected over piece: {other:?}"),
            },
            other => panic!("unexpected piece: {other:?}"),
        };
        let comp = placed[0].picture.composition.as_ref().unwrap();
        let Tool::TextPlus(t) = &comp.nodes[0].tool else {
            panic!("expected text_plus");
        };
        assert_eq!(t.shading[0].timeline_colors, TimelineSpace::Pq);
    }

    #[test]
    fn comp_set_and_key_updates_text_modifiers() {
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(5.0, false)]);
        let clip = f.append("m1", 0, 48);
        let added = f.ok(json!({
            "method": "comp.add",
            "params": { "clip": clip, "tool": "text_plus" }
        }));
        let name = added.result["node"].as_str().unwrap().to_string();

        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "text": "HELLO",
                "modifiers": [
                    { "kind": "time_code", "fps": 24.0 },
                    { "kind": "text_scramble", "randomness": 0.5 },
                    { "kind": "follower", "delay": 5.0 },
                    { "kind": "character_level_styling" }
                ]
            }
        }));
        f.ok(json!({
            "method": "comp.key",
            "params": { "clip": clip, "node": name, "modifier": 2, "frame": 0, "value": "randomness" }
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": { "clip": clip, "node": name, "modifier": 2, "frame": 10, "randomness": 0.0 }
        }));
        f.ok(json!({
            "method": "comp.key",
            "params": { "clip": clip, "node": name, "modifier": 3, "element": 1, "frame": 0, "value": "opacity" }
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": { "clip": clip, "node": name, "modifier": 3, "element": 1, "frame": 10, "opacity": 0.25 }
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "modifier": 4,
                "char_range": [0, 3],
                "size": 0.12,
                "underline": true,
                "color": [1.0, 0.0, 0.0]
            }
        }));
        f.ok(json!({
            "method": "comp.key",
            "params": { "clip": clip, "node": name, "modifier": 4, "frame": 0 }
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "modifier": 4,
                "frame": 12,
                "char_range": [0, 2],
                "clear_char_styling": true
            }
        }));

        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        assert!(comp.moves_by_itself());
        let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
            panic!("expected text_plus");
        };
        assert_eq!(t.modifiers.len(), 4);
    }

    #[test]
    fn text_modifiers_roundtrip_through_otio() {
        use serde_json::json;

        let mut f = crate::test_support::Fixture::new(&[(5.0, false)]);
        let clip = f.append("m1", 0, 48);
        let added = f.ok(json!({
            "method": "comp.add",
            "params": { "clip": clip, "tool": "text_plus" }
        }));
        let name = added.result["node"].as_str().unwrap().to_string();
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "text": "HELLO",
                "modifiers": [
                    { "kind": "comp_name" },
                    { "kind": "text_timer", "mode": "count_down" },
                    { "kind": "follower", "delay": 3.0 },
                    { "kind": "character_level_styling" }
                ]
            }
        }));
        f.ok(json!({
            "method": "comp.set",
            "params": {
                "clip": clip,
                "node": name,
                "modifier": 4,
                "char_range": [1, 4],
                "size": 0.14,
                "strikeout": true
            }
        }));
        let comp = f
            .editor
            .project()
            .clip(&clip)
            .unwrap()
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::TextPlus(t) = &comp.node(&name).unwrap().tool else {
            panic!("expected text_plus");
        };
        let exported = crate::otio::export(
            f.editor.project(),
            "t",
            None,
            crate::otio::Locations::Absolute,
        )
        .unwrap();
        let imported = crate::otio::import(&exported, None).unwrap();
        let imp_comp = imported.clips[0]
            .clip
            .picture
            .as_ref()
            .unwrap()
            .composition
            .as_ref()
            .unwrap();
        let Tool::TextPlus(imp_t) = &imp_comp.node(&name).unwrap().tool else {
            panic!("expected text_plus");
        };
        assert_eq!(imp_t.modifiers, t.modifiers);
    }
}
