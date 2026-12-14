use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::thread::ThreadId;
use std::time::Duration;

use eframe::egui::accesskit::{Node, NodeId, TreeUpdate};
use eframe::egui::epaint::{ClippedPrimitive, ClippedShape, Primitive};
use eframe::egui::layers::{GraphicLayers, PaintList};
use eframe::egui::{
    self, Context, Event, Id, LayerId, Mesh, Pos2, Rect, Sense, Shape, TextureId, ViewportId,
    WidgetRect,
};
use vidcut_project::lru::Lru;

use super::workspace::Workspace;
use crate::bridge::Snapshot;
use crate::bridge::Spot;

const REFRESH: f64 = 0.25;
const SPEAK: f64 = 0.1;
const UNTOLD: f64 = 5.0;
const STIRRED: u8 = 2;
const MOST: usize = 32;
const NEVER: u64 = u64::MAX;

struct Panel {
    key: u64,
    area: Rect,
    size: Rect,
    shapes: Vec<(Rect, Shape)>,
    textures: Vec<TextureId>,
    widgets: Vec<WidgetRect>,
    tiles: Vec<Spot>,
    told: f64,
    drawn: f64,
    wake: f64,
}

struct Asked {
    least: AtomicU64,
    ours: AtomicBool,
    thread: ThreadId,
}

#[derive(Default)]
pub(crate) struct Kept {
    asked: Option<Arc<Asked>>,
    panels: Lru<Id, Panel, MOST>,
    used: Vec<Id>,
    snap: Option<Arc<Snapshot>>,
    edition: u64,
    stir: u8,
    atlas: ([usize; 2], f32),
    now: f64,
    moved: f64,
    refreshed: bool,
    next: f64,
    off: bool,
}

struct Nodes {
    asked: Arc<Asked>,
    windows: Vec<ViewportId>,
    spoken: f64,
    soon: u8,
    on: bool,
    resting: bool,
    drawn: Vec<NodeId>,
    back: Vec<NodeId>,
    held: Lru<NodeId, Vec<(NodeId, Node)>, MOST>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Kept").finish_non_exhaustive()
    }
}

impl egui::Plugin for Nodes {
    fn debug_name(&self) -> &'static str {
        "kept panels"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        self.windows.push(input.viewport_id);
        if input.viewport_id != ViewportId::ROOT {
            return;
        }
        if input.events.iter().any(acts) {
            self.soon = STIRRED;
        }
        let early = input.time.is_some_and(|now| now < self.spoken + SPEAK);
        self.resting = self.on && self.soon == 0 && early;
        if self.resting {
            ctx.disable_accesskit();
        }
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut egui::FullOutput) {
        if self.windows.pop().is_some_and(|id| id != ViewportId::ROOT) {
            return;
        }
        let now = ctx.input(|i| i.time);
        if std::mem::take(&mut self.resting) {
            ctx.enable_accesskit();
            self.asked.quietly(ctx, self.spoken + SPEAK - now);
            return;
        }
        let update = output.platform_output.accesskit_update.as_mut();
        self.on = update.is_some();
        let Some(update) = update else {
            return;
        };
        if !output.platform_output.request_discard_reasons.is_empty() {
            return;
        }
        self.spoken = now;
        self.soon = self.soon.saturating_sub(1);
        self.hold(update);
        for top in &self.back {
            if let Some([first, below @ ..]) = self.held.get(top).map(Vec::as_slice)
                && let Some(at) = update.nodes.iter_mut().find(|(id, _)| id == top)
            {
                at.1 = first.1.clone();
                update.nodes.extend_from_slice(below);
            }
        }
    }
}

impl Nodes {
    fn new(asked: Arc<Asked>) -> Self {
        Self {
            asked,
            windows: Vec::new(),
            spoken: f64::NEG_INFINITY,
            soon: 0,
            on: false,
            resting: false,
            drawn: Vec::new(),
            back: Vec::new(),
            held: Lru::new(),
        }
    }

    fn hold(&mut self, update: &TreeUpdate) {
        if self.drawn.is_empty() {
            return;
        }
        let nodes: HashMap<NodeId, &Node> = update.nodes.iter().map(|(k, n)| (*k, n)).collect();
        for &top in &self.drawn {
            let mut held = Vec::new();
            let mut left = vec![top];
            while let Some(id) = left.pop() {
                if let Some(&node) = nodes.get(&id) {
                    left.extend(node.children());
                    held.push((id, node.clone()));
                }
            }
            self.held.insert(top, held);
        }
    }
}

