use crate::bridge::Picked;
use vidcut_project::model::SheetId;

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

impl super::model::Editor {
    pub(super) fn tray_clip(
        &self,
        order: &Picked<KeyHolder>,
        sheet_id: &SheetId,
        p: &Arc<Project>,
    ) -> Option<Holder> {
        active_tray_clip(order, self.clip.as_ref()).find_map(|id| Holder::of(sheet_id, p, id))
    }

    pub(super) fn tray(
        &mut self,
        order: &Picked<KeyHolder>,
        sheet_id: &SheetId,
        p: &Arc<Project>,
    ) -> Rc<Tray> {
        let kept = self.laid.as_ref().filter(|t| {
            std::ptr::eq(t.project.as_ptr(), Arc::as_ptr(p))
                && t.sheet == *sheet_id
                && t.filter == self.tray_filter
                && t.params == self.picked_params
                && t.closed == self.closed
                && t.order == *order
        });
        if let Some(kept) = kept {
            return kept.clone();
        }
        let count = |clip: &Holder| {
            let mut groups: Vec<(Group, usize)> = Vec::new();
            for lane in filter_lanes(Some(p), clip, self.tray_filter, &self.picked_params) {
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
                if !self.closed.contains(&group) {
                    at.tracks += n;
                }
            }
            clips.push(*id);
            before.push(at);
        }
        let tray = Rc::new(Tray {
            project: Arc::downgrade(p),
            sheet: *sheet_id,
            order: order.clone(),
            filter: self.tray_filter,
            params: self.picked_params.clone(),
            closed: self.closed.clone(),
            clips,
            before,
            rows,
            menu: OnceCell::new(),
        });
        self.laid = Some(tray.clone());
        tray
    }

    pub(crate) fn tray_height(
        &mut self,
        open: bool,
        project: Option<&Arc<Project>>,
        order: &Picked<KeyHolder>,
        sheet_id: &SheetId,
        spacing: &egui::style::Spacing,
    ) -> f32 {
        if !open {
            return 0.0;
        }
        let rows = if self.tray_graph {
            TRAY_ROWS
        } else {
            let rows = project.map_or(0, |p| self.tray(order, sheet_id, p).rows);
            (rows + 1).clamp(2, TRAY_ROWS)
        };
        let gap = spacing.item_spacing.y;
        rows as f32 * (TRACK_H + gap) + gap
    }
}

pub(super) struct TrayActive<'a> {
    pub(super) clip: &'a Holder,
    pub(super) lanes: &'a [Lane],
    pub(super) shift: Option<&'a Shift>,
    pub(super) boxing_clip: Option<KeyHolder>,
    pub(super) held_clip: Option<&'a KeyHolder>,
}

pub(super) fn tray_rows(
    ui: &mut egui::Ui,
    (sheet_id, p, tray): (&SheetId, &Arc<Project>, &Tray),
    active: TrayActive<'_>,
    plot: Plot,
    mut draw_name: impl FnMut(&mut egui::Ui, &Project, &Holder, Plot),
    mut draw_keys: impl FnMut(
        &mut egui::Ui,
        &Holder,
        &[Lane],
        Plot,
        &crate::controls::keyframe::Shape,
        Option<&Shift>,
    ),
) {
    let TrayActive {
        clip,
        lanes,
        shift,
        boxing_clip,
        held_clip,
    } = active;
    egui::ScrollArea::vertical()
        .id_salt("keyframe-tray")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, view| {
            let spacing = ui.spacing().clone();
            let top = |i: usize| tray.before[i].height(&spacing);
            ui.set_height((top(tray.clips.len()) - spacing.item_spacing.y).max(0.0));
            let area = ui.max_rect();
            let shown = tray.within(view.y_range(), &spacing);
            let boxed = boxing_clip
                .and_then(|id| tray.clips.iter().position(|c| *c == id))
                .filter(|i| !shown.contains(i));
            for i in shown.chain(boxed) {
                let Some(c) = Holder::of(sheet_id, p, &tray.clips[i]) else {
                    continue;
                };
                let rows = Rangef::new(area.top() + top(i), area.top() + top(i + 1));
                let place = egui::UiBuilder::new()
                    .id_salt(c.id)
                    .max_rect(Rect::from_x_y_ranges(area.x_range(), rows))
                    .layout(Layout::top_down(Align::Min));
                let ui = &mut ui.new_child(place);
                draw_name(ui, p, &c, plot);
                let frame = c.shape(p);
                if c.id == clip.id {
                    let held = held_clip == Some(&c.id);
                    let shift = shift.filter(|_| held);
                    draw_keys(ui, &c, lanes, plot, &frame, shift);
                } else {
                    let lanes = filter_lanes(Some(p), &c, tray.filter, &tray.params);
                    draw_keys(ui, &c, &lanes, plot, &frame, None);
                }
            }
        });
}
