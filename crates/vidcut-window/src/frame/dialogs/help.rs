use std::collections::HashSet;

use eframe::egui::{self, RichText};
use vidcut_settings::shortcuts::{Bindings, Group, SHORTCUTS, Shortcut, key_name};

use crate::controls::dialog::near_center;
use crate::controls::theme;
use crate::frame::workspace::Workspace;

#[derive(Default)]
pub(super) struct HelpUi {
    pub(super) open: bool,
    search: String,
    explained: HashSet<&'static str>,
}

type Choices = (&'static str, Vec<(&'static str, &'static str)>);

impl Workspace {
    pub(crate) fn help_window(&mut self, ctx: &egui::Context) {
        let bindings = self.snap.bindings.clone();
        let help = &mut self.dialogs.help;
        if !help.open {
            help.search.clear();
            return;
        }
        let mut open = true;
        let height = (ctx.content_rect().height() * 0.8).max(400.0);
        egui::Window::new("Help")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([820.0, height])
            .default_pos(near_center(ctx, 820.0, height))
            .frame(egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::same(16)))
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut help.search)
                        .hint_text("Find a key, an action or a setting")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);
                let query = help.search.trim().to_lowercase();
                let groups: Vec<(Group, Vec<&Shortcut>)> = Group::ALL
                    .into_iter()
                    .map(|g| {
                        let rows = SHORTCUTS
                            .iter()
                            .filter(|s| s.group == g && matches(s, &query, &bindings))
                            .collect::<Vec<_>>();
                        (g, rows)
                    })
                    .filter(|(_, rows)| !rows.is_empty())
                    .collect();
                let found = choices(&query);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 6,
                                right: 14,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                if groups.is_empty() && found.is_empty() {
                                    ui.label(
                                        RichText::new(
                                            "Nothing matches. Try a key like J, or a word like trim.",
                                        )
                                        .color(theme::colors().text_dim),
                                    );
                                    return;
                                }
                                shortcuts(ui, &groups, &query, &bindings, &mut help.explained);
                                settings(ui, &found);
                            });
                    });
            });
        help.open = open;
    }
}

const GAP: i8 = 14;

fn shortcuts(
    ui: &mut egui::Ui,
    groups: &[(Group, Vec<&Shortcut>)],
    query: &str,
    bindings: &Bindings,
    explained: &mut HashSet<&'static str>,
) {
    if groups.is_empty() {
        return;
    }
    let (left, right) = groups.split_at(halves(groups));
    two_columns(ui, |ui, side| {
        for (g, rows) in [left, right][side] {
            group(ui, *g, rows, query, bindings, explained);
        }
    });
}

fn settings(ui: &mut egui::Ui, found: &[Choices]) {
    if found.is_empty() {
        return;
    }
    let (left, right) = found.split_at(found.len().div_ceil(2));
    two_columns(ui, |ui, side| {
        for (title, rows) in [left, right][side] {
            heading(ui, title);
            for (i, (name, does)) in rows.iter().enumerate() {
                choice(ui, name, does, i % 2 == 1);
            }
            ui.add_space(16.0);
        }
    });
}

fn two_columns(ui: &mut egui::Ui, mut side: impl FnMut(&mut egui::Ui, usize)) {
    if ui.available_width() < 640.0 {
        side(ui, 0);
        side(ui, 1);
        return;
    }
    let middle = ui.available_rect_before_wrap().center().x;
    let top = ui.cursor().top();
    ui.columns(2, |columns| {
        let (left, right) = columns.split_at_mut(1);
        egui::Frame::new()
            .inner_margin(egui::Margin {
                right: GAP,
                ..Default::default()
            })
            .show(&mut left[0], |ui| side(ui, 0));
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: GAP,
                ..Default::default()
            })
            .show(&mut right[0], |ui| side(ui, 1));
    });
    ui.painter().vline(
        middle,
        top..=ui.cursor().top(),
        egui::Stroke::new(1.0, theme::colors().line),
    );
}

fn halves(groups: &[(Group, Vec<&Shortcut>)]) -> usize {
    let total: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
    (1..=groups.len())
        .min_by_key(|&i| {
            let left: usize = groups[..i].iter().map(|(_, rows)| rows.len()).sum();
            left.abs_diff(total - left)
        })
        .unwrap_or(1)
}

pub(super) fn matches(s: &Shortcut, query: &str, bindings: &Bindings) -> bool {
    if query.is_empty() {
        return true;
    }
    let key = bindings.row(s).iter().any(|combo| {
        let keys = combo.join("+").to_lowercase();
        keys == query || keys.split('+').any(|k| k == query)
    });
    key || query.chars().count() > 1
        && (s.title.to_lowercase().contains(query) || explained_by(s, query, bindings))
}

fn explained_by(s: &Shortcut, query: &str, bindings: &Bindings) -> bool {
    s.explanation
        .is_some_and(|e| bindings.explain(e).to_lowercase().contains(query))
}

fn choices(query: &str) -> Vec<Choices> {
    [
        ("Upscaler", crate::panels::inspector::upscale::choices()),
        (
            "Retime Process",
            crate::panels::timeline::retime_process::choices(),
        ),
    ]
    .into_iter()
    .map(|(title, rows)| {
        let rows = rows
            .into_iter()
            .filter(|&(name, does)| found_in(&[title, name, does], query))
            .collect::<Vec<_>>();
        (title, rows)
    })
    .filter(|(_, rows)| !rows.is_empty())
    .collect()
}

