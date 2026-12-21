use eframe::egui::{
    self, Align, Color32, ColorImage, Context, Id, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, TextStyle, TextureHandle, TextureOptions, pos2, vec2,
};
use vidcut_commands::{GeneratorSettings, Request, ViewerLoad, WindowCommand};
use vidcut_project::generators::{Pattern, RGBA_F32, draw};
use vidcut_project::model::{Generator, GeneratorKind};

use crate::bridge;
use crate::controls::theme;
use crate::panels::library::{
    LibraryAction, LibraryDrag, LibraryEnv, LibraryUi, cards_area, favorite_star, generator_key,
};
use vidcut_project::lookup::titles::default_length;

type Card = (&'static str, GeneratorKind);

pub(super) const CARDS: [Card; 12] = [
    (Generator::TEN_STEP, GeneratorKind::TenStep),
    (Generator::HUNDRED_MV_STEPS, GeneratorKind::HundredMvSteps),
    (Generator::BT2111_HLG_NARROW, GeneratorKind::Bt2111HlgNarrow),
    (Generator::BT2111_PQ_FULL, GeneratorKind::Bt2111PqFull),
    (Generator::BT2111_PQ_NARROW, GeneratorKind::Bt2111PqNarrow),
    (Generator::EBU_COLOR_BAR, GeneratorKind::EbuColorBar),
    (
        Generator::FOUR_COLOR_GRADIENT,
        GeneratorKind::FourColorGradient,
    ),
    (Generator::GREY_SCALE, GeneratorKind::GreyScale),
    (Generator::SMPTE_COLOR_BAR, GeneratorKind::SmpteColorBar),
    (Generator::SOLID_COLOR, GeneratorKind::SolidColor),
    (Generator::WINDOW, GeneratorKind::Window),
    (Generator::YCBCR_RAMP, GeneratorKind::YcbcrRamp),
];

const CARD_WIDTH: f32 = 120.0;
const CARD_HEIGHT: f32 = 68.0;
const CARD_PIXELS: (usize, usize) = (240, 136);
const CARD_DRAWN: (u32, u32) = (1920, 1080);

fn pattern_of(kind: GeneratorKind) -> Option<Pattern> {
    bridge::ask().generator_pattern(kind, &GeneratorSettings::default())
}

fn eight(code: &[u8; 4]) -> u8 {
    (f32::from_le_bytes(*code) * 255.0).round() as u8
}

fn card_image(pattern: Pattern) -> ColorImage {
    let (w, h) = CARD_DRAWN;
    let stride = w as usize * RGBA_F32;
    let mut deep = vec![0; stride * h as usize];
    draw(
        pattern,
        CARD_DRAWN,
        vidcut_project::model::TimelineSpace::Sdr,
        &mut deep,
        stride,
    );
    let (across, down) = CARD_PIXELS;
    let mut rgb = Vec::with_capacity(across * down * 3);
    for y in 0..down {
        let line = y * h as usize / down * stride;
        for x in 0..across {
            let at = line + x * w as usize / across * RGBA_F32;
            let pixel = &deep[at..at + RGBA_F32];
            rgb.extend(pixel.as_chunks().0.iter().take(3).map(eight));
        }
    }
    ColorImage::from_rgb([across, down], &rgb)
}

fn card_texture(ctx: &Context, kind: GeneratorKind) -> Option<TextureHandle> {
    let id = Id::unique(("generator card", kind));
    if let Some(kept) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return Some(kept);
    }
    let image = card_image(pattern_of(kind)?);
    let made = ctx.load_texture("generator card", image, TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, made.clone()));
    Some(made)
}

fn paint(ui: &egui::Ui, rect: Rect, kind: GeneratorKind) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    match card_texture(ui.ctx(), kind) {
        Some(t) => {
            ui.painter().image(t.id(), rect, whole, Color32::WHITE);
        }
        None => {
            ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
        }
    }
}

impl LibraryUi {
    pub(super) fn generators_panel(
        ui: &mut egui::Ui,
        env: &LibraryEnv<'_>,
        out: &mut Vec<LibraryAction>,
    ) {
        Self::generators_cards(ui, env, false, out);
    }

    pub(super) fn generators_cards(
        ui: &mut egui::Ui,
        env: &LibraryEnv<'_>,
        flat: bool,
        out: &mut Vec<LibraryAction>,
    ) {
        Self::generators_cards_filtered(ui, env, flat, false, out);
    }

    pub(super) fn generators_cards_filtered(
        ui: &mut egui::Ui,
        env: &LibraryEnv<'_>,
        flat: bool,
        favorites_only: bool,
        out: &mut Vec<LibraryAction>,
    ) -> bool {
        let cell = vec2(
            CARD_WIDTH,
            CARD_HEIGHT + ui.spacing().item_spacing.y + ui.text_style_height(&TextStyle::Body),
        );
        let items: Vec<_> = CARDS
            .into_iter()
            .filter(|(_, kind)| !favorites_only || env.is_favorite(generator_key(*kind)))
            .collect();
        if items.is_empty() {
            return false;
        }
        let mut grabbed = None;
        let mut doubled = None;
        let mut toggle_fav: Option<String> = None;
        cards_area(ui, flat, |ui| {
            ui.label(RichText::new("Generators").strong());
            ui.horizontal_wrapped(|ui| {
                for (label, kind) in items {
                    let key = generator_key(kind);
                    let is_fav = env.is_favorite(key);
                    ui.allocate_ui_with_layout(cell, Layout::top_down(Align::Min), |ui| {
                        let (rect, resp) = ui.allocate_exact_size(
                            vec2(CARD_WIDTH, CARD_HEIGHT),
                            Sense::click_and_drag(),
                        );
                        paint(ui, rect, kind);
                        if resp.hovered() {
                            ui.painter().rect_stroke(
                                rect,
                                2.0,
                                Stroke::new(1.5, theme::colors().accent),
                                StrokeKind::Inside,
                            );
                        }
                        if favorite_star(ui, rect, resp.hovered(), is_fav, key) {
                            toggle_fav = Some(key.to_string());
                        } else {
                            if resp.drag_started()
                                && let Some(press) = ui.input(|i| i.pointer.press_origin())
                            {
                                grabbed = Some(((kind, label), press));
                            }
                            if resp.double_clicked() {
                                doubled = Some(kind);
                            }
                        }
                        ui.add(egui::Label::new(label).truncate());
                    });
                }
            });
            ui.add_space(6.0);
        });
        if let Some(key) = toggle_fav {
            out.push(LibraryAction::ToggleFavorite(key));
        }
        if let Some(((kind, label), press)) = grabbed
            && let Some(p) = env.project
        {
            let card = (kind, GeneratorSettings::default(), label.to_string());
            out.push(LibraryAction::StartDrag(LibraryDrag::Generator(
                card,
                default_length(p),
                press,
            )));
        }
        if let Some(kind) = doubled {
            out.push(LibraryAction::Send(Box::new(Request::Window(
                WindowCommand::ViewerLoad(ViewerLoad {
                    generator: Some(kind),
                    ..ViewerLoad::default()
                }),
            ))));
        }
        true
    }
}