fn acts(e: &Event) -> bool {
    !matches!(
        e,
        Event::PointerMoved(_)
            | Event::MouseMoved(_)
            | Event::MouseWheel { .. }
            | Event::ModifiersChanged(_)
            | Event::PointerGone
    )
}

fn bits(r: Rect) -> [u32; 4] {
    [r.min.x, r.min.y, r.max.x, r.max.y].map(f32::to_bits)
}

fn put_back(list: &mut PaintList, shapes: Vec<ClippedShape>) {
    for shape in shapes {
        let at = list.add(Rect::NOTHING, Shape::Noop);
        list.mutate_shape(at, |s| *s = shape);
    }
}

fn joined(pieces: Vec<ClippedPrimitive>, all: Rect) -> Vec<(Rect, Shape)> {
    let mut shapes = Vec::new();
    let mut open: Option<(Rect, Mesh)> = None;
    let close = |open: &mut Option<(Rect, Mesh)>, shapes: &mut Vec<(Rect, Shape)>| {
        shapes.extend((open.take()).map(|(clip, mesh)| (clip, Shape::Mesh(Arc::new(mesh)))));
    };
    for piece in pieces {
        let clip = piece.clip_rect;
        match piece.primitive {
            Primitive::Mesh(mesh) => {
                let drawn = mesh.calc_bounds();
                let whole = clip.contains_rect(drawn) && all.contains_rect(drawn);
                let clip = if whole { all } else { clip };
                match &mut open {
                    Some((at, held)) if *at == clip && held.texture_id == mesh.texture_id => {
                        held.append(mesh);
                    }
                    _ => {
                        close(&mut open, &mut shapes);
                        open = Some((clip, mesh));
                    }
                }
            }
            Primitive::Callback(callback) => {
                close(&mut open, &mut shapes);
                shapes.push((clip, Shape::Callback(callback)));
            }
            Primitive::Clear(rect) => {
                close(&mut open, &mut shapes);
                shapes.push((clip, Shape::Clear(rect)));
            }
        }
    }
    close(&mut open, &mut shapes);
    shapes
}

fn near(area: Rect, at: Option<Pos2>) -> bool {
    at.is_some_and(|at| area.contains(at))
}

impl Asked {
    fn on(ctx: &Context) -> Arc<Self> {
        let asked = Arc::new(Self {
            least: AtomicU64::new(NEVER),
            ours: AtomicBool::new(false),
            thread: std::thread::current().id(),
        });
        let seen = asked.clone();
        ctx.set_repaint_observer(move |info| {
            if !seen.ours.load(Relaxed) || std::thread::current().id() != seen.thread {
                let delay = u64::try_from(info.delay.as_micros()).unwrap_or(NEVER);
                seen.least.fetch_min(delay, Relaxed);
            }
        });
        asked
    }

    fn take(&self) -> u64 {
        self.least.swap(NEVER, Relaxed)
    }

    fn quietly(&self, ctx: &Context, wait: f64) {
        self.ours.store(true, Relaxed);
        ctx.request_repaint_after(Duration::from_secs_f64(wait.max(0.0)));
        self.ours.store(false, Relaxed);
    }
}

fn after(now: f64, micros: u64) -> f64 {
    match micros {
        NEVER => f64::INFINITY,
        _ => now + micros as f64 / 1e6,
    }
}

impl Kept {
    pub(crate) fn stir(&mut self) {
        self.stir = STIRRED + 1;
    }

