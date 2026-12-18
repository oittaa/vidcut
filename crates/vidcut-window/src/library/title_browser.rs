use crate::bridge::{FreeTitle, Preview};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::bridge::{self, Fonts};
use eframe::egui::{
    self, Align, Color32, ColorImage, Layout, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    TextStyle, TextureHandle, TextureId, TextureOptions, vec2,
};
use serde_json::json;
use vidcut_base::lru::Uncapped;
use vidcut_commands::Page;
use vidcut_project::letters::Sprite;
use vidcut_project::model::{Clip, ClipId, Project, SheetKey, Title, TitleAlign, TitleKind};
use vidcut_settings::looks::{Look, LookKind, Styled};
use vidcut_system::threads::{self, Work};

use super::look_tiles::{Tiles, Took};
use crate::export::Ask;
use crate::library::{cards_area, favorite_star, title_key};
use crate::text::subtitles::shown_fonts;
use crate::theme;
use crate::workspace::{Workspace, dim};

pub(super) const KINDS: [(&str, TitleKind, Option<TitleAlign>); 5] = [
    ("Text", TitleKind::Text, None),
    ("L Lower 3rd", TitleKind::LowerThird, Some(TitleAlign::Left)),
    (
        "M Lower 3rd",
        TitleKind::LowerThird,
        Some(TitleAlign::Middle),
    ),
    (
        "R Lower 3rd",
        TitleKind::LowerThird,
        Some(TitleAlign::Right),
    ),
    ("Scroll", TitleKind::Scroll, None),
];

const CARD_WIDTH: f32 = 150.0;
const RENDER_WIDTH: u32 = 320;
const THUMB_HEIGHT: u32 = 90;
const BACKDROP: [u8; 3] = [30, 30, 32];
const STEPS: f64 = 60.0;
const KEPT: usize = 256;

