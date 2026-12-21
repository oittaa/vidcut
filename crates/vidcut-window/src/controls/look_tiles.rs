use std::collections::HashMap;

use eframe::egui::{self, RichText, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions};
use vidcut_project::letters::Sprite;
use vidcut_project::model::{SubtitleOutline, SubtitleStyle};
use vidcut_settings::looks::{Look, Styled};

use crate::bridge::{self, Fonts};
use crate::controls::dialog;
use crate::controls::fonts::shown_fonts;
use crate::controls::theme;

const BACKDROP: [u8; 3] = [30, 30, 32];

pub(crate) fn picture<'a>(
    sprites: impl IntoIterator<Item = &'a vidcut_project::letters::Sprite>,
    (w, h): (u32, u32),
    dy: i32,
) -> egui::ColorImage {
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
    egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba)
}

const SAMPLE: &str = "say it";
const SAMPLE_WORDS: [i64; 2] = [0, 10];
const SAMPLE_SIZE: f64 = 0.34;
const GAP: f32 = 8.0;
const TILE: egui::Vec2 = egui::vec2((dialog::WIDTH - 4.0 * GAP) / 5.0, 44.0);

fn sample(fonts: &Fonts, style: &SubtitleStyle, (w, h): (u32, u32)) -> Vec<Sprite> {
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
    bridge::ask().subtitle_picture(fonts, &shown, &style, (w, h))
}

pub(crate) enum Took<'a> {
    Click(&'a Look),
    Drag(&'a Look, egui::Pos2),
}

#[derive(Default)]
pub(crate) struct Tiles {
    kept: HashMap<(Fonts, String), TextureHandle>,
    shown: HashMap<(Fonts, String), TextureHandle>,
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
        let style_key = serde_json::to_string(style).unwrap_or_default();
        let key = (
            fonts.clone(),
            format!("{name} {}x{} {style_key}", size.0, size.1),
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

    pub(crate) fn show<'a>(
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
