use eframe::egui::{self, Color32, CornerRadius, RichText};
use vidcut_project::model::{Clip, ClipFilter, ClipId, Project};

use crate::theme;
use crate::timeline::paint;
use vidcut_project::lookup;
use vidcut_project::lookup::clip_filter::MODIFIED_HOURS;

pub(crate) struct Context<'a> {
    pub(crate) project: &'a Project,
    pub(crate) selected: Vec<ClipId>,
    pub(crate) current: Option<&'a Clip>,
    pub(crate) open_bin: Option<&'a str>,
}

pub(crate) fn menu(ui: &mut egui::Ui, now: &ClipFilter, ctx: &Context<'_>) -> Option<ClipFilter> {
    let mut picked = None;
    let p = &mut picked;
    item(ui, now, ClipFilter::All, "All Clips", p);
    let sel_on = matches!(now, ClipFilter::Selected { .. });
    if ui.radio(sel_on, "Selected Clips").clicked() {
        *p = Some(ClipFilter::Selected {
            clips: ctx.selected.clone(),
        });
        ui.close();
    }
    ui.separator();
    item(ui, now, ClipFilter::Graded, "Graded Clips", p);
    item(
        ui,
        now,
        ClipFilter::Composition,
        "Clips with Composition",
        p,
    );
    item(ui, now, ClipFilter::Ungraded, "Ungraded Clips", p);
    ui.menu_button("Modified Clips", |ui| {
        for hours in MODIFIED_HOURS {
            let label = match hours {
                1 => "Last 1 Hour".to_string(),
                n => format!("Last {n} Hours"),
            };
            item(ui, now, ClipFilter::Modified { hours }, &label, p);
        }
    });
    item(ui, now, ClipFilter::Unrendered, "Unrendered Clips", p);
    ui.separator();
    let clip: Vec<_> = (lookup::CLIP_COLORS.iter())
        .map(|(name, [r, g, b])| (*name, Color32::from_rgb(*r, *g, *b)))
        .collect();
    ui.menu_button("Clip Color", |ui| {
        let none = (ClipFilter::NoClipColor, "No Clip Color");
        let of = |color| ClipFilter::ClipColor { color };
        colors(ui, now, p, (none, "Any Clip Color"), &clip, false, of);
    });
    let marker: Vec<_> = (lookup::MARKER_COLORS.iter())
        .map(|name| (*name, paint::marker_color(name)))
        .collect();
    ui.menu_button("Flagged Clips", |ui| {
        let none = (ClipFilter::NoFlag, "No Flag");
        let of = |color| ClipFilter::Flagged { color };
        colors(ui, now, p, (none, "Any Flag"), &marker, true, of);
    });
    ui.menu_button("Marked Clips", |ui| {
        let none = (ClipFilter::NoMarker, "No Marker");
        let of = |color| ClipFilter::Marked { color };
        colors(ui, now, p, (none, "Any Marker"), &marker, false, of);
    });
    absent_menu(ui, "Node Color");
    ui.separator();
    for name in ["Keywords", "People", "Stereoscopic"] {
        absent_menu(ui, name);
    }
    ui.menu_button("Grouped", |ui| {
        for g in &ctx.project.color_groups {
            item(
                ui,
                now,
                ClipFilter::Grouped {
                    group: g.id.clone(),
                },
                &g.name,
                p,
            );
        }
    });
    item(ui, now, ClipFilter::Tracked, "Tracked", p);
    absent(ui, "HDR Graded");
    item(ui, now, ClipFilter::MagicMask, "Magic Mask", p);
    absent(ui, "Noise Reduction");
    item(ui, now, ClipFilter::Effects, "Video Effects", p);
    item(ui, now, ClipFilter::OtherRate, "Different Frame Rate", p);
    ui.separator();
    item(ui, now, ClipFilter::Sizing, "Edit Sizing", p);
    item(ui, now, ClipFilter::InputSizing, "Input Sizing", p);
    let common = lookup::clip_filter::source_of(ctx.current);
    let common_on = matches!(now, ClipFilter::CommonSource { .. });
    ui.add_enabled_ui(common.is_some(), |ui| {
        if ui.radio(common_on, "Common Media Pool Source").clicked()
            && let Some(f) = common
        {
            *p = Some(f);
            ui.close();
        }
    });
    let bin_on = matches!(now, ClipFilter::Bin { .. });
    ui.add_enabled_ui(ctx.open_bin.is_some(), |ui| {
        if ui.radio(bin_on, "Clips in Bin").clicked()
            && let Some(bin) = ctx.open_bin
        {
            *p = Some(ClipFilter::Bin {
                bin: bin.to_string(),
            });
            ui.close();
        }
    });
    item(ui, now, ClipFilter::MatteNodes, "Matte Nodes", p);
    item(ui, now, ClipFilter::MattesAvailable, "Mattes Available", p);
    ui.separator();
    absent(ui, "Create Smart Filter…");
    picked
}

pub(crate) fn underline(ui: &egui::Ui, r: &egui::Response) {
    let stroke = egui::Stroke::new(2.0, theme::colors().error);
    let y = r.rect.bottom() - 1.0;
    ui.painter().hline(r.rect.x_range(), y, stroke);
}

fn item(
    ui: &mut egui::Ui,
    now: &ClipFilter,
    f: ClipFilter,
    name: &str,
    picked: &mut Option<ClipFilter>,
) {
    if ui.radio(*now == f, name).clicked() {
        *picked = Some(f);
        ui.close();
    }
}

fn absent(ui: &mut egui::Ui, name: &str) {
    ui.add_enabled(false, egui::Button::new(name));
}

fn absent_menu(ui: &mut egui::Ui, name: &str) {
    ui.add_enabled_ui(false, |ui| ui.menu_button(name, |_| {}));
}

fn colors(
    ui: &mut egui::Ui,
    now: &ClipFilter,
    picked: &mut Option<ClipFilter>,
    ((none, no), any): ((ClipFilter, &str), &str),
    list: &[(&str, Color32)],
    flag: bool,
    of: impl Fn(Option<String>) -> ClipFilter,
) {
    item(ui, now, none, no, picked);
    item(ui, now, of(None), any, picked);
    for (name, color) in list {
        let f = of(Some(name.to_string()));
        let on = *now == f;
        let clicked = ui
            .horizontal(|ui| {
                if flag {
                    let glyph = RichText::new(egui_phosphor::regular::FLAG)
                        .size(13.0)
                        .color(*color);
                    ui.label(glyph);
                } else {
                    let size = egui::vec2(12.0, 12.0);
                    let (swatch, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter()
                        .rect_filled(swatch, CornerRadius::same(2), *color);
                }
                let title = theme::color_title(name);
                ui.add(egui::Button::selectable(on, title)).clicked()
            })
            .inner;
        if clicked {
            *picked = Some(f);
            ui.close();
        }
    }
}
