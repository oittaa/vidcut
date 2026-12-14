use crate::bridge::{FreeTitle, Preview};
use std::collections::HashMap;
use std::sync::Arc;

use crate::bridge::{self, Fonts};
use eframe::egui::{
    self, Align, Color32, ColorImage, Layout, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    TextStyle, TextureHandle, TextureId, TextureOptions, vec2,
};
use serde_json::json;
use vidcut_commands::Page;
use vidcut_project::letters::Sprite;
use vidcut_project::looks::{Look, LookKind, Styled};
use vidcut_project::lru::Lru;
use vidcut_project::model::{Project, Title, TitleAlign, TitleKind};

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
const KEPT: usize = 64;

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

#[derive(Default)]
pub(crate) struct Thumbs {
    project: Option<Arc<Project>>,
    fonts: Fonts,
    shown_key: String,
    kept: Lru<(Title, u32, u32), TextureHandle, KEPT>,
    shown: Arc<HashMap<String, TextureId>>,
}

impl Thumbs {
    pub(crate) fn prepare(
        &mut self,
        ctx: &egui::Context,
        p: &Arc<Project>,
    ) -> Arc<HashMap<String, TextureId>> {
        let key = p.sheet_key().unwrap_or_default();
        self.prepare_view(ctx, &key, p, p)
    }

    pub(crate) fn prepare_view(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        p: &Project,
        base: &Arc<Project>,
    ) -> Arc<HashMap<String, TextureId>> {
        let fonts = shown_fonts(ctx);
        if self.fonts != fonts {
            self.kept.clear();
            self.shown_key.clear();
            self.fonts = fonts;
        }
        if self.shown_key == key && self.project.as_ref().is_some_and(|q| Arc::ptr_eq(q, base)) {
            return self.shown.clone();
        }
        let h = THUMB_HEIGHT;
        let w = ((f64::from(h) * f64::from(p.width()) / f64::from(p.height().max(1))).round()
            as u32)
            .max(1);
        let mut shown = HashMap::new();
        for c in p.tracks.every_clip() {
            let Some(t) = &c.title else {
                continue;
            };
            let cache_key = (t.clone(), w, p.height());
            let id = match self.kept.get(&cache_key) {
                Some(texture) => texture.id(),
                None => {
                    let sprite = bridge::ask().title_picture(&self.fonts, t, (w, h), p.height());
                    let dy = if t.moves() {
                        scrolled(sprite.as_ref(), h, 0.5)
                    } else {
                        0
                    };
                    let texture =
                        ctx.load_texture("title-thumb", picture(sprite.as_ref(), (w, h), dy), {
                            TextureOptions::LINEAR
                        });
                    let id = texture.id();
                    self.kept.insert(cache_key, texture);
                    id
                }
            };
            shown.insert(c.id.clone(), id);
        }
        let shown = Arc::new(shown);
        self.project = Some(base.clone());
        self.shown_key = key.to_string();
        self.shown = shown.clone();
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
        let all_templates = templates(self.inspector.looks().of(LookKind::Titles));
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
                .looks()
                .of(LookKind::Subtitles)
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
    use vidcut_project::model::Settings;

    use super::*;

    #[test]
    fn thumbs_prepare_reuses_shown_arc_for_unchanged_project() {
        let ctx = egui::Context::default();
        let p = Arc::new(Project::new(Settings::default()));
        let mut thumbs = Thumbs::default();
        let first = thumbs.prepare(&ctx, &p);
        let second = thumbs.prepare(&ctx, &p);
        assert!(Arc::ptr_eq(&first, &second));
        assert!(second.is_empty());
    }

    #[test]
    fn thumbs_prepare_refreshes_when_project_arc_changes() {
        let ctx = egui::Context::default();
        let p1 = Arc::new(Project::new(Settings::default()));
        let mut raw = Project::new(Settings::default());
        raw.tracks.clips_mut(0).push(vidcut_project::model::Clip {
            id: "t1".into(),
            media: String::new(),
            start: 0,
            duration: 50,
            source_in: 0,
            phase: 0.0,
            video: true,
            audio: None,
            enabled: true,
            name: None,
            effects: None,
            generator: None,
            title: Some(templates(&[])[0].title.clone()),
            adjustment: false,
            picture: None,
            compound: None,
            speed: None,
            retime: vidcut_project::model::ClipRetime::Project,
            color: None,
            render_cache: vidcut_project::model::ClipCache::Auto,
            link: None,
            linked_at: None,
            color_group: None,
            angle: None,
            versions: None,
            takes: None,
            camera_raw: None,
            rendered: false,
            grade_modified: None,
            sound_channels: Vec::new(),
            markers: Vec::new(),
        });
        let p2 = Arc::new(raw);
        let mut thumbs = Thumbs::default();
        let first = thumbs.prepare(&ctx, &p1);
        assert!(first.is_empty());
        drop(first);
        let second = thumbs.prepare(&ctx, &p2);
        assert_eq!(second.len(), 1);
        assert!(second.contains_key("t1"));
        let third = thumbs.prepare(&ctx, &p2);
        assert!(Arc::ptr_eq(&second, &third));
    }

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
