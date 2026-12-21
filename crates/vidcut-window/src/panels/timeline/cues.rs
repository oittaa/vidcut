use eframe::egui::{
    self, Align2, Color32, CornerRadius, Painter, Pos2, Rangef, Rect, RichText, Stroke, pos2, vec2,
};
use vidcut_commands::{
    AnyTrackRef, ClipRef, CueRef, EditCommand, NewTrack, OneOrMany, Request, SelectionSet,
    SubtitlesCommand, SubtitlesSet, TimelineCommand, TrackAdd, TrackSet,
};
use vidcut_project::model::{
    ClipId, Cue, CueId, Place, Project, SheetId, SubtitleTrack, SubtitleTrackId,
};
use vidcut_project::shared::SharedVec;
use vidcut_project::speakers::Speakers;
use vidcut_project::time::TimeSpec;
use vidcut_settings::looks::{Look, Styled};

use super::board::{Font, Item, Lane, Of, Spot, Stage};
use super::geometry::{Row, RowTrack, Rows, Scale, TrackRect, header_parts};
use super::gesture::Gesture;
use super::{header_button, icon, paint};
use crate::bridge;
use crate::bridge::Picked;
use crate::controls::theme;
use vidcut_project::model::Edge;
use vidcut_settings::shortcuts::Action;

const DESTINATION: f32 = 26.0;
const EDGE: f32 = 8.0;
const LEAST_TEXT: f32 = 24.0;
const FILL: Color32 = Color32::from_rgb(52, 98, 108);

#[derive(Debug, Clone, PartialEq)]
pub(super) enum CueHit {
    Body(CueId),
    Edge(CueId, Edge),
}

