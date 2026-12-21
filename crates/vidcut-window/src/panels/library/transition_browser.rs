use eframe::egui::{
    self, Align, Layout, Mesh, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind,
    TextStyle, pos2, vec2,
};
use vidcut_commands::{EditCommand, EditDissolve, Request, TrackRef};
use vidcut_project::model::TrackSlot;
use vidcut_project::model::{
    AudioTransition, Course, EdgeWipe, FadeGain, Motion, PictureTransition, PushPreset,
    SlidePreset, SmoothMode, SmoothProcess, TrackKind,
};
use vidcut_project::time::TimeSpec;

use crate::controls::theme;
use crate::controls::theme::dim;
use crate::panels::library::{
    LibraryAction, LibraryDrag, LibraryEnv, LibraryUi, audio_transition_key, cards_area,
    favorite_star, transition_key,
};

type Card = (&'static str, PictureTransition);

pub(crate) const GROUPS: [(&str, &[Card]); 3] = [
    (
        "Dissolve",
        &[
            ("Cross Dissolve", PictureTransition::Dissolve),
            (
                "Dip To Color Dissolve",
                PictureTransition::DipToColor { color: [0, 0, 0] },
            ),
            (
                "Smooth Cut",
                PictureTransition::SmoothCut {
                    mode: SmoothMode::Better,
                    process: SmoothProcess::Ai,
                    course: Course::PLAIN,
                },
            ),
        ],
    ),
    (
        "Wipe",
        &[(
            "Edge Wipe",
            PictureTransition::Wipe {
                wipe: EdgeWipe::PLAIN,
            },
        )],
    ),
    (
        "Motion",
        &[
            (
                "Push",
                PictureTransition::Push {
                    preset: PushPreset::Left,
                    motion: Motion::PLAIN,
                },
            ),
            (
                "Slide",
                PictureTransition::Slide {
                    preset: SlidePreset::LeftRight,
                    out: false,
                    motion: Motion::PLAIN,
                },
            ),
        ],
    ),
];

type AudioCard = (&'static str, AudioTransition);

pub(super) const AUDIO_GROUPS: [(&str, &[AudioCard]); 1] = [(
    "Cross Fade",
    &[
        (
            "Cross Fade +3 dB",
            AudioTransition::cross_fade(FadeGain::Plus3Db),
        ),
        (
            "Cross Fade -3 dB",
            AudioTransition::cross_fade(FadeGain::Minus3Db),
        ),
        (
            "Cross Fade 0 dB",
            AudioTransition::cross_fade(FadeGain::ZeroDb),
        ),
    ],
)];

const CARD_WIDTH: f32 = 120.0;
const CARD_HEIGHT: f32 = 68.0;

fn paint_audio(painter: &Painter, rect: Rect, curve: FadeGain) {
    let colors = theme::colors();
    painter.rect_filled(rect, 0.0, colors.track);
    let inner = rect.shrink2(vec2(8.0, 10.0));
    let mid = inner.center().x;
    painter.line_segment(
        [pos2(mid, inner.top()), pos2(mid, inner.bottom())],
        Stroke::new(1.0, colors.text_dim),
    );
    let law = curve.render_curve();
    let steps = 24usize;
    let mut out_pts = Vec::with_capacity(steps + 1);
    let mut in_pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let x = inner.left() + inner.width() * t as f32;
        let y_out = inner.bottom() - inner.height() * law.gain(1.0 - t) as f32;
        let y_in = inner.bottom() - inner.height() * law.gain(t) as f32;
        out_pts.push(pos2(x, y_out));
        in_pts.push(pos2(x, y_in));
    }
    painter.add(Shape::line(out_pts, Stroke::new(2.0, colors.clip)));
    painter.add(Shape::line(in_pts, Stroke::new(2.0, colors.text)));
}

fn paint(painter: &Painter, rect: Rect, kind: &PictureTransition) {
    let colors = theme::colors();
    let (from, to) = (colors.track, colors.clip);
    match kind {
        PictureTransition::Dissolve | PictureTransition::SmoothCut { .. } => {
            let mut mesh = Mesh::default();
            for (pos, color) in [
                (rect.left_top(), from),
                (rect.right_top(), to),
                (rect.right_bottom(), to),
                (rect.left_bottom(), from),
            ] {
                mesh.colored_vertex(pos, color);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(Shape::mesh(mesh));
            if !kind.is_dissolve() {
                let line = Stroke::new(2.0, colors.text);
                let (c, r) = (rect.center(), rect.height() * 0.18);
                let (a, b) = (pos2(c.x - 24.0, c.y), pos2(c.x + 24.0, c.y));
                painter.circle_stroke(a, r, line);
                painter.circle_stroke(b, r, line);
                painter.line_segment([pos2(a.x + r, c.y), pos2(b.x - r, c.y)], line);
            }
        }
        PictureTransition::DipToColor { color } => {
            let [r, g, b] = *color;
            let dip = egui::Color32::from_rgb(r, g, b);
            let mid = rect.center().x;
            let mut mesh = Mesh::default();
            for (x, c) in [(rect.left(), from), (mid, dip), (rect.right(), to)] {
                mesh.colored_vertex(pos2(x, rect.top()), c);
                mesh.colored_vertex(pos2(x, rect.bottom()), c);
            }
            for i in [0, 2] {
                mesh.add_triangle(i, i + 1, i + 3);
                mesh.add_triangle(i, i + 3, i + 2);
            }
            painter.add(Shape::mesh(mesh));
        }
        PictureTransition::Wipe { wipe } => {
            painter.rect_filled(rect, 0.0, from);
            let (sin, cos) = f64::from(wipe.angle).to_radians().sin_cos();
            let way = vec2(sin as f32, -cos as f32);
            let ahead = |p: Pos2| (p - rect.center()).dot(way);
            let corners = [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ];
            let mut incoming = Vec::new();
            for (i, &a) in corners.iter().enumerate() {
                let b = corners[(i + 1) % corners.len()];
                let (da, db) = (ahead(a), ahead(b));
                if da < 0.0 {
                    incoming.push(a);
                }
                if (da < 0.0) != (db < 0.0) {
                    incoming.push(a + (b - a) * (da / (da - db)));
                }
            }
            painter.add(Shape::convex_polygon(incoming, to, Stroke::NONE));
        }
        PictureTransition::Push { .. } | PictureTransition::Slide { .. } => {
            painter.rect_filled(rect, 0.0, from);
            let edge = rect.left() + rect.width() * 0.45;
            let incoming = Rect::from_min_max(rect.min, pos2(edge, rect.bottom()));
            painter.rect_filled(incoming, 0.0, to);
            let line = Stroke::new(2.0, colors.text);
            if matches!(kind, PictureTransition::Push { .. }) {
                let c = rect.center();
                painter.arrow(pos2(c.x - 18.0, c.y), vec2(36.0, 0.0), line);
            } else {
                painter.line_segment([pos2(edge, rect.top()), pos2(edge, rect.bottom())], line);
            }
        }
    }
}

fn first_audio_track(env: &LibraryEnv<'_>) -> Option<TrackRef> {
    env.project
        .and_then(|p| {
            p.tracks(env.sheet_id)
                .iter()
                .find(|t| t.kind == TrackKind::Audio)
                .map(|t| TrackRef::Id(t.id))
        })
        .or_else(|| TrackSlot::new(TrackKind::Audio, 1).map(TrackRef::Slot))
}

impl LibraryUi {
    pub(crate) fn transitions_panel(
        &mut self,
        ui: &mut egui::Ui,
        env: &LibraryEnv<'_>,
    ) -> Vec<LibraryAction> {
        let mut out = Vec::new();
        if env.project.is_none() {
            ui.label(dim("Open a project to add transitions"));
            return out;
        }
        ui.horizontal(|ui| {
            for (fav, label) in [(false, "All"), (true, "Favorites")] {
                if ui
                    .selectable_label(self.transitions_favorites == fav, label)
                    .clicked()
                {
                    self.transitions_favorites = fav;
                }
            }
        });
        if !Self::transitions_cards_filtered(ui, env, false, self.transitions_favorites, &mut out)
            && self.transitions_favorites
        {
            ui.label(dim("No Favorites"));
        }
        out
    }

    pub(super) fn transitions_cards(
        ui: &mut egui::Ui,
        env: &LibraryEnv<'_>,
        flat: bool,
        out: &mut Vec<LibraryAction>,
    ) {
        Self::transitions_cards_filtered(ui, env, flat, false, out);
    }

    pub(super) fn transitions_cards_filtered(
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
        let mut grabbed = None;
        let mut added = None;
        let mut to_selected = None;
        let mut toggle_fav: Option<String> = None;
        let mut shown = false;
        let can_select = |kind| (env.transition_params)(kind).is_some();
        cards_area(ui, flat, |ui| {
            for (group, cards) in GROUPS {
                let items: Vec<_> = cards
                    .iter()
                    .filter(|(_, kind)| !favorites_only || env.is_favorite(transition_key(kind)))
                    .collect();
                if items.is_empty() {
                    continue;
                }
                shown = true;
                ui.label(RichText::new(group).strong());
                ui.horizontal_wrapped(|ui| {
                    for (label, kind) in items {
                        let key = transition_key(kind);
                        let is_fav = env.is_favorite(key);
                        ui.allocate_ui_with_layout(cell, Layout::top_down(Align::Min), |ui| {
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(CARD_WIDTH, CARD_HEIGHT),
                                Sense::click_and_drag(),
                            );
                            paint(ui.painter(), rect, kind);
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
                                    grabbed = Some(((kind.clone(), *label), press));
                                }
                                if resp.double_clicked() {
                                    added = Some(kind.clone());
                                }
                            }
                            ui.label(*label);
                            resp.context_menu(|ui| {
                                let item =
                                    egui::Button::new("Add to Selected Edit Points and Clips");
                                if ui.add_enabled(can_select(kind), item).clicked() {
                                    to_selected = Some(kind.clone());
                                    ui.close();
                                }
                            });
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(key) = toggle_fav {
            out.push(LibraryAction::ToggleFavorite(key));
        }
        if let Some((card, press)) = grabbed {
            out.push(LibraryAction::StartDrag(LibraryDrag::Transition(
                card, press,
            )));
        }
        if let Some(kind) = added {
            out.push(LibraryAction::SendAsking(Box::new(Request::Edit(
                EditCommand::EditDissolve(EditDissolve {
                    at: Some(TimeSpec::Frames(env.position)),
                    transition: kind,
                    sound: false,
                    ..EditDissolve::default()
                }),
            ))));
        }
        if let Some(params) = to_selected.and_then(|k| (env.transition_params)(&k)) {
            out.push(LibraryAction::SendAsking(Box::new(Request::Edit(
                EditCommand::EditDissolve(params),
            ))));
        }
        shown
    }

    pub(super) fn audio_transitions_cards(
        ui: &mut egui::Ui,
        env: &LibraryEnv<'_>,
        flat: bool,
        out: &mut Vec<LibraryAction>,
    ) {
        Self::audio_transitions_cards_filtered(ui, env, flat, false, out);
    }

    pub(super) fn audio_transitions_cards_filtered(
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
        let mut grabbed = None;
        let mut added = None;
        let mut to_selected = None;
        let mut toggle_fav: Option<String> = None;
        let mut shown = false;
        let can_select = |kind| (env.audio_transition_params)(kind).is_some();
        let groups = filtered_audio_groups(favorites_only, |k| env.is_favorite(k));
        cards_area(ui, flat, |ui| {
            for (group, items) in &groups {
                shown = true;
                ui.label(RichText::new(*group).strong());
                ui.horizontal_wrapped(|ui| {
                    for &(label, kind) in items {
                        let key = audio_transition_key(kind);
                        let is_fav = env.is_favorite(key);
                        ui.allocate_ui_with_layout(cell, Layout::top_down(Align::Min), |ui| {
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(CARD_WIDTH, CARD_HEIGHT),
                                Sense::click_and_drag(),
                            );
                            paint_audio(ui.painter(), rect, kind.curve());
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
                                    added = Some(kind);
                                }
                            }
                            ui.label(label);
                            resp.context_menu(|ui| {
                                let item =
                                    egui::Button::new("Add to Selected Edit Points and Clips");
                                if ui.add_enabled(can_select(kind), item).clicked() {
                                    to_selected = Some(kind);
                                    ui.close();
                                }
                            });
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(key) = toggle_fav {
            out.push(LibraryAction::ToggleFavorite(key));
        }
        if let Some((card, press)) = grabbed {
            out.push(LibraryAction::StartDrag(LibraryDrag::AudioTransition(
                card, press,
            )));
        }
        if let Some(kind) = added {
            let track = first_audio_track(env);
            out.push(LibraryAction::Send(Box::new(Request::Edit(
                EditCommand::EditDissolve(EditDissolve {
                    at: Some(TimeSpec::Frames(env.position)),
                    track,
                    picture: false,
                    sound: true,
                    audio_transition: Some(kind),
                    ..EditDissolve::default()
                }),
            ))));
        }
        if let Some(params) = to_selected.and_then(|k| (env.audio_transition_params)(k)) {
            out.push(LibraryAction::Send(Box::new(Request::Edit(
                EditCommand::EditDissolve(params),
            ))));
        }
        shown
    }
}

fn filtered_audio_groups(
    favorites_only: bool,
    is_fav: impl Fn(&str) -> bool,
) -> Vec<(&'static str, Vec<AudioCard>)> {
    AUDIO_GROUPS
        .iter()
        .filter_map(|&(group, cards)| {
            let items: Vec<AudioCard> = cards
                .iter()
                .copied()
                .filter(|&(_, kind)| !favorites_only || is_fav(audio_transition_key(kind)))
                .collect();
            (!items.is_empty()).then_some((group, items))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_audio_groups_filters_by_per_preset_favorite_keys() {
        let all = filtered_audio_groups(false, |_| false);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].1.len(), 3);

        let none = filtered_audio_groups(true, |_| false);
        assert!(none.is_empty());

        let key = audio_transition_key(AudioTransition::cross_fade(FadeGain::Minus3Db));
        let fav = filtered_audio_groups(true, |k| k == key);
        assert_eq!(fav.len(), 1);
        assert_eq!(
            fav[0].1,
            vec![(
                "Cross Fade -3 dB",
                AudioTransition::cross_fade(FadeGain::Minus3Db)
            )]
        );
    }
}