fn sample_text(kind: TitleKind) -> &'static str {
    match kind {
        TitleKind::Text => "Basic Title",
        TitleKind::LowerThird => "TITLE\nSample",
        TitleKind::Scroll => "Scroll Title",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Template {
    pub(crate) label: String,
    pub(crate) title: Title,
    pub(crate) look: Option<String>,
    pub(crate) tip: String,
}

impl Template {
    pub(crate) fn titles_add(&self) -> vidcut_commands::TitlesAdd {
        let mut add = vidcut_commands::TitlesAdd::new(self.title.text.clone());
        match &self.look {
            Some(l) => add.look = Some(l.clone()),
            None => {
                if self.title.kind != TitleKind::Text {
                    add.kind = Some(self.title.kind);
                }
                add.align = self.title.align;
                if self.title.style != vidcut_project::model::TitleStyle::default() {
                    add.style = Some(self.title.style.clone());
                }
            }
        }
        add
    }

    pub(crate) fn params(&self) -> serde_json::Value {
        let mut params = json!({ "text": self.title.text });
        match &self.look {
            Some(l) => params["look"] = json!(l),
            None => {
                if self.title.kind != TitleKind::Text {
                    params["kind"] = json!(self.title.kind);
                }
                if let Some(a) = self.title.align {
                    params["align"] = json!(a);
                }
                if self.title.style != vidcut_project::model::TitleStyle::default() {
                    params["style"] = json!(self.title.style);
                }
            }
        }
        params
    }
}

pub(super) fn templates(looks: &[Look]) -> Vec<Template> {
    let kinds = KINDS.iter().map(|(label, kind, align)| Template {
        label: (*label).to_string(),
        title: Title {
            kind: *kind,
            align: *align,
            ..Title::new(sample_text(*kind))
        },
        look: None,
        tip: String::new(),
    });
    let looks = looks.iter().filter_map(|l| match &l.styled {
        Styled::Titles(t) if !(l.built_in && t.on("") == Title::new("")) => Some(Template {
            label: l.name.clone(),
            title: t.on(sample_text(t.kind)),
            look: Some(l.name.clone()),
            tip: match l.description {
                "" => "Your look".to_string(),
                d => d.to_string(),
            },
        }),
        _ => None,
    });
    kinds.chain(looks).collect()
}

pub(super) fn picture<'a>(
    sprites: impl IntoIterator<Item = &'a Sprite>,
    (w, h): (u32, u32),
    dy: i32,
) -> ColorImage {
    let (w, h) = (w as usize, h as usize);
    let mut rgba = vec![0u8; w * h * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        px[..3].copy_from_slice(&BACKDROP);
        px[3] = 255;
    }
    for s in sprites {
        for sy in 0..s.height as i32 {
            let y = s.y + dy + sy;
            if y < 0 || y >= h as i32 {
                continue;
            }
            for sx in 0..s.width as i32 {
                let x = s.x + sx;
                if x < 0 || x >= w as i32 {
                    continue;
                }
                let p = s.rgba[(sy as usize) * s.width as usize + sx as usize];
                let a = p[3].clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let at = (y as usize * w + x as usize) * 4;
                for c in 0..3 {
                    let under = f32::from(rgba[at + c]) / 255.0;
                    let v = p[c] * a + under * (1.0 - a);
                    rgba[at + c] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
    }
    ColorImage::from_rgba_unmultiplied([w, h], &rgba)
}

fn scrolled(sprite: Option<&Sprite>, h: u32, fraction: f64) -> i32 {
    sprite.map_or(0, |s| {
        let top = f64::from(h) + f64::from(s.lift) - fraction * f64::from(s.travel);
        top.round() as i32 - s.y
    })
}

struct Card {
    size: (u32, u32),
    sprite: Option<Sprite>,
    texture: TextureHandle,
    fraction: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LeftTab {
    #[default]
    Pool,
    SyncBin,
    Transitions,
    Titles,
    Effects,
    Inspector,
    Keyframes,
    Hidden,
}

fn tab_after_click(open: LeftTab, clicked: LeftTab) -> LeftTab {
    if open == LeftTab::Pool && clicked == LeftTab::Pool {
        LeftTab::Hidden
    } else {
        clicked
    }
}

pub(super) struct Browser {
    pub(super) hover_scrub: bool,
    fonts: Fonts,
    cards: HashMap<String, Card>,
    hovered: Option<(String, i64)>,
    animated: Tiles,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            hover_scrub: true,
            fonts: Fonts::default(),
            cards: HashMap::new(),
            hovered: None,
            animated: Tiles::default(),
        }
    }
}

fn card_key(t: &Template) -> String {
    format!(
        "{} {}",
        t.label,
        serde_json::to_string(&t.title).unwrap_or_default()
    )
}

impl Browser {
    fn card(
        &mut self,
        ctx: &egui::Context,
        template: &Template,
        size: (u32, u32),
        fraction: f64,
    ) -> TextureId {
        let fonts = shown_fonts(ctx);
        if self.fonts != fonts {
            self.cards.clear();
            self.fonts = fonts;
        }
        let key = card_key(template);
        let moves = template.title.moves();
        let stale = self.cards.get(&key).is_none_or(|c| c.size != size);
        if stale {
            let sprite = bridge::ask().title_picture(&self.fonts, &template.title, size, 1080);
            let dy = if moves {
                scrolled(sprite.as_ref(), size.1, fraction)
            } else {
                0
            };
            let texture = ctx.load_texture(
                format!("title-card-{}", template.label),
                picture(sprite.as_ref(), size, dy),
                TextureOptions::LINEAR,
            );
            self.cards.insert(
                key.clone(),
                Card {
                    size,
                    sprite,
                    texture,
                    fraction,
                },
            );
        }
        let card = self.cards.get_mut(&key).expect("made above");
        if moves && card.fraction != fraction {
            let dy = scrolled(card.sprite.as_ref(), size.1, fraction);
            card.texture.set(
                picture(card.sprite.as_ref(), size, dy),
                TextureOptions::LINEAR,
            );
            card.fraction = fraction;
        }
        card.texture.id()
    }
}

#[derive(Clone, PartialEq)]
struct Drawing {
    fonts: Fonts,
    title: Title,
    size: (u32, u32),
    timeline: u32,
}

impl Drawing {
    fn drawn(&self) -> ColorImage {
        let sprite =
            bridge::ask().title_picture(&self.fonts, &self.title, self.size, self.timeline);
        let dy = match self.title.moves() {
            true => scrolled(sprite.as_ref(), self.size.1, 0.5),
            false => 0,
        };
        picture(sprite.as_ref(), self.size, dy)
    }
}

struct Thumb {
    of: Drawing,
    texture: Option<TextureHandle>,
    used: u64,
}

struct Maker {
    asks: Sender<((Option<SheetKey>, ClipId), Drawing)>,
    made: Receiver<((Option<SheetKey>, ClipId), Drawing, ColorImage)>,
}

impl Maker {
    fn start(ctx: egui::Context) -> Self {
        let (asks, asked) = channel::<((Option<SheetKey>, ClipId), Drawing)>();
        let (done, made) = channel();
        let _ = threads::spawn("vidcut-title-thumbs", Work::Interactive, move || {
            while let Ok(first) = asked.recv() {
                let all = std::iter::once(first).chain(asked.try_iter());
                let newest: HashMap<(Option<SheetKey>, ClipId), Drawing> = all.collect();
                for (clip, of) in newest {
                    let image = of.drawn();
                    if done.send((clip, of, image)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
        });
        Self { asks, made }
    }
}

#[derive(Default)]
pub(crate) struct Thumbs {
    fonts: Fonts,
    kept: RefCell<Uncapped<(Option<SheetKey>, ClipId), Thumb>>,
    maker: OnceCell<Maker>,
}

impl Thumbs {
    pub(crate) fn begin_frame(&mut self, ctx: &egui::Context) {
        let kept = self.kept.get_mut();
        let fonts = shown_fonts(ctx);
        if self.fonts != fonts {
            kept.clear();
            self.fonts = fonts;
        }
        for (clip, of, image) in self.maker.get().iter().flat_map(|m| m.made.try_iter()) {
            if let Some(thumb) = kept.get_mut(&clip).filter(|t| t.of == of) {
                let texture = ctx.load_texture("title-thumb", image, TextureOptions::LINEAR);
                thumb.texture = Some(texture);
            }
        }
        let frame = ctx.cumulative_frame_nr();
        let unused = |(_, t): (&(Option<SheetKey>, ClipId), &Thumb)| t.used + 1 < frame;
        while kept.len() > KEPT && kept.iter().next().is_some_and(unused) {
            kept.pop_oldest();
        }
    }

    pub(crate) fn of(
        &self,
        ctx: &egui::Context,
        p: &Project,
        sheet: Option<&SheetKey>,
        clip: &Clip,
    ) -> Option<TextureId> {
        let title = clip.title()?;
        let shape = f64::from(p.width()) / f64::from(p.height().max(1));
        let width = (f64::from(THUMB_HEIGHT) * shape).round() as u32;
        let size = (width.max(1), THUMB_HEIGHT);
        let (timeline, used) = (p.height(), ctx.cumulative_frame_nr());
        let key = (sheet.cloned(), clip.id);
        let mut kept = self.kept.borrow_mut();
        let was = kept.get_mut(&key).map(|thumb| {
            thumb.used = used;
            let of = &thumb.of;
            let same = (of.size, of.timeline) == (size, timeline) && of.title == *title;
            (same, thumb.texture.clone())
        });
        let (same, texture) = was.unwrap_or_default();
        let shown = texture.as_ref().map(TextureHandle::id);
        if !same {
            let of = Drawing {
                fonts: self.fonts.clone(),
                title: title.clone(),
                size,
                timeline,
            };
            let maker = self.maker.get_or_init(|| Maker::start(ctx.clone()));
            let _ = maker.asks.send((key.clone(), of.clone()));
            kept.insert(key, Thumb { of, texture, used });
        }
        shown
    }
}

impl Workspace {
    pub(crate) fn left_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (tab, label) in [
                (LeftTab::Pool, "Media"),
                (LeftTab::SyncBin, "Sync Bin"),
                (LeftTab::Transitions, "Transitions"),
                (LeftTab::Titles, "Titles"),
                (LeftTab::Effects, "Effects"),
                (LeftTab::Inspector, "Inspector"),
                (LeftTab::Keyframes, "Keyframes"),
            ] {
                if ui.selectable_label(self.desk.left == tab, label).clicked() {
                    self.desk.left = tab_after_click(self.desk.left, tab);
                    ui.ctx().request_repaint();
                    if tab == LeftTab::SyncBin {
                        self.show_timeline();
                    }
                }
            }
        });
    }

    pub(crate) fn add_title_template(&mut self, ctx: &egui::Context, template: &Template) {
        let mut params = template.params();
        params["at"] = json!(self.snap.timeline.position);
        if self.desk.page == Page::Edit {
            params["gap"] = json!(true);
        }
        self.inspector
            .add_title_after(Ask::send(&self.live, ctx, "titles.add", params));
    }

    pub(crate) fn end_title_hover(&mut self) {
        if self.library.titles.hovered.take().is_some() {
            self.live.preview(Preview::FreeTitle(None));
        }
    }

    pub(crate) fn titles_panel(&mut self, ui: &mut egui::Ui) {
        self.titles_cards(ui, false);
    }

    pub(super) fn titles_cards(&mut self, ui: &mut egui::Ui, flat: bool) {
        self.titles_cards_filtered(ui, flat, false);
    }

    pub(super) fn titles_cards_filtered(
        &mut self,
        ui: &mut egui::Ui,
        flat: bool,
        favorites_only: bool,
    ) -> bool {
        let Some(p) = self.project_shared() else {
            if !favorites_only {
                ui.label(dim("Open a project to add titles"));
            }
            return false;
        };
        let all_templates = templates(self.inspector.looks(LookKind::Titles));
        let keys: Vec<String> = all_templates.iter().map(card_key).collect();
        self.library.titles.cards.retain(|k, _| keys.contains(k));
        let shown_templates: Vec<Template> = all_templates
            .into_iter()
            .filter(|t| !favorites_only || self.is_favorite_effect(&title_key(&t.label)))
            .collect();
        if favorites_only && shown_templates.is_empty() {
            return false;
        }
        if !favorites_only {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Titles").strong());
                ui.checkbox(&mut self.library.titles.hover_scrub, "Hover Scrub Preview");
            });
            ui.label(dim(
                "Drag a title onto a timeline, or double-click to add it.",
            ));
            ui.add_space(6.0);
        } else {
            ui.label(RichText::new("Titles").strong());
        }
        let (w, h) = (p.width().max(1), p.height().max(1));
        let size = (
            RENDER_WIDTH,
            ((f64::from(RENDER_WIDTH) * f64::from(h) / f64::from(w)).round() as u32).max(1),
        );
        let card_h = CARD_WIDTH * size.1 as f32 / size.0 as f32;
        let cell = vec2(
            CARD_WIDTH,
            card_h + ui.spacing().item_spacing.y + ui.text_style_height(&TextStyle::Body),
        );
        let mut hovered = None;
        let mut grabbed = None;
        let mut added = None;
        let mut toggle_fav: Option<String> = None;
        let animated: Vec<Look> = if favorites_only {
            Vec::new()
        } else {
            self.inspector
                .looks(LookKind::Subtitles)
                .iter()
                .filter(|l| matches!(&l.styled, Styled::Subtitles(s) if s.style.words.is_some()))
                .cloned()
                .collect()
        };
        let mut look_grab = None;
        cards_area(ui, flat, |ui| {
            ui.horizontal_wrapped(|ui| {
                for t in &shown_templates {
                    let key = title_key(&t.label);
                    let is_fav = self.is_favorite_effect(&key);
                    ui.allocate_ui_with_layout(cell, Layout::top_down(Align::Min), |ui| {
                        let (rect, resp) = ui
                            .allocate_exact_size(vec2(CARD_WIDTH, card_h), Sense::click_and_drag());
                        let across = resp.hover_pos().map(|pos| {
                            f64::from(((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
                        });
                        let fraction = across
                            .filter(|_| t.title.moves())
                            .map_or(0.5, |f| (f * STEPS).round() / STEPS);
                        let tex = self.library.titles.card(ui.ctx(), t, size, fraction);
                        ui.painter().image(
                            tex,
                            rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                        if resp.hovered() {
                            ui.painter().rect_stroke(
                                rect,
                                2.0,
                                Stroke::new(1.5, theme::colors().accent),
                                StrokeKind::Inside,
                            );
                            hovered = Some((t, (fraction * STEPS).round() as i64));
                        }
                        if favorite_star(ui, rect, resp.hovered(), is_fav, &key) {
                            toggle_fav = Some(key);
                        } else {
                            if resp.drag_started()
                                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                            {
                                grabbed = Some((t, press));
                            }
                            if resp.double_clicked() {
                                added = Some(t);
                            }
                        }
                        ui.label(&t.label);
                    });
                }
            });
            if !animated.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Animated Subtitles").strong());
                ui.add_space(4.0);
                if let Some(Took::Drag(l, press)) =
                    self.library.titles.animated.show(ui, &animated, "")
                {
                    look_grab = Some((l.name.clone(), press));
                }
            }
            if favorites_only {
                ui.add_space(6.0);
            }
        });
        if let Some(key) = toggle_fav {
            self.toggle_favorite_effect(&key);
        }
        if let Some((name, press)) = look_grab {
            self.timeline.start_look_drag(name, press);
        }
        if let Some((t, press)) = grabbed {
            self.timeline.start_title_drag(&p, t.clone(), press);
        }
        if let Some(t) = added {
            self.add_title_template(ui.ctx(), t);
        }
        let want = hovered
            .filter(|_| self.library.titles.hover_scrub && self.timeline.drag().is_none())
            .map(|(t, step)| (t, (card_key(t), step)));
        match want {
            Some((t, w)) if Some(&w) != self.library.titles.hovered.as_ref() => {
                let at = self.snap.timeline.position;
                let gap = self.desk.page == Page::Edit;
                let shown = FreeTitle {
                    title: t.title.clone(),
                    at,
                    fraction: w.1 as f64 / STEPS,
                    gap,
                };
                self.live.preview(Preview::FreeTitle(Some(shown)));
                self.library.titles.hovered = Some(w);
            }
            Some(_) => {}
            None => self.end_title_hover(),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_params_includes_custom_style() {
        let mut title = templates(&[])[0].title.clone();
        title.style.font = Some("Project Mono".into());
        let template = Template {
            label: "Project Mono".into(),
            title,
            look: None,
            tip: "Font".into(),
        };
        let params = template.params();
        assert_eq!(params["style"]["font"], json!("Project Mono"));
    }
}