    pub(crate) fn begin(&mut self, ctx: &Context, snap: &Arc<Snapshot>) {
        let asked = self.asked.get_or_insert_with(|| {
            let asked = Asked::on(ctx);
            ctx.add_plugin(Nodes::new(asked.clone()));
            asked
        });
        let due = after(self.now, asked.take());
        self.now = ctx.input(|i| i.time);
        let same = (self.snap.as_ref()).is_some_and(|s| Arc::ptr_eq(s, snap) || s.settled(snap));
        self.snap = Some(snap.clone());
        if ctx.current_pass_index() == 0 {
            self.stir = self.stir.saturating_sub(1);
        }
        let (events, acted) = ctx.input(|i| (!i.events.is_empty(), i.events.iter().any(acts)));
        if acted || !same {
            self.stir = self.stir.max(STIRRED);
        }
        let atlas = ctx.fonts(|f| (f.font_image_resolution(), f.font_atlas_fill_ratio()));
        let made_again = atlas.0 != self.atlas.0 || atlas.1 < self.atlas.1;
        self.atlas = atlas;
        if self.stir > 0 || made_again {
            self.edition += 1;
        }
        if events || due <= self.now || self.stir > 0 {
            self.moved = self.now;
        }
        self.refreshed = false;
        self.used.clear();
        self.next = f64::INFINITY;
        self.off = egui::Popup::is_any_open(ctx) || egui::DragAndDrop::has_any_payload(ctx);
        ctx.with_plugin(|nodes: &mut Nodes| {
            nodes.drawn.clear();
            nodes.back.clear();
        });
    }

    pub(crate) fn end(&mut self, ctx: &Context) {
        if ctx.fonts(|f| f.font_image_resolution()) != self.atlas.0 {
            ctx.request_discard("the font texture grew");
        }
        if let Some(asked) = self.asked.as_ref().filter(|_| self.next.is_finite()) {
            asked.quietly(ctx, self.next - self.now);
        }
    }

    fn unchanged(&mut self, ctx: &Context, id: Id, key: u64, spoken: bool) -> Option<&Panel> {
        let panel = self.panels.get(&id).filter(|p| p.key == key)?;
        if self.off || touched(ctx, panel.area) || panel.wake <= self.now {
            return None;
        }
        let textures = ctx.tex_manager();
        let textures = textures.read();
        if panel.textures.iter().any(|&t| textures.meta(t).is_none()) {
            return None;
        }
        let due = match panel.drawn < self.moved {
            true => panel.drawn + REFRESH,
            false => f64::INFINITY,
        };
        let untold = spoken && panel.told < panel.drawn;
        let late = match spoken {
            true => untold && (self.moved < self.now || panel.told + UNTOLD <= self.now),
            false => due <= self.now,
        };
        if late && !std::mem::replace(&mut self.refreshed, true) {
            return None;
        }
        self.next = self.next.min(if late || untold { self.now } else { due });
        self.next = self.next.min(panel.wake);
        Some(panel)
    }
}

fn touched(ctx: &Context, area: Rect) -> bool {
    ctx.input(|i| {
        let pressed = i.pointer.press_origin().filter(|_| i.pointer.any_down());
        near(area, i.pointer.latest_pos()) || near(area, pressed)
    })
}

fn others(ctx: &Context, layer: LayerId) -> usize {
    ctx.viewport(|v| {
        let layers = v.this_pass.widgets.layers();
        layers
            .filter(|(at, _)| **at != layer)
            .map(|(_, w)| w.len())
            .sum()
    })
}

