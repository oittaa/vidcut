use std::collections::HashMap;

use eframe::egui::{self, RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions};
use vidcut_av::burn::{FontSet, Sprite};
use vidcut_project::looks::{Look, Styled};
use vidcut_project::model::{Place, SubtitleOutline, SubtitleStyle};

use super::subtitles::shown_fonts;
use super::title_browser::picture;
use super::{dialog, theme};

const SAMPLE: &str = "say it";
const SAMPLE_WORDS: [i64; 2] = [0, 10];
const SAMPLE_SIZE: f64 = 0.34;
const GAP: f32 = 8.0;
const TILE: egui::Vec2 = egui::vec2((dialog::WIDTH - 4.0 * GAP) / 5.0, 44.0);

fn sample(fonts: &FontSet, style: &SubtitleStyle, (w, h): (u32, u32)) -> Vec<Sprite> {
    let grown = SAMPLE_SIZE / style.text_fraction();
    let style = SubtitleStyle {
        size: Some(SAMPLE_SIZE),
        margin: Some(0.03),
        outline: style.outline.as_ref().map(|o| SubtitleOutline {
            size: o.size.map(|s| s * grown),
            ..o.clone()
        }),
        ..style.clone()
    };
    let shown = vidcut_project::subtitles::shown(SAMPLE, &SAMPLE_WORDS, &[], &style, 0, 30.0, None);
    let cue = vidcut_av::burn::Painted {
        shown: &shown,
        place: Place::Middle,
        style: &style,
    };
    vidcut_av::burn::paint(fonts, &[cue], w, h, 1080).all()
}

pub(super) enum Took<'a> {
    Click(&'a Look),
    Drag(&'a Look, egui::Pos2),
}

#[derive(Default)]
pub(super) struct Tiles {
    kept: HashMap<String, TextureHandle>,
    shown: HashMap<String, TextureHandle>,
}

impl std::fmt::Debug for Tiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tiles")
            .field("kept", &self.kept.len())
            .finish()
    }
}

impl Tiles {
    fn texture(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        style: &SubtitleStyle,
        size: (u32, u32),
    ) -> egui::TextureId {
        let fonts = shown_fonts(ctx);
        let key = format!(
            "fg={} {name} {}x{} {}",
            fonts.id(),
            size.0,
            size.1,
            serde_json::to_string(style).unwrap_or_default()
        );
        if let Some(shown) = self.shown.get(&key) {
            return shown.id();
        }
        let texture = self.kept.remove(&key).unwrap_or_else(|| {
            ctx.load_texture(
                format!("look-tile-{name}"),
                picture(&sample(&fonts, style, size), size, 0),
                TextureOptions::LINEAR,
            )
        });
        let id = texture.id();
        self.shown.insert(key, texture);
        id
    }

    pub(super) fn show<'a>(
        &mut self,
        ui: &mut egui::Ui,
        looks: &'a [Look],
        chosen: &str,
    ) -> Option<Took<'a>> {
        let ppp = ui.ctx().pixels_per_point();
        let size = ((TILE.x * ppp).round() as u32, (TILE.y * ppp).round() as u32);
        let c = theme::colors();
        let corners = ui.visuals().widgets.inactive.corner_radius;
        let mut took = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
            for look in looks {
                let Styled::Subtitles(l) = &look.styled else {
                    continue;
                };
                let id = self.texture(ui.ctx(), &look.name, &l.style, size);
                let on = look.name.eq_ignore_ascii_case(chosen);
                let r = ui
                    .vertical(|ui| {
                        ui.set_width(TILE.x);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let tile = ui.add(
                            egui::Image::new((id, TILE))
                                .corner_radius(corners)
                                .sense(Sense::click_and_drag()),
                        );
                        let stroke = match (on, tile.hovered()) {
                            (true, _) => Stroke::new(2.0, c.selection),
                            (false, true) => Stroke::new(1.0, c.text_dim),
                            (false, false) => Stroke::new(1.0, c.line),
                        };
                        ui.painter()
                            .rect_stroke(tile.rect, corners, stroke, StrokeKind::Outside);
                        let name = RichText::new(&look.name).small().color(match on {
                            true => c.text,
                            false => c.text_dim,
                        });
                        let label = ui
                            .vertical_centered(|ui| {
                                ui.add(
                                    egui::Label::new(name)
                                        .truncate()
                                        .sense(Sense::click_and_drag()),
                                )
                            })
                            .inner;
                        tile.union(label)
                    })
                    .inner;
                if r.clicked() {
                    took = Some(Took::Click(look));
                } else if r.drag_started()
                    && let Some(press) = ui.input(|i| i.pointer.press_origin())
                {
                    took = Some(Took::Drag(look, press));
                }
            }
        });
        self.kept = std::mem::take(&mut self.shown);
        took
    }
}