impl CueHit {
    pub(super) fn cue(&self) -> CueId {
        match self {
            Self::Body(id) | Self::Edge(id, _) => *id,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct CueMenu {
    pub(super) upper: bool,
    pub(super) track: SubtitleTrackId,
    pub(super) cue: Option<CueId>,
}

fn lanes(cues: &[Cue]) -> Vec<(usize, usize)> {
    let mut out = vec![(0, 1); cues.len()];
    let mut i = 0;
    while i < cues.len() {
        let mut ends: Vec<i64> = Vec::new();
        let mut reach = i64::MIN;
        let mut j = i;
        while j < cues.len() && (j == i || cues[j].start < reach) {
            let c = &cues[j];
            let lane = match ends.iter().position(|&e| e <= c.start) {
                Some(l) => {
                    ends[l] = c.end();
                    l
                }
                None => {
                    ends.push(c.end());
                    ends.len() - 1
                }
            };
            out[j].0 = lane;
            reach = reach.max(c.end());
            j += 1;
        }
        for o in &mut out[i..j] {
            o.1 = ends.len();
        }
        i = j;
    }
    out
}

pub(super) fn placed<'a>(
    t: &'a SubtitleTrack,
    scale: &Scale,
    row: Rect,
) -> impl Iterator<Item = (&'a Cue, Rect)> + 'a {
    let scale = *scale;
    let (a, b) = scale.visible(row.left(), row.right());
    lanes(&t.cues)
        .into_iter()
        .zip(&t.cues)
        .filter(move |(_, c)| c.end() >= a && c.start <= b)
        .map(move |(lane, c)| (c, in_lane(&scale, row, c, lane)))
}

fn in_lane(scale: &Scale, row: Rect, c: &Cue, (lane, count): (usize, usize)) -> Rect {
    let x0 = scale.xf(c.start);
    let x1 = scale.xf(c.end()).max(x0 + 1.0);
    let h = (row.height() + 1.0) / count as f32;
    let top = (row.top() + h * lane as f32).round();
    let bottom = if lane + 1 == count {
        row.bottom()
    } else {
        (row.top() + h * (lane + 1) as f32).round() - 1.0
    };
    Rect::from_x_y_ranges(x0..=x1, Rangef::new(top, bottom))
}

struct CuesFrom {
    cues: SharedVec<Cue>,
    shown: bool,
    picked: Picked<CueId>,
    speakers: Speakers,
    lanes: Vec<(usize, usize)>,
    longest: i64,
}

impl CuesFrom {
    fn items(&self, fill: Color32) -> Vec<Item> {
        let mut items = Vec::with_capacity(self.cues.len());
        for (c, &(at, of)) in self.cues.iter().zip(&self.lanes) {
            let (span, lane) = ((c.start, c.end()), Lane { at, of });
            items.push(Item::cue(span, lane, fill));
            let color = self.speakers.color_of(c);
            if let Some([r, g, b]) = color.as_deref().and_then(vidcut_project::subtitles::rgb) {
                items.push(Item::speaker(span, lane, Color32::from_rgb(r, g, b)));
            }
            if self.picked.contains(&c.id) {
                items.push(Item::chosen(span, lane, theme::colors().accent));
            }
        }
        items
    }

    fn within(&self, (a, b): (i64, i64)) -> impl Iterator<Item = (usize, (usize, usize))> {
        let first = (self.cues).partition_point(|c| c.start.saturating_add(self.longest) < a);
        let cues = self.cues.iter().enumerate().skip(first);
        cues.take_while(move |(_, c)| c.start <= b)
            .filter(move |(_, c)| c.end() >= a)
            .map(|(at, _)| (at, self.lanes[at]))
    }
}

pub(super) fn hit(t: &SubtitleTrack, scale: &Scale, row: Rect, pos: Pos2) -> Option<CueHit> {
    if !row.contains(pos) {
        return None;
    }
    let placed: Vec<(&Cue, Rect)> = placed(t, scale, row).collect();
    for (c, r) in placed.iter().rev() {
        if !r.y_range().contains(pos.y) || pos.x < r.left() - 2.0 || pos.x > r.right() + 2.0 {
            continue;
        }
        let edge = EDGE.min(r.width() / 3.0);
        if pos.x - r.left() <= edge {
            return Some(CueHit::Edge(c.id, Edge::Head));
        }
        if r.right() - pos.x <= edge {
            return Some(CueHit::Edge(c.id, Edge::Tail));
        }
        if r.x_range().contains(pos.x) {
            return Some(CueHit::Body(c.id));
        }
    }
    None
}

fn unlocked(p: &Project, sheet_id: &SheetId, cues: &[CueId]) -> Vec<CueId> {
    cues.iter()
        .copied()
        .filter(|&q| {
            p.find_cue(sheet_id, q)
                .is_some_and(|(t, _)| !p.subtitles(sheet_id)[t].locked)
        })
        .collect()
}

fn unlocked_clips(
    p: &Project,
    sheet_id: &SheetId,
    clips: &[ClipId],
    at: Option<i64>,
) -> Vec<ClipId> {
    clips
        .iter()
        .copied()
        .filter(|&id| {
            p.find_clip(sheet_id, id).is_some_and(|(t, c)| {
                let clip = p.tracks(sheet_id).at(t).clips.at(c);
                !p.tracks(sheet_id).at(t).locked
                    && at.is_none_or(|at| clip.start < at && at < clip.end())
            })
        })
        .collect()
}

pub(super) fn one_line(text: &str) -> String {
    vidcut_project::subtitles::plain(text)
        .lines()
        .collect::<Vec<_>>()
        .join(" / ")
}

fn hatch(painter: &Painter, rect: Rect) {
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        painter.line_segment(
            [pos2(x, rect.bottom()), pos2(x + rect.height(), rect.top())],
            Stroke::new(1.0, Color32::from_black_alpha(90)),
        );
        x += 8.0;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_track(
    painter: &Painter,
    tr: &TrackRect,
    scale: &Scale,
    t: &SubtitleTrack,
    speakers: &Speakers,
    selected: &Picked<CueId>,
    compact: bool,
    typing: &[(CueId, &str)],
    stage: &mut Stage<'_>,
) {
    let rect = tr.rect;
    painter.rect_filled(rect, CornerRadius::ZERO, theme::colors().track);
    let fill = if t.shown {
        FILL
    } else {
        let track = theme::colors().track;
        let mix = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
        Color32::from_rgb(
            mix(FILL.r(), track.r()),
            mix(FILL.g(), track.g()),
            mix(FILL.b(), track.b()),
        )
    };
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let spot = Spot {
        painter: &painter,
        tr,
        scale,
        trims: false,
        flags: 0,
    };
    let same = |was: &CuesFrom| {
        SharedVec::ptr_eq(&was.cues, &t.cues)
            && was.shown == t.shown
            && was.picked.same(selected)
            && was.speakers == *speakers
    };
    let from = stage.items(spot, Of::Cues(t.id), same, || {
        let from = CuesFrom {
            cues: t.cues.clone(),
            shown: t.shown,
            picked: selected.clone(),
            speakers: speakers.clone(),
            lanes: lanes(&t.cues),
            longest: t.cues.iter().map(|c| c.duration).max().unwrap_or(0),
        };
        let items = from.items(fill);
        (from, items)
    });
    let seen = scale.visible(rect.left(), rect.right());
    let wide = f64::from(LEAST_TEXT) / scale.ppf;
    let read = from.within(seen).filter(|_| !compact);
    let mut shown = Vec::new();
    let read = read.map(|(at, lane)| (&t.cues[at], lane));
    for (c, lane) in read.filter(|(c, _)| c.duration as f64 >= wide) {
        let r = in_lane(scale, rect, c, lane).shrink2(vec2(0.5, 0.0));
        if r.width() < LEAST_TEXT || r.height() < 10.0 {
            continue;
        }
        let text = typing
            .iter()
            .find(|(id, _)| *id == c.id)
            .map_or(c.text.as_str(), |(_, text)| *text);
        shown.push((r, text));
    }
    let seen = painter.clip_rect();
    stage.written(&painter, |pen| {
        for (r, text) in shown {
            let left = r.left().max(seen.left());
            let room = r.right() - left - 6.0;
            let font = Font::plain((r.height() - 4.0).clamp(8.0, 11.0));
            let line = (pen.texts).held(font, text, || (String::new(), one_line(text)));
            let run = pen.cut(&line, (room / 6.0).max(1.0) as usize);
            let at = pos2(left + 3.0, r.center().y);
            let at = Align2::LEFT_CENTER.anchor_size(at, run.size).min;
            pen.write(seen, run, at, Color32::WHITE);
        }
    });
    if t.locked {
        hatch(&painter, rect);
    }
}

pub(crate) struct CuesEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) snap: &'a crate::bridge::Snapshot,
    pub(crate) drawn_playhead: i64,
    pub(crate) subtitle_looks: &'a mut dyn FnMut() -> Vec<Look>,
}

#[derive(Default)]
pub(crate) struct CuesOut {
    pub(crate) send: Vec<(Vec<Request>, Option<String>)>,
    pub(crate) seek: Option<(i64, bool)>,
    pub(crate) show_timeline: bool,
    pub(crate) open_cue: Option<CueId>,
    pub(crate) split_at_playhead: bool,
    pub(crate) delete_key: bool,
    pub(crate) add_subtitle: Option<Option<SubtitleTrackId>>,
    pub(crate) export_subtitle: Option<SubtitleTrackId>,
    pub(crate) time_words: Option<SubtitleTrackId>,
    pub(crate) open_track_dialog: Option<(usize, SubtitleTrackId)>,
}

impl CuesOut {
    pub(crate) fn send_one(&mut self, req: Request) {
        self.send.push((vec![req], None));
    }

    pub(crate) fn send_many(&mut self, reqs: Vec<Request>, label: Option<String>) {
        self.send.push((reqs, label));
    }
}

pub(crate) fn send_batch_out(
    p: &Project,
    sheet_id: &SheetId,
    commands: Vec<Request>,
    out: &mut CuesOut,
) {
    let names: Vec<String> = commands
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let name = bridge::ask().label(c, p, sheet_id);
            match (i, name.chars().next()) {
                (0, _) | (_, None) => name,
                (_, Some(first)) => first.to_lowercase().chain(name.chars().skip(1)).collect(),
            }
        })
        .collect();
    let label = match names.as_slice() {
        [rest @ .., last] if !rest.is_empty() => format!("{}, and {last}", rest.join(", ")),
        _ => names.concat(),
    };
    out.send_many(commands, Some(label));
}

