use crate::bridge::Picked;
use vidcut_project::model::SheetId;

use crate::workspace::Workspace;
use eframe::egui;
use eframe::egui::Align;
use eframe::egui::Layout;
use eframe::egui::Rangef;
use eframe::egui::Rect;
use std::cell::OnceCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Weak;
use vidcut_commands::KeyframeFilter;
use vidcut_project::model::KeyHolder;
use vidcut_project::model::KeyParam;
use vidcut_project::model::Project;

use super::curves::row_pitch;
use super::lanes::{ParamMenu, filter_lanes, param_menu};
use super::model::{
    GROUP_H, Group, Holder, Lane, Plot, Shift, TRACK_H, TRAY_ROWS, active_tray_clip, group_of,
    groups_of,
};

#[derive(Clone, Copy, Default)]
struct Rows {
    heads: usize,
    tracks: usize,
}

impl Rows {
    fn height(self, spacing: &egui::style::Spacing) -> f32 {
        self.heads as f32 * row_pitch(spacing, GROUP_H)
            + self.tracks as f32 * row_pitch(spacing, TRACK_H)
    }
}

pub(super) struct Tray {
    project: Weak<Project>,
    sheet: SheetId,
    order: Picked<KeyHolder>,
    filter: KeyframeFilter,
    params: Vec<KeyParam>,
    closed: Vec<Group>,
    clips: Vec<KeyHolder>,
    before: Vec<Rows>,
    rows: usize,
    menu: OnceCell<ParamMenu>,
}

impl Tray {
    fn holders<'a>(
        &'a self,
        sheet_id: &'a SheetId,
        p: &'a Arc<Project>,
    ) -> impl Iterator<Item = Holder> + 'a {
        self.clips
            .iter()
            .filter_map(|id| Holder::of(sheet_id, p, id))
    }

    pub(super) fn menu(&self, sheet_id: &SheetId, p: &Arc<Project>) -> &ParamMenu {
        self.menu
            .get_or_init(|| param_menu(Some(p), self.holders(sheet_id, p)))
    }

    pub(super) fn groups(&self, sheet_id: &SheetId, p: &Arc<Project>) -> Vec<Group> {
        let mut out = Vec::new();
        for g in self.holders(sheet_id, p).flat_map(|c| groups_of(&c)) {
            if !out.contains(&g) {
                out.push(g);
            }
        }
        out
    }

    fn within(&self, view: Rangef, spacing: &egui::style::Spacing) -> Range<usize> {
        let top = |r: &Rows| r.height(spacing);
        let from = self.before[1..].partition_point(|r| top(r) <= view.min);
        let to = self.before[..self.clips.len()].partition_point(|r| top(r) < view.max);
        from..to.max(from)
    }
}

impl Workspace {
    pub(super) fn tray_clip(&self, sheet_id: &SheetId, p: &Arc<Project>) -> Option<Holder> {
        let order = &self.snap.selection.order;
        active_tray_clip(order, self.keys.clip.as_ref()).find_map(|id| Holder::of(sheet_id, p, id))
    }

    pub(super) fn tray(&mut self, sheet_id: &SheetId, p: &Arc<Project>) -> Rc<Tray> {
        let order = &self.snap.selection.order;
        let e = &mut self.keys;
        let kept = e.laid.as_ref().filter(|t| {
            std::ptr::eq(t.project.as_ptr(), Arc::as_ptr(p))
                && t.sheet == *sheet_id
                && t.filter == e.tray_filter
                && t.params == e.picked_params
                && t.closed == e.closed
                && t.order == *order
        });
        if let Some(kept) = kept {
            return kept.clone();
        }
        let count = |clip: &Holder| {
            let mut groups: Vec<(Group, usize)> = Vec::new();
            for lane in filter_lanes(Some(p), clip, e.tray_filter, &e.picked_params) {
                let group = group_of(lane.param);
                match groups.iter_mut().find(|(g, _)| *g == group) {
                    Some((_, n)) => *n += 1,
                    None => groups.push((group, 1)),
                }
            }
            groups
        };
        let (mut at, mut rows) = (Rows::default(), 0);
        let (mut clips, mut before) = (Vec::new(), vec![at]);
        for id in order {
            let Some(clip) = Holder::of(sheet_id, p, id) else {
                continue;
            };
            let groups = count(&clip);
            at.heads += 1 + groups.len();
            rows += 1 + groups.len();
            for (group, n) in groups {
                rows += n;
                if !e.closed.contains(&group) {
                    at.tracks += n;
                }
            }
            clips.push(id.clone());
            before.push(at);
        }
        let tray = Rc::new(Tray {
            project: Arc::downgrade(p),
            sheet: sheet_id.clone(),
            order: order.clone(),
            filter: e.tray_filter,
            params: e.picked_params.clone(),
            closed: e.closed.clone(),
            clips,
            before,
            rows,
            menu: OnceCell::new(),
        });
        e.laid = Some(tray.clone());
        tray
    }

    pub(crate) fn tray_height(
        &mut self,
        sheet_id: &SheetId,
        spacing: &egui::style::Spacing,
    ) -> f32 {
        if !self.pages.key_tray() {
            return 0.0;
        }
        let rows = if self.keys.tray_graph {
            TRAY_ROWS
        } else {
            let rows = self
                .project_shared()
                .map_or(0, |p| self.tray(sheet_id, &p).rows);
            (rows + 1).clamp(2, TRAY_ROWS)
        };
        let gap = spacing.item_spacing.y;
        rows as f32 * (TRACK_H + gap) + gap
    }

    pub(super) fn tray_rows(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        p: &Arc<Project>,
        tray: &Tray,
        active: (&Holder, &[Lane], Option<&Shift>),
        plot: Plot,
    ) {
        egui::ScrollArea::vertical()
            .id_salt("keyframe-tray")
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, view| {
                let spacing = ui.spacing().clone();
                let top = |i: usize| tray.before[i].height(&spacing);
                ui.set_height((top(tray.clips.len()) - spacing.item_spacing.y).max(0.0));
                let area = ui.max_rect();
                let shown = tray.within(view.y_range(), &spacing);
                let boxed = (self.keys.boxing.as_ref())
                    .and_then(|b| tray.clips.iter().position(|id| *id == b.clip))
                    .filter(|i| !shown.contains(i));
                for i in shown.chain(boxed) {
                    let Some(c) = Holder::of(sheet_id, p, &tray.clips[i]) else {
                        continue;
                    };
                    let rows = Rangef::new(area.top() + top(i), area.top() + top(i + 1));
                    let place = egui::UiBuilder::new()
                        .id_salt(&c.id)
                        .max_rect(Rect::from_x_y_ranges(area.x_range(), rows))
                        .layout(Layout::top_down(Align::Min));
                    let ui = &mut ui.new_child(place);
                    self.name_row(ui, p, &c, plot);
                    let (clip, lanes, shift) = active;
                    let frame = c.shape(p);
                    if c.id == clip.id {
                        let held = self.keys.clip.as_ref() == Some(&c.id);
                        let shift = shift.filter(|_| held);
                        self.key_rows(ui, &c, lanes, plot, &frame, shift);
                    } else {
                        let lanes = filter_lanes(Some(p), &c, tray.filter, &tray.params);
                        self.key_rows(ui, &c, &lanes, plot, &frame, None);
                    }
                }
            });
    }
}
