use eframe::egui::{self, CursorIcon, Key, Rect, RichText, Sense, pos2, vec2};
use vidcut_commands::{Page, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{Clip, ClipId, Project, Timed, TrackId, TrackKind};

use crate::bridge;
use crate::bridge::PlayerId;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::gesture::Gesture;
use crate::panels::timeline::tools::first_clip;
use crate::panels::timeline::trim_strips::{Ends, ROLL_GRAB, ends, shift_of};
use crate::panels::timeline::{EditSel, Side, edits, track_of_clip};
use crate::panels::viewer::TwoUpMode;
use vidcut_project::model::Edge;

const OUT: &str = "Out (outgoing)";
const IN: &str = "In (incoming)";
const BAR: f32 = 30.0;

pub(super) struct Multiview {
    project: Project,
    view: View,
}

enum View {
    Cells(TrackId, Vec<(i64, &'static str)>),
    Whole(i64),
}

fn two(at: i64) -> Vec<(i64, &'static str)> {
    vec![(at - 1, OUT), (at, IN)]
}

fn four(c: Timed<&Clip>) -> Vec<(i64, &'static str)> {
    vec![
        (c.start, "First frame"),
        (c.end() - 1, "Last frame"),
        (c.start - 1, "Before"),
        (c.end(), "After"),
    ]
}

fn picture_track(p: &Project, sheet_id: &SheetId, clip: ClipId) -> Option<TrackId> {
    let id = track_of_clip(p, sheet_id, clip)?;
    p.tracks(sheet_id)
        .by_id(id)
        .filter(|t| t.kind == TrackKind::Video)
        .map(|t| t.id)
}

fn at_edit(track: Option<TrackId>, at: i64) -> View {
    match track {
        Some(track) => View::Cells(track, two(at)),
        None => View::Whole(at),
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

impl Workspace {
    pub(super) fn multiview(&mut self, shift: bool) -> Option<Multiview> {
        if self.desk.page != Page::Edit || !self.timeline.options().multiview || shift {
            return None;
        }
        let p = self.shown_project()?;
        let d = self.timeline.drag()?;
        if !matches!(
            d.drag.gesture,
            Gesture::Edits { .. }
                | Gesture::Trim { .. }
                | Gesture::Roll { .. }
                | Gesture::Slip { .. }
                | Gesture::Slide { .. }
        ) {
            return None;
        }
        let q = match (&d.drag.gesture, &d.preview.request) {
            (Gesture::Edits { .. }, _) => d
                .preview
                .moved(&p, &p.open_sheet())
                .unwrap_or_else(|| Project::clone(&p)),
            (_, Some(r)) => {
                let mut q = Project::clone(&p);
                bridge::ask()
                    .preview(&mut q, std::slice::from_ref(r))
                    .ok()?;
                q
            }
            (_, None) => Project::clone(&p),
        };
        let view = match &d.drag.gesture {
            Gesture::Trim {
                clip,
                edge,
                ripple: edits::Ripple::Across,
                ..
            } => {
                let c = q.clip(&q.open_sheet(), *clip)?;
                let at = match edge {
                    Edge::Head => c.start,
                    Edge::Tail => c.end(),
                };
                at_edit(picture_track(&q, &q.open_sheet(), *clip), at)
            }
            Gesture::Trim { clip, edge, .. } => {
                let c = q.clip(&q.open_sheet(), *clip)?;
                View::Whole(match edge {
                    Edge::Head => c.start,
                    Edge::Tail => c.end() - 1,
                })
            }
            Gesture::Roll { outgoing, .. } => at_edit(
                picture_track(&q, &q.open_sheet(), *outgoing),
                q.clip(&q.open_sheet(), *outgoing)?.end(),
            ),
            Gesture::Edits { lead, .. } => {
                let at = edits::moved(&d.preview.trims, &q, &q.open_sheet())
                    .into_iter()
                    .find(|(was, _)| was == lead)
                    .map_or(lead.at, |(_, now)| now.at);
                let picture = q
                    .tracks(&q.open_sheet())
                    .by_id(lead.track)
                    .filter(|t| t.kind == TrackKind::Video)
                    .map(|t| t.id);
                at_edit(picture, at)
            }
            Gesture::Slip { clips } => {
                let c = first_clip(&q, &q.open_sheet(), clips)?;
                View::Cells(picture_track(&q, &q.open_sheet(), c.id)?, four(c))
            }
            Gesture::Slide { clip, .. } => View::Cells(
                picture_track(&q, &q.open_sheet(), *clip)?,
                four(q.clip(&q.open_sheet(), *clip)?),
            ),
            _ => return None,
        };
        Some(Multiview { project: q, view })
    }

    pub(super) fn multiview_view(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        m: &Multiview,
    ) {
        match &m.view {
            View::Cells(track, cells) => {
                self.draw_two_up(
                    ui,
                    area,
                    &m.project,
                    sheet_id,
                    *track,
                    TwoUpMode::Multiview,
                    cells,
                );
            }
            View::Whole(at) => self.draw_whole(ui, area, &m.project, sheet_id, *at),
        }
        ui.add_space(4.0);
        self.clip_edge_hint(sheet_id, ui);
        self.transport(sheet_id, ui, PlayerId::Timeline, None);
    }

    pub(super) fn edit_trim_editor(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        area: Rect,
        e: EditSel,
    ) {
        let Some(p) = self.shown_project() else {
            return;
        };
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.timeline.set_edit(None);
            return;
        }
        let pictures = Rect::from_min_max(area.min, pos2(area.right(), area.bottom() - BAR));
        let dragged = self.strip_drawn(&p, sheet_id);
        let (drawn, at) = match &dragged {
            Some((q, at)) => (q, *at),
            None => (&*p, e.at),
        };
        self.draw_two_up(
            ui,
            pictures,
            drawn,
            sheet_id,
            e.track,
            TwoUpMode::TrimEditor,
            &[(at - 1, OUT), (at, IN)],
        );
        let (out, inc) = ends(&p, sheet_id, e);
        let (out_moved, in_moved) = self.anchored(e.track, (out, inc));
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
        let handles = [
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
        ];
        let held = self.trim_held(ui, &p, sheet_id, e, &handles);
        let close = Rect::from_min_size(pictures.left_top() + vec2(8.0, 8.0), vec2(24.0, 24.0));
        let r = ui
            .put(close, egui::Button::new(egui_phosphor::regular::X))
            .on_hover_text("Close Trim Editor");
        if r.clicked() {
            self.timeline.set_edit(None);
            return;
        }
        let counts = [
            (out_moved + shift_of(held, Side::Out), "Out Frames Trimmed"),
            (in_moved + shift_of(held, Side::In), "In Frames Trimmed"),
        ];
        let side = nudged(e.side, (out, inc));
        let fast = self.fast_nudge();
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
        if let Some(side) = side.filter(|_| by != 0) {
            self.nudge_edit(sheet_id, side, by);
        }
        if transition {
            self.send_request(Request::Edit(vidcut_commands::EditCommand::EditDissolve(
                self.dissolve_target(),
            )));
        }
        self.trim_dropped(sheet_id, e, held);
        self.transport(sheet_id, ui, PlayerId::Timeline, None);
    }
}
