use eframe::egui::{self, Align2, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use egui_phosphor::regular::{ARROWS_LEFT_RIGHT, TRASH, X};
use vidcut_commands::{ClipRef, EditCommand, Page, Request};
use vidcut_project::model::{Clip, ClipId, Project, SheetId, TakeSource, Takes};
use vidcut_project::time::TimeSpec;

use super::Layout;
use crate::controls::theme;
use vidcut_project::lookup;

const ROW: f32 = 22.0;
const BAR: f32 = 24.0;
const BUTTON: f32 = 20.0;
const LEAST: f32 = 160.0;

#[derive(Debug, Clone)]
pub(super) struct TakePanel {
    pub(super) clip: ClipId,
    pub(super) picked: Option<usize>,
    pub(super) rect: Rect,
    pub(super) slipping: Option<(usize, f32)>,
    pub(super) seen: bool,
}

fn label(p: &Project, s: &TakeSource) -> String {
    match s.compound {
        Some(k) => p
            .played(k)
            .map_or_else(|| k.to_string(), |k| k.name().to_string()),
        None => match s.media {
            Some(id) => p
                .media(id)
                .map_or_else(|| id.to_string(), |m| m.name.clone()),
            None => String::new(),
        },
    }
}

fn stacked(current: usize, n: usize) -> Vec<usize> {
    std::iter::once(current)
        .chain((1..=n).filter(|&i| i != current))
        .collect()
}

fn sources(c: &Clip, takes: &Takes) -> Vec<TakeSource> {
    (takes.list.iter().enumerate())
        .map(|(i, t)| match (i + 1 == takes.current, &t.source) {
            (false, Some(s)) => s.clone(),
            _ => TakeSource::of(c, takes.frames(c)),
        })
        .collect()
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_takes(&mut self, c: &Clip) -> Option<Request> {
        let req = c
            .takes
            .is_none()
            .then_some(Request::Edit(EditCommand::TakeCreate {
                clip: ClipRef::Id(c.id),
            }));
        self.takes = Some(TakePanel {
            clip: c.id,
            picked: None,
            rect: Rect::NOTHING,
            slipping: None,
            seen: c.takes.is_some(),
        });
        req
    }

    pub(crate) fn close_takes(&mut self, p: &Project, sheet_id: &SheetId) -> Option<Request> {
        let panel = self.takes.take()?;
        let current = (p.clip(sheet_id, panel.clip))
            .and_then(|c| c.clip.takes.as_ref())
            .map(|t| t.current);
        if let (Some(n), Some(picked)) = (current, panel.picked)
            && n != picked
        {
            return Some(Request::Edit(EditCommand::TakeSelect {
                clip: ClipRef::Id(panel.clip),
                take: picked,
            }));
        }
        None
    }

    pub(crate) fn take_clip_menu(
        &mut self,
        page: Page,
        project: Option<&Project>,
        selected_clips: &[ClipId],
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
    ) -> Option<Request> {
        let edit = page == Page::Edit;
        let one = match selected_clips {
            &[id] => project.and_then(|p| p.clip(sheet_id, id).map(|c| c.clip.clone())),
            _ => None,
        };
        let one = one.filter(|_| edit);
        let able = (one.as_ref())
            .is_some_and(|c| project.is_some_and(|p| lookup::takes::able(p, sheet_id, c).is_ok()));
        if ui
            .add_enabled(able, egui::Button::new("Take Selector"))
            .clicked()
            && let Some(c) = &one
        {
            ui.close();
            return self.open_takes(c);
        }
        let selector = (one.as_ref())
            .and_then(|c| c.takes.as_ref())
            .is_some_and(|t| t.list.len() > 1);
        if ui
            .add_enabled(selector, egui::Button::new("Finalize Take"))
            .clicked()
            && let Some(c) = &one
        {
            ui.close();
            return Some(Request::Edit(EditCommand::TakeFinalize {
                clip: ClipRef::Id(c.id),
            }));
        }
        None
    }

    pub(crate) fn take_panel(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        layout: &Layout,
    ) -> Vec<Request> {
        let Some(mut panel) = self.takes.take() else {
            return Vec::new();
        };
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let clip = p.clip(sheet_id, panel.clip);
        let Some(c) = clip.filter(|c| c.takes.is_some()) else {
            if clip.is_some() && !panel.seen && !escape {
                self.takes = Some(panel);
            }
            return Vec::new();
        };
        panel.seen = true;
        let Some(row) = (p.find_clip(sheet_id, c.id))
            .and_then(|(ti, _)| layout.lower.get_track(p.tracks(sheet_id).at(ti).id))
        else {
            self.takes = Some(panel);
            if escape {
                return self.close_takes(p, sheet_id).into_iter().collect();
            }
            return Vec::new();
        };
        let takes = c.takes.as_ref().expect("a take selector");
        let all = sources(&c, takes);
        let n = all.len();
        panel.picked = panel.picked.filter(|&i| (1..=n).contains(&i));
        let picked = panel.picked.unwrap_or(takes.current);
        let scale = &layout.lower_scale;
        let widest = all.iter().map(|s| s.duration).max().unwrap_or(c.duration);
        let left = scale.xf(c.start);
        let right = scale.xf(c.start + widest).max(left + LEAST);
        let height = BAR + ROW * n as f32;
        let above = row.rect.rect.top() - height;
        let top = match above < layout.lower.area.top() {
            true => row.rect.rect.bottom(),
            false => above,
        };
        let rect = Rect::from_min_size(pos2(left, top), vec2(right - left, height));
        panel.rect = rect;
        let mut close = escape;
        let mut sent = Vec::new();
        let id = egui::Id::unique("take-selector");
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                let colors = theme::colors();
                ui.set_min_size(rect.size());
                let painter = ui.painter().clone();
                painter.rect_filled(rect, 3.0, colors.panel_dark);
                painter.rect_stroke(rect, 3.0, Stroke::new(1.0, colors.line), StrokeKind::Inside);
                let button =
                    |x: f32| Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(BUTTON, BUTTON));
                let shut = ui.put(button(rect.left() + 2.0), egui::Button::new(X).frame(false));
                if shut.on_hover_text("Close").clicked() {
                    close = true;
                }
                let trash = button(rect.right() - BUTTON - 2.0);
                let ripple = trash.translate(vec2(-BUTTON - 4.0, 0.0));
                let rippled = ui.put(
                    ripple,
                    egui::Button::selectable(takes.ripple, ARROWS_LEFT_RIGHT),
                );
                if rippled.on_hover_text("Ripple Take").clicked() {
                    sent.push(Request::Edit(EditCommand::TakeRipple {
                        clip: ClipRef::Id(c.id),
                        on: !takes.ripple,
                    }));
                }
                let removable = takes.list.len() > 1;
                let deleted = ui
                    .add_enabled_ui(removable, |ui| {
                        ui.put(trash, egui::Button::new(TRASH).frame(false))
                    })
                    .inner;
                if deleted.on_hover_text("Delete Take").clicked() {
                    sent.push(Request::Edit(EditCommand::TakeRemove {
                        clip: ClipRef::Id(c.id),
                        take: picked,
                    }));
                    panel.picked = None;
                }
                for (k, i) in stacked(takes.current, n).into_iter().enumerate() {
                    let y = rect.bottom() - ROW * (k as f32 + 1.0);
                    let s = &all[i - 1];
                    let shift = match panel.slipping {
                        Some((j, dx)) if j == i => dx,
                        _ => 0.0,
                    };
                    let end = scale.xf(c.start + s.duration).max(left + 4.0);
                    let bar = Rect::from_min_max(
                        pos2(left + shift, y + 1.0),
                        pos2(end + shift, y + ROW - 1.0),
                    );
                    let lane =
                        Rect::from_min_max(pos2(rect.left(), y), pos2(rect.right(), y + ROW));
                    let resp = ui.interact(lane, id.with(i), Sense::click_and_drag());
                    let fill = match c.video {
                        true => colors.clip,
                        false => colors.audio,
                    };
                    painter.rect_filled(bar, 2.0, fill);
                    if i == picked {
                        painter.rect_stroke(
                            bar,
                            2.0,
                            Stroke::new(2.0, colors.accent),
                            StrokeKind::Inside,
                        );
                    }
                    let star = match i == takes.current {
                        true => "\u{2605} ",
                        false => "",
                    };
                    painter.with_clip_rect(bar).text(
                        bar.left_center() + vec2(4.0, 0.0),
                        Align2::LEFT_CENTER,
                        format!("{star}{}", label(p, s)),
                        FontId::proportional(12.0),
                        colors.text,
                    );
                    if resp.clicked() {
                        panel.picked = Some(i);
                    }
                    if resp.drag_started() {
                        panel.slipping = Some((i, 0.0));
                    }
                    if resp.dragged()
                        && let Some((j, dx)) = panel.slipping.as_mut()
                        && *j == i
                    {
                        *dx += resp.drag_delta().x;
                    }
                    if resp.drag_stopped()
                        && let Some((j, dx)) = panel.slipping.take()
                    {
                        let frames = (scale.frame(left + dx) - scale.frame(left)).round() as i64;
                        if frames != 0 {
                            sent.push(Request::Edit(EditCommand::TakeSlip {
                                clip: ClipRef::Id(c.id),
                                take: Some(j),
                                by: TimeSpec::Frames(-frames),
                            }));
                        }
                    }
                }
            });
        self.takes = Some(panel);
        if close && let Some(req) = self.close_takes(p, sheet_id) {
            sent.push(req);
        }
        sent
    }
}

impl crate::panels::timeline::TimelineView {
    pub(super) fn take_drop(&mut self, pos: egui::Pos2) -> Option<ClipId> {
        let panel = self.takes.as_mut()?;
        if !panel.rect.contains(pos) {
            return None;
        }
        panel.picked = None;
        Some(panel.clip)
    }
}