fn found_in(texts: &[&str], query: &str) -> bool {
    query.is_empty()
        || query.chars().count() > 1 && texts.iter().any(|t| t.to_lowercase().contains(query))
}

pub(super) fn heading(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title.to_uppercase())
            .small()
            .strong()
            .color(theme::colors().accent),
    );
    ui.add_space(4.0);
}

fn group(
    ui: &mut egui::Ui,
    g: Group,
    rows: &[&Shortcut],
    query: &str,
    bindings: &Bindings,
    explained: &mut HashSet<&'static str>,
) {
    heading(ui, g.title());
    for (i, s) in rows.iter().enumerate() {
        row(ui, s, query, bindings, explained, i % 2 == 1);
    }
    ui.add_space(16.0);
}

fn row(
    ui: &mut egui::Ui,
    s: &Shortcut,
    query: &str,
    bindings: &Bindings,
    explained: &mut HashSet<&'static str>,
    stripe: bool,
) {
    let open = s.explanation.is_some()
        && (explained.contains(s.title) || (!query.is_empty() && explained_by(s, query, bindings)));
    let mut toggle = false;
    striped(ui, stripe, |ui| {
        ui.horizontal(|ui| {
            if s.explanation.is_some() {
                let r = mark(ui, open);
                let name = format!("What {} does", s.title);
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &name));
                toggle |= r.clicked();
            } else {
                ui.add_space(MARK + ui.spacing().item_spacing.x);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                keys(ui, &bindings.row(s));
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let name = egui::Label::new(s.title).wrap();
                    if s.explanation.is_some() {
                        toggle |= ui.add(name.sense(egui::Sense::click())).clicked();
                    } else {
                        ui.add(name);
                    }
                });
            });
        });
        if open && let Some(e) = s.explanation {
            indented(ui, dim(&bindings.explain(e)));
        }
    });
    if toggle && !explained.remove(s.title) {
        explained.insert(s.title);
    }
}

fn choice(ui: &mut egui::Ui, name: &str, does: &str, stripe: bool) {
    striped(ui, stripe, |ui| {
        indented(ui, egui::Label::new(name).wrap());
        indented(ui, dim(does));
    });
}

fn dim(text: &str) -> egui::Label {
    egui::Label::new(RichText::new(text).color(theme::colors().text_dim)).wrap()
}

fn indented(ui: &mut egui::Ui, label: egui::Label) {
    ui.horizontal(|ui| {
        ui.add_space(MARK + ui.spacing().item_spacing.x);
        ui.add(label);
    });
}

fn striped(ui: &mut egui::Ui, stripe: bool, add: impl FnOnce(&mut egui::Ui)) {
    let behind = ui.painter().add(egui::Shape::Noop);
    let shown = ui.vertical(add);
    let rect = shown.response.rect.expand2(egui::vec2(6.0, 2.0));
    let c = theme::colors();
    let fill = match (ui.rect_contains_pointer(rect), stripe) {
        (true, _) => c.accent.gamma_multiply(0.15),
        (false, true) => c.faint,
        (false, false) => egui::Color32::TRANSPARENT,
    };
    ui.painter()
        .set(behind, egui::Shape::rect_filled(rect, 4.0, fill));
    ui.add_space(4.0);
}

const MARK: f32 = 18.0;

fn mark(ui: &mut egui::Ui, open: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(MARK, MARK), egui::Sense::click());
    let c = theme::colors();
    let (fill, text) = match (open, r.hovered()) {
        (true, _) => (c.accent, c.panel),
        (false, true) => (c.accent.gamma_multiply(0.25), c.accent),
        (false, false) => (egui::Color32::TRANSPARENT, c.accent),
    };
    let p = ui.painter();
    p.circle(
        rect.center(),
        MARK / 2.0 - 1.0,
        fill,
        egui::Stroke::new(1.5, c.accent),
    );
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "?",
        egui::FontId::proportional(12.0),
        text,
    );
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn keys(ui: &mut egui::Ui, combos: &[Vec<&str>]) {
    let c = theme::colors();
    if combos.is_empty() {
        ui.label(RichText::new("No Key").color(c.text_dim));
    }
    for (n, combo) in combos.iter().rev().enumerate() {
        if n > 0 {
            ui.label(RichText::new(",").color(c.text_dim));
        }
        for (i, key) in combo.iter().rev().enumerate() {
            if i > 0 {
                ui.label(RichText::new("+").color(c.text_dim));
            }
            let name = match *key {
                "Left" => "←",
                "Right" => "→",
                "Up" => "↑",
                "Down" => "↓",
                "Escape" => "Esc",
                k => key_name(k),
            };
            egui::Frame::new()
                .fill(c.field)
                .stroke(egui::Stroke::new(1.0, c.line))
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(6, 1))
                .show(ui, |ui| ui.label(RichText::new(name).strong()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_alone_finds_its_shortcuts() {
        let found: Vec<&str> = SHORTCUTS
            .iter()
            .filter(|s| matches(s, "w", &Bindings::default()))
            .map(|s| s.title)
            .collect();
        assert_eq!(
            found,
            vec!["Dynamic Trim", "Image wipe", "Invert wipe", "Split screen"]
        );
    }
}