impl crate::panels::timeline::TimelineView {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cue_gesture(
        &mut self,
        env: &CuesEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        press: Pos2,
        upper: bool,
        additive: bool,
    ) -> (Option<Gesture>, CuesOut) {
        let mut out = CuesOut::default();
        let Some(row) = rows.at(press.y) else {
            return (None, out);
        };
        let Some(sub_id) = row.track.subtitle() else {
            return (None, out);
        };
        let Some(t) = p.subtitle_by_id(sheet_id, sub_id) else {
            return (None, out);
        };
        let under = hit(t, scale, row.rect.rect, press).filter(|_| !t.locked);
        let gesture = match under {
            Some(CueHit::Edge(cue, edge)) => {
                let Some(c) = p.cue(sheet_id, cue) else {
                    return (None, out);
                };
                Some(Gesture::CueTrim {
                    from: if edge == Edge::Head { c.start } else { c.end() },
                    cue,
                    edge,
                })
            }
            Some(CueHit::Body(id)) => {
                let mut cues = if env.snap.selection.cues.contains(&id) {
                    env.snap.selection.cues.to_vec()
                } else {
                    out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            cues: Some(OneOrMany::One(CueRef::Id(id))),
                            clips: Some(OneOrMany::Many(Vec::new())),
                            ..SelectionSet::default()
                        },
                    )));
                    vec![id]
                };
                cues.retain(|&c| p.cue(sheet_id, c).is_some());
                let (Some(start), Some(end)) = (
                    cues.iter()
                        .filter_map(|&c| p.cue(sheet_id, c))
                        .map(|c| c.start)
                        .min(),
                    cues.iter()
                        .filter_map(|&c| p.cue(sheet_id, c))
                        .map(Cue::end)
                        .max(),
                ) else {
                    return (None, out);
                };
                Some(Gesture::CueMove {
                    cues,
                    from: sub_id,
                    grab: scale.frame(press.x),
                    start,
                    len: end - start,
                })
            }
            None if upper => Some(Gesture::Scrub {
                drag_content: false,
                from: env.drawn_playhead as f64,
            }),
            None => Some(Gesture::Marquee {
                additive,
                edits: false,
            }),
        };
        (gesture, out)
    }

    pub(crate) fn cue_hover(
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        row: &Row,
        scale: &Scale,
        pos: Pos2,
    ) {
        let Some(t) = row
            .track
            .subtitle()
            .and_then(|id| p.subtitle_by_id(sheet_id, id))
            .filter(|t| !t.locked)
        else {
            return;
        };
        let Some(CueHit::Edge(id, edge)) = hit(t, scale, row.rect.rect, pos) else {
            return;
        };
        let Some(c) = p.cue(sheet_id, id) else {
            return;
        };
        let (x, side, kind) = match edge {
            Edge::Head => (scale.xf(c.start), 1.0, paint::TrimPointer::Start),
            Edge::Tail => (scale.xf(c.end()), -1.0, paint::TrimPointer::End),
        };
        let green = Color32::from_rgb(90, 220, 120);
        let ys = row.rect.rect.y_range();
        let span = |w: f32| {
            let far = x + side * w;
            Rect::from_x_y_ranges(x.min(far)..=x.max(far), ys)
        };
        ui.painter()
            .rect_filled(span(18.0), 0.0, green.gamma_multiply(0.25));
        ui.painter().rect_filled(span(4.0), 0.0, green);
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("timeline-pointer"),
        ));
        paint::trim_pointer(&painter, pos, kind);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cue_secondary(
        &mut self,
        env: &CuesEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> (bool, CuesOut) {
        let mut out = CuesOut::default();
        let Some(row) = rows.at(pos.y) else {
            return (false, out);
        };
        let Some(sub_id) = row.track.subtitle() else {
            return (false, out);
        };
        let cue = p
            .subtitle_by_id(sheet_id, sub_id)
            .and_then(|t| hit(t, scale, row.rect.rect, pos))
            .map(|h| h.cue());
        if let Some(id) = &cue {
            self.transition = None;
            self.set_edit(None);
            if !env.snap.selection.cues.contains(id) {
                out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                    SelectionSet {
                        cues: Some(OneOrMany::One(CueRef::Id(*id))),
                        clips: Some(OneOrMany::Many(Vec::new())),
                        ..SelectionSet::default()
                    },
                )));
            }
        }
        self.cue_menu = Some(CueMenu {
            upper,
            track: sub_id,
            cue,
        });
        self.clip_menu = None;
        self.transition_menu = None;
        (true, out)
    }

    pub(crate) fn has_cue_menu(&self, upper: bool) -> bool {
        self.cue_menu.as_ref().is_some_and(|m| m.upper == upper)
    }

    pub(crate) fn cue_menus(
        &mut self,
        env: &mut CuesEnv<'_>,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
    ) -> CuesOut {
        let mut out = CuesOut::default();
        let Some(m) = self.cue_menu.clone().filter(|m| m.upper == upper) else {
            return out;
        };
        if resp
            .context_menu(|ui| self.cue_menu_ui(env, ui, p, sheet_id, &m, &mut out))
            .is_none()
        {
            self.cue_menu = None;
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cue_click(
        &mut self,
        env: &CuesEnv<'_>,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        (rows, scale): (&Rows, &Scale),
        pos: Pos2,
        upper: bool,
        mods: egui::Modifiers,
    ) -> (bool, CuesOut) {
        let mut out = CuesOut::default();
        let Some(row) = rows.at(pos.y) else {
            return (false, out);
        };
        let Some(sub_id) = row.track.subtitle() else {
            return (false, out);
        };
        let under = p
            .subtitle_by_id(sheet_id, sub_id)
            .and_then(|t| hit(t, scale, row.rect.rect, pos))
            .map(|h| h.cue());
        if resp.double_clicked() || resp.triple_clicked() {
            if let Some(id) = under {
                out.open_cue = Some(id);
            }
            return (true, out);
        }
        if !resp.clicked() {
            return (false, out);
        }
        out.show_timeline = true;
        self.transition = None;
        self.set_edit(None);
        match under {
            Some(id) => Self::click_cue(env, id, mods, p, sheet_id, &mut out),
            None => {
                if !mods.command {
                    out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            clips: Some(OneOrMany::Many(Vec::new())),
                            cues: Some(OneOrMany::Many(Vec::new())),
                            ..SelectionSet::default()
                        },
                    )));
                }
                if upper {
                    out.seek = Some((scale.under(pos.x).clamp(0, p.end(sheet_id)), false));
                }
            }
        }
        (true, out)
    }

    fn click_cue(
        env: &CuesEnv<'_>,
        id: CueId,
        mods: egui::Modifiers,
        p: &Project,
        sheet_id: &SheetId,
        out: &mut CuesOut,
    ) {
        let mut sel = env.snap.selection.cues.to_vec();
        if mods.command {
            match sel.iter().position(|&c| c == id) {
                Some(i) => {
                    sel.remove(i);
                }
                None => sel.push(id),
            }
            out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    cues: Some(OneOrMany::Many(
                        sel.iter().copied().map(CueRef::Id).collect(),
                    )),
                    ..SelectionSet::default()
                },
            )));
            return;
        }
        if mods.shift
            && let Some(&last) = sel.last()
            && let (Some((ta, a)), Some((tb, b))) =
                (p.find_cue(sheet_id, last), p.find_cue(sheet_id, id))
            && ta == tb
        {
            sel = p.subtitles(sheet_id)[ta].cues[a.min(b)..=a.max(b)]
                .iter()
                .map(|c| c.id)
                .collect();
        } else {
            sel = vec![id];
        }
        out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                cues: Some(OneOrMany::Many(
                    sel.iter().copied().map(CueRef::Id).collect(),
                )),
                clips: Some(OneOrMany::Many(Vec::new())),
                ..SelectionSet::default()
            },
        )));
    }

    fn cue_menu_ui(
        &mut self,
        env: &mut CuesEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        m: &CueMenu,
        out: &mut CuesOut,
    ) {
        let at = env.snap.timeline.position;
        if let Some(id) = m.cue
            && let Some(c) = p.cue(sheet_id, id)
        {
            let cues = if env.snap.selection.cues.contains(&id) {
                env.snap.selection.cues.to_vec()
            } else {
                vec![id]
            };
            if ui.button("Edit Subtitle…").clicked() {
                out.open_cue = Some(id);
                ui.close();
            }
            ui.menu_button("Position", |ui| {
                for (place, label) in [
                    (Place::Top, "Top"),
                    (Place::Middle, "Middle"),
                    (Place::Bottom, "Bottom"),
                ] {
                    if ui.radio(c.place == place, label).clicked() {
                        let commands = unlocked(p, sheet_id, &cues)
                            .into_iter()
                            .map(|q| {
                                Request::Subtitles(SubtitlesCommand::SubtitlesSet(SubtitlesSet {
                                    place: Some(place),
                                    ..SubtitlesSet::new(CueRef::Id(q))
                                }))
                            })
                            .collect();
                        out.send_many(
                            commands,
                            Some(format!(
                                "Show {} subtitles at the {}",
                                cues.len(),
                                label.to_lowercase()
                            )),
                        );
                        ui.close();
                    }
                }
            });
            ui.separator();
            let inside = c.start < at && at < c.end();
            let bindings = &env.snap.bindings;
            if ui
                .add_enabled(
                    inside,
                    egui::Button::new(bindings.named("Split at Playhead", Action::Split)),
                )
                .clicked()
            {
                out.split_at_playhead = true;
                ui.close();
            }
            if !inside {
                crate::controls::dialog::why(ui, "the playhead isn't inside it");
            }
            let track = p.find_cue(sheet_id, id).map(|(t, _)| t);
            let joinable = cues.len() > 1
                && cues
                    .iter()
                    .all(|&q| p.find_cue(sheet_id, q).map(|(t, _)| t) == track);
            let join = ui.add_enabled(joinable, egui::Button::new("Join Subtitles"));
            if !joinable {
                crate::controls::dialog::why(ui, "select two or more on one track");
            }
            if join.clicked() {
                let cues = cues.into_iter().map(CueRef::Id).collect();
                out.send_one(Request::Subtitles(SubtitlesCommand::SubtitlesJoin {
                    cues: OneOrMany::Many(cues),
                }));
                ui.close();
            }
            if ui
                .button(bindings.named("Delete", Action::Delete))
                .clicked()
            {
                out.delete_key = true;
                ui.close();
            }
            ui.separator();
        }
        self.subtitle_track_items(env, sheet_id, ui, m.track, out);
    }

    fn subtitle_track_items(
        &mut self,
        env: &mut CuesEnv<'_>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        track: SubtitleTrackId,
        out: &mut CuesOut,
    ) {
        if ui.button("Add Subtitle").clicked() {
            out.add_subtitle = Some(Some(track));
            ui.close();
        }
        if ui.button("Export Subtitle…").clicked() {
            out.export_subtitle = Some(track);
            ui.close();
        }
        if ui.button("Re-time to Speech…").clicked() {
            self.open_retime(track);
            ui.close();
        }
        if ui.button("Synchronize Word Timings").clicked() {
            out.time_words = Some(track);
            ui.close();
        }
        let style = env
            .project
            .and_then(|p| p.subtitle_by_id(sheet_id, track))
            .map(|t| t.style.clone());
        let looks = (env.subtitle_looks)();
        ui.menu_button("Apply Look", |ui| {
            for (i, l) in looks.iter().enumerate() {
                let Styled::Subtitles(s) = &l.styled else {
                    continue;
                };
                if i > 0 && looks[i - 1].built_in && !l.built_in {
                    ui.separator();
                }
                let r = ui.selectable_label(style.as_ref() == Some(&s.style), &l.name);
                if r.clicked() {
                    if style.is_some() {
                        out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                            look: Some(l.name.clone()),
                            ..TrackSet::new(AnyTrackRef::from(track))
                        })));
                    }
                    ui.close();
                }
            }
        });
    }

    pub(crate) fn delete_selected_out(
        env: &CuesEnv<'_>,
        sheet_id: &SheetId,
        lift: bool,
        across: bool,
    ) -> CuesOut {
        let mut out = CuesOut::default();
        let Some(p) = env.project else {
            return out;
        };
        let selection = &env.snap.selection;
        let cues = unlocked(p, sheet_id, &selection.cues);
        let (cues, clips) = if selection.clips.is_empty() {
            (selection.cues.to_vec(), Vec::new())
        } else if cues.is_empty() {
            (Vec::new(), selection.clips.to_vec())
        } else {
            (cues, unlocked_clips(p, sheet_id, &selection.clips, None))
        };
        let mut commands = Vec::new();
        if !cues.is_empty() {
            commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesRemove {
                cues: OneOrMany::Many(cues.into_iter().map(CueRef::Id).collect()),
            }));
        }
        if !clips.is_empty() {
            commands.push(Request::Edit(EditCommand::EditDelete {
                clips: OneOrMany::Many(clips.into_iter().map(ClipRef::Id).collect()),
                lift,
                alone: false,
                across,
            }));
        }
        send_batch_out(p, sheet_id, commands, &mut out);
        out
    }

    pub(crate) fn split_at_playhead_out(env: &CuesEnv<'_>, sheet_id: &SheetId) -> CuesOut {
        let mut out = CuesOut::default();
        let Some(p) = env.project else {
            return out;
        };
        let at = env.snap.timeline.position;
        let selection = &env.snap.selection;
        let under = |cues: &[CueId]| -> Vec<Request> {
            cues.iter()
                .filter(|&&q| {
                    p.cue(sheet_id, q)
                        .is_some_and(|c| c.start < at && at < c.end())
                })
                .map(|&q| {
                    Request::Subtitles(SubtitlesCommand::SubtitlesSplit {
                        cue: CueRef::Id(q),
                        at: Some(TimeSpec::Frames(at)),
                    })
                })
                .collect()
        };
        let split = |clips: &[ClipId]| {
            Request::Edit(EditCommand::EditSplit {
                at: OneOrMany::One(TimeSpec::Frames(at)),
                clips: clips.iter().copied().map(ClipRef::Id).collect(),
                alone: false,
            })
        };
        let commands = if selection.cues.is_empty() {
            vec![split(&selection.clips)]
        } else if selection.clips.is_empty() {
            under(&selection.cues)
        } else {
            let cues = under(&unlocked(p, sheet_id, &selection.cues));
            let clips = unlocked_clips(p, sheet_id, &selection.clips, Some(at));
            match (cues.is_empty(), clips.is_empty()) {
                (true, _) => vec![split(&selection.clips)],
                (false, true) => cues,
                (false, false) => std::iter::once(split(&clips)).chain(cues).collect(),
            }
        };
        send_batch_out(p, sheet_id, commands, &mut out);
        out
    }

    fn track_name_field(
        &mut self,
        ui: &mut egui::Ui,
        (ti, t): (usize, &SubtitleTrack),
        field: egui::Id,
        out: &mut CuesOut,
    ) {
        let Some((_, text)) = self.track_naming.as_mut() else {
            return;
        };
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .id(field)
                .font(egui::TextStyle::Small)
                .desired_width(f32::INFINITY),
        );
        if r.has_focus() {
            return;
        }
        let text = text.trim().to_string();
        self.track_naming = None;
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && text != t.display_name(ti) {
            out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                name: Some(text),
                ..TrackSet::new(AnyTrackRef::from(t.id))
            })));
        }
    }

    fn track_name_button(
        &mut self,
        env: &mut CuesEnv<'_>,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (ti, t): (usize, &SubtitleTrack),
        field: egui::Id,
        out: &mut CuesOut,
    ) {
        let r = ui.add(
            egui::Button::selectable(false, RichText::new(t.display_name(ti)).strong().small())
                .truncate(),
        );
        if r.double_clicked() {
            self.track_naming = Some((RowTrack::Subtitle(t.id), t.display_name(ti)));
            ui.memory_mut(|m| m.request_focus(field));
        }
        r.context_menu(|ui| {
            self.subtitle_track_items(env, sheet_id, ui, t.id, out);
            if ui.button("Name and Style…").clicked() {
                out.open_track_dialog = Some((ti, t.id));
                ui.close();
            }
            if ui.button("Add Subtitle Track").clicked() {
                out.send_one(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                    NewTrack::Subtitle,
                ))));
                ui.close();
            }
            ui.separator();
            let n = t.cues.len();
            let text = if n == 0 {
                "Remove Track".to_string()
            } else {
                format!("Remove Track and Its {n} Subtitle(s)")
            };
            if ui.button(text).clicked() {
                out.send_one(Request::Timeline(TimelineCommand::TrackRemove {
                    track: AnyTrackRef::from(t.id),
                    force: true,
                }));
                ui.close();
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn subtitle_header(
        &mut self,
        env: &mut CuesEnv<'_>,
        ui: &mut egui::Ui,
        rect: Rect,
        ti: usize,
        p: &Project,
        sheet_id: &SheetId,
    ) -> CuesOut {
        let mut out = CuesOut::default();
        let (t, id) = (&p.subtitles(sheet_id)[ti], SubtitleTrack::place(ti));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(child.clip_rect()));
        child.spacing_mut().button_padding.x = 3.0;
        let parts = header_parts(rect);
        super::label_line(&child, parts.label);
        let destination = parts.name.with_max_x(parts.name.left() + DESTINATION);
        let label = format!("ST{}", id.trim_start_matches('S'));
        let r = child.put(
            destination,
            egui::Button::selectable(t.destination, RichText::new(&label).small()),
        );
        let what = format!("Destination {id}");
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, t.destination, &what)
        });
        if r.on_hover_text("Destination").clicked() {
            out.send_one(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                destination: Some(!t.destination),
                ..TrackSet::new(AnyTrackRef::from(t.id))
            })));
        }
        let mut name = child.new_child(
            egui::UiBuilder::new()
                .max_rect(parts.name.with_min_x(destination.right() + 4.0))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let field = egui::Id::unique(("subtitle-track-name", t.id));
        if self
            .track_naming
            .as_ref()
            .is_some_and(|(naming, _)| *naming == RowTrack::Subtitle(t.id))
        {
            self.track_name_field(&mut name, (ti, t), field, &mut out);
        } else {
            self.track_name_button(env, sheet_id, &mut name, (ti, t), field, &mut out);
        }
        let lock = if t.locked {
            icon::LOCKED
        } else {
            icon::UNLOCKED
        };
        let shown = if t.shown {
            icon::VIDEO_ON
        } else {
            icon::VIDEO_OFF
        };
        let buttons = [
            (
                "Lock",
                "Lock Track",
                t.locked,
                lock,
                TrackSet {
                    locked: Some(!t.locked),
                    ..TrackSet::new(AnyTrackRef::from(t.id))
                },
                parts.icons[1],
            ),
            (
                "Show",
                "Hide Track",
                !t.shown,
                shown,
                TrackSet {
                    shown: Some(!t.shown),
                    ..TrackSet::new(AnyTrackRef::from(t.id))
                },
                parts.icons[4],
            ),
        ];
        for (what, tip, lit, glyph, change, at) in buttons {
            let name = format!("{what} {id}");
            if header_button(&mut child, at, glyph, &name, lit)
                .on_hover_text(tip)
                .clicked()
            {
                out.send_one(Request::Timeline(TimelineCommand::TrackSet(change)));
            }
        }
        out
    }
}