impl Workspace {
    pub(super) fn kept(
        &mut self,
        ui: &mut egui::Ui,
        name: &'static str,
        own: impl Hash,
        draw: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let id = Id::unique(("kept", name));
        if self.desk.kept.used.contains(&id) {
            ui.scope(|ui| draw(self, ui));
            return;
        }
        self.desk.kept.used.push(id);
        ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
            if ui.ctx().viewport_id() != ViewportId::ROOT || ui.is_sizing_pass() {
                return draw(self, ui);
            }
            let mut key = DefaultHasher::new();
            own.hash(&mut key);
            self.desk.kept.edition.hash(&mut key);
            let ctx = ui.ctx().clone();
            let spoken = ctx.viewport(|v| v.this_pass.accesskit_state.is_some());
            (ui.layer_id(), ui.is_enabled(), ui.is_visible()).hash(&mut key);
            (bits(ui.max_rect()), bits(ui.clip_rect()), bits(ui.cursor())).hash(&mut key);
            (ctx.pixels_per_point().to_bits(), ctx.input(|i| i.modifiers)).hash(&mut key);
            let key = key.finish();
            let node = ui.unique_id().accesskit_id();
            let tiles = self.desk.tiles.as_ref();
            let held = |panel: &&Panel| tiles.is_none_or(|t| t.show_again(&panel.tiles));
            match self.desk.kept.unchanged(&ctx, id, key, spoken).filter(held) {
                Some(panel) => {
                    panel.show(ui);
                    if spoken {
                        ctx.with_plugin(|nodes: &mut Nodes| nodes.back.push(node));
                    }
                }
                None => {
                    let was = self.desk.kept.panels.remove(&id).map(|(_, p)| p);
                    if let Some(panel) = self.draw_kept(ui, key, draw) {
                        let told = match spoken {
                            true => panel.drawn,
                            false => was.map_or(f64::NEG_INFINITY, |p| p.told),
                        };
                        self.desk.kept.panels.insert(id, Panel { told, ..panel });
                        if spoken {
                            ctx.with_plugin(|nodes: &mut Nodes| nodes.drawn.push(node));
                        }
                    }
                }
            }
        });
    }

    fn draw_kept(
        &mut self,
        ui: &mut egui::Ui,
        key: u64,
        draw: impl FnOnce(&mut Self, &mut egui::Ui),
    ) -> Option<Panel> {
        let ctx = ui.ctx().clone();
        let asked = self.desk.kept.asked.clone().filter(|_| !self.desk.kept.off);
        let Some(asked) = asked else {
            draw(self, ui);
            return None;
        };
        let layer = ui.layer_id();
        let first = ctx.viewport(|v| v.this_pass.widgets.get_layer(layer).count());
        let beside = others(&ctx, layer);
        let pictures = self.desk.tiles.as_ref().map_or((0, 0), |t| t.wanted());
        let before = asked.take();
        let under = ctx.graphics_mut(|g| std::mem::take(g.entry(layer)));
        draw(self, ui);
        let drawn = ctx.graphics_mut(|g| std::mem::replace(g.entry(layer), under));
        let delay = asked.least.fetch_min(before, Relaxed);
        let mut layers = GraphicLayers::default();
        *layers.entry(layer) = drawn;
        let shapes = layers.drain(&[layer], &Default::default());
        let widgets: Vec<WidgetRect> = ctx.viewport(|v| {
            let all = v.this_pass.widgets.get_layer(layer);
            all.skip(first).copied().collect()
        });
        let focus = ctx.memory(|m| m.focused());
        let area = (widgets.iter().filter(|w| w.interact_rect.is_positive()))
            .fold(ui.min_rect(), |all, w| all.union(w.interact_rect))
            .expand(ui.style().interaction.interact_radius);
        let keeps = delay > 0
            && others(&ctx, layer) == beside
            && self.desk.tiles.as_ref().map_or(0, |t| t.wanted().0) == pictures.0
            && !ctx.will_discard()
            && !touched(&ctx, area)
            && !widgets.iter().any(|w| Some(w.id) == focus);
        if !keeps {
            ctx.graphics_mut(|g| put_back(g.entry(layer), shapes));
            return None;
        }
        let pieces = ctx.tessellate(shapes, ctx.pixels_per_point());
        let mut panel = Panel {
            key,
            area,
            size: ui.min_rect(),
            shapes: joined(pieces, ui.clip_rect()),
            textures: Vec::new(),
            widgets,
            tiles: (self.desk.tiles.as_ref()).map_or_else(Vec::new, |t| t.shown_after(pictures.1)),
            told: f64::NEG_INFINITY,
            drawn: self.desk.kept.now,
            wake: after(self.desk.kept.now, delay),
        };
        panel.paint(&ctx, layer);
        (panel.widgets)
            .retain(|w| w.enabled && w.sense.interactive() && w.interact_rect.is_positive());
        panel.textures = (panel.shapes.iter())
            .filter_map(|(_, shape)| match shape {
                Shape::Mesh(mesh) => Some(mesh.texture_id),
                _ => None,
            })
            .filter(|t| *t != TextureId::default())
            .collect();
        let own = panel
            .textures
            .iter()
            .all(|t| matches!(t, TextureId::Managed(_)));
        own.then_some(panel)
    }
}

impl Panel {
    fn paint(&self, ctx: &Context, layer: LayerId) {
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            for (clip, shape) in &self.shapes {
                list.add(*clip, shape.clone());
            }
        });
    }

    fn show(&self, ui: &mut egui::Ui) {
        profiling::scope!("kept_panel");
        self.paint(ui.ctx(), ui.layer_id());
        let clip = ui.clip_rect();
        for w in &self.widgets {
            ui.set_clip_rect(w.interact_rect);
            ui.interact_opt(w.rect, w.id, w.sense - Sense::FOCUSABLE, Default::default());
        }
        ui.set_clip_rect(clip);
        ui.expand_to_include_rect(self.size);
    }
}
