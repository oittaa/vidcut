use eframe::egui::{self, CursorIcon, Rect, RichText, Sense, pos2, vec2};
use vidcut_project::lookup::tracks::track_of_clip;
use vidcut_project::model::{Clip, ClipId, Project, SheetId, Timed, TrackId, TrackKind};

use crate::controls::edit_sel::{EditSel, Ends, Held, ROLL_GRAB, Side, ends, shift_of};
use crate::panels::viewer::ViewerUi;

pub(crate) const OUT: &str = "Out (outgoing)";
pub(crate) const IN: &str = "In (incoming)";
const BAR: f32 = 30.0;

pub(crate) struct Multiview {
    pub(crate) project: Project,
    pub(crate) view: MultiviewView,
}

pub(crate) enum MultiviewView {
    Cells(TrackId, Vec<(i64, &'static str)>),
    Whole(i64),
}

pub(crate) fn two(at: i64) -> Vec<(i64, &'static str)> {
    vec![(at - 1, OUT), (at, IN)]
}

pub(crate) fn four(c: Timed<&Clip>) -> Vec<(i64, &'static str)> {
    vec![
        (c.start, "First frame"),
        (c.end() - 1, "Last frame"),
        (c.start - 1, "Before"),
        (c.end(), "After"),
    ]
}

pub(crate) fn picture_track(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Option<TrackId> {
    let id = track_of_clip(p, sheet_id, clip)?;
    p.tracks(sheet_id)
        .by_id(id)
        .filter(|t| t.kind == TrackKind::Video)
        .map(|t| t.id)
}

pub(crate) fn at_edit(track: Option<TrackId>, at: i64) -> MultiviewView {
    match track {
        Some(track) => MultiviewView::Cells(track, two(at)),
        None => MultiviewView::Whole(at),
    }
}

fn nudged(side: Side, (out, inc): Ends) -> Option<Side> {
    match (side, out.is_some(), inc.is_some()) {
        (Side::Both, true, true) => Some(Side::Both),
        (Side::Out | Side::Both, true, _) => Some(Side::Out),
        (Side::In | Side::Both, _, true) => Some(Side::In),
        _ => None,
    }
}

fn centered(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let id = ui.scope_id().with("centered");
    let width: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
    ui.horizontal_centered(|ui| {
        ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
        let start = ui.cursor().min.x;
        add(ui);
        let used = ui.cursor().min.x - start - ui.spacing().item_spacing.x;
        if (used - width).abs() > 0.5 {
            ui.data_mut(|d| d.insert_temp(id, used));
            ui.ctx().request_repaint();
        }
    });
}

pub(crate) struct TrimEditorOut {
    pub(crate) close: bool,
    pub(crate) nudge: Option<(Side, i64)>,
    pub(crate) add_transition: bool,
    pub(crate) held: Held,
}

impl ViewerUi {
    pub(crate) fn trim_editor_pictures(area: Rect) -> Rect {
        Rect::from_min_max(area.min, pos2(area.right(), area.bottom() - BAR))
    }

    pub(crate) fn trim_editor_handles(
        ui: &mut egui::Ui,
        pictures: Rect,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
    ) -> [(Side, Option<egui::Response>); 3] {
        let (out, inc) = ends(p, sheet_id, e);
        let cut = pictures.center().x;
        let zone = |rect: Rect, label: &str, cursor: CursorIcon| {
            let r = ui
                .interact(
                    rect,
                    ui.scope_id().with(("trim-picture", label)),
                    Sense::drag(),
                )
                .on_hover_cursor(cursor);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, true, label));
            r
        };
        let half = ROLL_GRAB / 2.0;
        let left = Rect::from_x_y_ranges(pictures.left()..=cut - half, pictures.y_range());
        let right = Rect::from_x_y_ranges(cut + half..=pictures.right(), pictures.y_range());
        let divide = Rect::from_x_y_ranges(cut - half..=cut + half, pictures.y_range());
        [
            (
                Side::Both,
                out.and(inc)
                    .map(|_| zone(divide, "Roll the edit", CursorIcon::ResizeColumn)),
            ),
            (
                Side::Out,
                out.map(|_| zone(left, "Trim the Out", CursorIcon::ResizeWest)),
            ),
            (
                Side::In,
                inc.map(|_| zone(right, "Trim the In", CursorIcon::ResizeEast)),
            ),
        ]
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn trim_editor_bar(
        ui: &mut egui::Ui,
        pictures: Rect,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
        anchored: (i64, i64),
        fast: i64,
        held: Held,
    ) -> TrimEditorOut {
        let (out, inc) = ends(p, sheet_id, e);
        let (out_moved, in_moved) = anchored;
        let close = Rect::from_min_size(pictures.left_top() + vec2(8.0, 8.0), vec2(24.0, 24.0));
        let r = ui
            .put(close, egui::Button::new(egui_phosphor::regular::X))
            .on_hover_text("Close Trim Editor");
        if r.clicked() {
            return TrimEditorOut {
                close: true,
                nudge: None,
                add_transition: false,
                held: None,
            };
        }
        let counts = [
            (out_moved + shift_of(held, Side::Out), "Out Frames Trimmed"),
            (in_moved + shift_of(held, Side::In), "In Frames Trimmed"),
        ];
        let side = nudged(e.side, (out, inc));
        let fast_back = format!("-{fast}");
        let fast_back_tip = format!("Nudge Trim -{fast} Frames");
        let fast_fwd = format!("+{fast}");
        let fast_fwd_tip = format!("Nudge Trim +{fast} Frames");
        let mut by = 0;
        let mut transition = false;
        ui.allocate_ui(vec2(ui.available_width(), BAR - 4.0), |ui| {
            centered(ui, |ui| {
                let count = |ui: &mut egui::Ui, (n, tip): (i64, &str)| {
                    ui.label(RichText::new(format!("{n:+}")).monospace())
                        .on_hover_text(tip);
                };
                count(ui, counts[0]);
                for (n, text, tip) in [
                    (-fast, fast_back.as_str(), fast_back_tip.as_str()),
                    (-1, "-1", "Nudge Trim -1 Frame"),
                ] {
                    let r = ui.add_enabled(side.is_some(), egui::Button::new(text));
                    if r.on_hover_text(tip).clicked() {
                        by = n;
                    }
                }
                transition = ui.button("Add Transition").clicked();
                for (n, text, tip) in [
                    (1, "+1", "Nudge Trim +1 Frame"),
                    (fast, fast_fwd.as_str(), fast_fwd_tip.as_str()),
                ] {
                    let r = ui.add_enabled(side.is_some(), egui::Button::new(text));
                    if r.on_hover_text(tip).clicked() {
                        by = n;
                    }
                }
                count(ui, counts[1]);
            });
        });
        TrimEditorOut {
            close: false,
            nudge: side.filter(|_| by != 0).map(|s| (s, by)),
            add_transition: transition,
            held,
        }
    }
}
