use crate::bridge;
use std::sync::Arc;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Rect, RichText, Sense, pos2, vec2};
use vidcut_commands::{
    ClipLabel, ClipRef, ColorCommand, GradeApply, OneOrMany, Page, Request, SelectionSet,
    TimelineCommand,
};
use vidcut_project::model::{Clip, ClipId, Media, MediaId, Project, Timed};
use vidcut_project::time::TimeSpec;

use crate::bridge::PlayerId;
use crate::color::color_groups::group_items;
use crate::color::versions::{remote_in_use, version_items, version_label};
use crate::workspace::{Workspace, dim};
use crate::{theme, tiles};
use vidcut_project::lookup;
use vidcut_project::lookup::clip_filter;

pub(crate) const CLIPS_HEIGHT: f32 = 118.0;
const PICTURE: egui::Vec2 = vec2(96.0, 54.0);
const CELL_GAP: f32 = 8.0;
const COMPOUND: &str = "Compound Clip";

pub(super) struct Strip {
    project: Arc<Project>,
    filtered: bool,
    expires: Option<u64>,
    thumbs: Vec<Thumb>,
}

impl Strip {
    pub(super) fn is_empty(&self) -> bool {
        self.thumbs.is_empty()
    }
}

struct Thumb {
    number: usize,
    track: String,
    clip: ClipId,
    start: i64,
    end: i64,
    media: Option<MediaId>,
    look: String,
    timecode: String,
    name: String,
    codec: Option<String>,
    group: Option<vidcut_project::model::ColorGroupId>,
    version: String,
    remote: Option<usize>,
    graded: bool,
    versions: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NumberOutline {
    None,
    Single,
    Double,
}

fn number_outline(graded: bool, versions: usize) -> NumberOutline {
    match (graded, versions > 1) {
        (true, true) => NumberOutline::Double,
        (true, false) => NumberOutline::Single,
        (false, _) => NumberOutline::None,
    }
}

fn active_version_count(p: &Project, c: &Clip) -> usize {
    match &c.versions {
        Some(v) if v.remote => p
            .clip_media(c)
            .map_or(1, |m| m.remote_versions.len().max(1)),
        Some(v) => v.local.len().max(1),
        None => 1,
    }
}

fn paint_rainbow_box(painter: &egui::Painter, rect: Rect) {
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let (mx, my) = (rect.center().x, rect.center().y);
    let stops = [
        (
            pos2(l, t),
            pos2(mx, t),
            egui::Color32::from_rgb(64, 210, 235),
        ),
        (
            pos2(mx, t),
            pos2(r, t),
            egui::Color32::from_rgb(120, 225, 110),
        ),
        (
            pos2(r, t),
            pos2(r, my),
            egui::Color32::from_rgb(245, 215, 75),
        ),
        (
            pos2(r, my),
            pos2(r, b),
            egui::Color32::from_rgb(245, 145, 65),
        ),
        (
            pos2(r, b),
            pos2(mx, b),
            egui::Color32::from_rgb(235, 85, 145),
        ),
        (
            pos2(mx, b),
            pos2(l, b),
            egui::Color32::from_rgb(170, 95, 235),
        ),
        (
            pos2(l, b),
            pos2(l, my),
            egui::Color32::from_rgb(95, 130, 240),
        ),
        (
            pos2(l, my),
            pos2(l, t),
            egui::Color32::from_rgb(64, 195, 235),
        ),
    ];
    for (a, b, color) in stops {
        painter.line_segment([a, b], egui::Stroke::new(1.25, color));
    }
}

fn draw_clip_number(ui: &mut egui::Ui, number: usize, outline: NumberOutline) {
    if outline == NumberOutline::None {
        ui.label(dim(number.to_string()));
        return;
    }
    let colors = theme::colors();
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(number.to_string(), font, colors.text);
    let box_size = (galley.size() + vec2(6.0, 2.0)).max(vec2(16.0, 14.0));
    let extra = if outline == NumberOutline::Double {
        vec2(2.0, 2.0)
    } else {
        vec2(0.0, 0.0)
    };
    let (slot, _) = ui.allocate_exact_size(box_size + extra, Sense::hover());
    let front = Rect::from_min_size(pos2(slot.left(), slot.top() + extra.y), box_size);
    let painter = ui.painter();
    if outline == NumberOutline::Double {
        let back = front.translate(vec2(2.0, -2.0));
        paint_rainbow_box(painter, back);
        painter.rect_filled(front, 1.0, colors.panel_dark);
    }
    paint_rainbow_box(painter, front);
    painter.galley(front.center() - galley.size() * 0.5, galley, colors.text);
}

fn look(p: &Project, settings: &[u8], c: Timed<&Clip>, m: Option<&Media>) -> String {
    let mut bytes = settings.to_vec();
    let group = c.color_group.and_then(|g| p.color_group(g));
    bytes.extend(serde_json::to_vec(&(c, m, group)).unwrap_or_default());
    if let Some(m) = m {
        let lut = m
            .input_lut_in(&p.settings)
            .map(|path| vidcut_bridge::ask().lut_stamp(path));
        bytes.extend(vidcut_project::fingerprint::picture_look(m, lut.as_deref()).as_bytes());
    }
    vidcut_project::fingerprint::short_digest(&bytes)
}

pub(crate) fn source_timecode(p: &Project, c: &Clip, frame: i64) -> String {
    lookup::index::source_timecode(p, c, frame)
}

fn thumbs(p: &Project, sheet_id: &SheetId, filtered: bool, now: u64) -> (Vec<Thumb>, Option<u64>) {
    let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| filtered && !f.is_all());
    let clips = clip_filter::strip_at(p, sheet_id, filter, now);
    let expires = filter.and_then(|f| clip_filter::next_expiry(p, sheet_id, f, now));
    let settings = serde_json::to_vec(&p.settings).unwrap_or_default();
    let list = (clips.into_iter().enumerate())
        .map(|(i, (t, c))| {
            let media = p.clip_media(&c);
            let timecode = match media {
                Some(m) if !m.is_still() => {
                    let h = c.heard();
                    let f = vidcut_project::pace::ClipPlay::of(p, &h)
                        .media_frame(0, p.clip_frames(m).max(1));
                    lookup::index::media_timecode(p, m, f)
                }
                _ => source_timecode(p, &c, c.source_at(c.start).max(0)),
            };
            let codec = match c.compound() {
                Some(_) => Some(COMPOUND.to_string()),
                None => (media.and_then(|m| m.info.video.as_ref())).map(|v| v.codec_display()),
            };
            Thumb {
                number: i + 1,
                track: t.place(),
                clip: c.id,
                start: c.start,
                end: c.end(),
                media: c.media(),
                look: look(p, &settings, c, media),
                timecode,
                name: p.clip_name(&c).unwrap_or_default(),
                codec,
                group: c.color_group,
                version: version_label(p, &c),
                remote: remote_in_use(&c),
                graded: clip_filter::is_graded(&c),
                versions: active_version_count(p, &c),
            }
        })
        .collect();
    (list, expires)
}

impl Workspace {
    pub(crate) fn thumbnail_timeline(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let Some(project) = self.project_shared() else {
            return;
        };
        let export = self.desk.page == vidcut_commands::Page::Export;
        let filtered = !export || self.export.render.as_ref().is_some_and(|d| d.per_clip);
        let now = vidcut_system::time::now_ms();
        let strip = match self.export.strip.take() {
            Some(s)
                if Arc::ptr_eq(&s.project, &project)
                    && s.filtered == filtered
                    && s.expires.is_none_or(|at| now < at) =>
            {
                s
            }
            _ => {
                let (thumbs, expires) = thumbs(&project, sheet_id, filtered, now);
                Strip {
                    thumbs,
                    filtered,
                    expires,
                    project,
                }
            }
        };
        let (p, list) = (&*strip.project, &strip.thumbs);
        let at = self.snap.timeline.position;
        let current = top_at(list, at);
        let label = self.export.clip_label;
        let colors = theme::colors();
        let selected = &self.snap.selection.thumbnails;
        let mut picked = None;
        let mut action: Option<(Mark, i64, i64)> = None;
        let mut cycle = false;
        let grading = self.desk.page == Page::Color;
        let takers = |from: Option<ClipId>| targets(list, selected, current, from);
        let mut apply = None;
        let group = self.current_color_group();
        let clip_mode = self.shown_level(sheet_id).group().is_none();
        let mut grouping = None;
        let mut versioning = None;
        let tied = (current.map(|i| &list[i])).and_then(|t| Some((t.media, t.remote?)));
        let sharing = |t: &Thumb| tied == Some((t.media, t.remote.unwrap_or(0)));
        let shared = list.iter().filter(|t| sharing(t)).count() > 1;
        let shown = egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = CELL_GAP;
                    for (i, t) in list.iter().enumerate() {
                        let cell = ui.vertical(|ui| {
                            ui.set_width(PICTURE.x);
                            ui.horizontal(|ui| {
                                draw_clip_number(
                                    ui,
                                    t.number,
                                    number_outline(t.graded, t.versions),
                                );
                                ui.add(egui::Label::new(dim(&t.timecode).small()).truncate());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| ui.label(dim(&t.track)),
                                );
                            });
                            let (rect, picture) = ui.allocate_exact_size(PICTURE, Sense::click());
                            let painter = ui.painter_at(rect);
                            painter.rect_filled(rect, 2.0, colors.panel_dark);
                            if ui.is_rect_visible(rect)
                                && let Some(m) = t.media.and_then(|id| p.media(id))
                                && let Some(texture) =
                                    self.clip_picture(ui.ctx(), p, sheet_id, m, t)
                            {
                                let aspect = m.aspect().unwrap_or(PICTURE.x / PICTURE.y);
                                let shown = Rect::from_center_size(rect.center(), fit(aspect));
                                tiles::paint(&texture, &painter, shown, egui::Color32::WHITE);
                            }
                            if selected.contains(&t.clip) {
                                let stroke = egui::Stroke::new(2.0, colors.error);
                                painter.rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
                            }
                            if current == Some(i) {
                                let inset = match selected.contains(&t.clip) {
                                    true => rect.shrink(2.0),
                                    false => rect,
                                };
                                let stroke = egui::Stroke::new(2.0, colors.accent);
                                painter.rect_stroke(inset, 2.0, stroke, egui::StrokeKind::Inside);
                            }
                            let text = match (label, &t.codec) {
                                (ClipLabel::Codec, Some(codec)) => codec.as_str(),
                                (ClipLabel::Version, _) => t.version.as_str(),
                                _ => t.name.as_str(),
                            };
                            let shade = match current == Some(i) {
                                true => colors.text,
                                false => colors.text_dim,
                            };
                            let linked = grading && group.is_some() && t.group == group;
                            let text = match linked {
                                true => format!("{}  {text}", egui_phosphor::regular::LINK),
                                false => text.to_string(),
                            };
                            let badge = grading && shared && sharing(t);
                            let label = |ui: &mut egui::Ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(&text).small().color(shade))
                                        .truncate()
                                        .sense(Sense::click()),
                                )
                            };
                            let under = match badge {
                                false => label(ui),
                                true => {
                                    let link = RichText::new(egui_phosphor::regular::LINK)
                                        .small()
                                        .color(theme::REMOTE_LINK);
                                    let right = egui::Layout::right_to_left(egui::Align::Center);
                                    let left = egui::Layout::left_to_right(egui::Align::Center);
                                    ui.horizontal(|ui| {
                                        ui.with_layout(right, |ui| {
                                            ui.label(link);
                                            ui.with_layout(left, label).inner
                                        })
                                        .inner
                                    })
                                    .inner
                                }
                            };
                            if under.double_clicked() {
                                cycle = true;
                            }
                            picture
                        });
                        let picture = cell.inner;
                        if picture.clicked() {
                            picked = Some((i, ui.input(|input| input.modifiers)));
                        }
                        if grading && picture.middle_clicked() && !takers(Some(t.clip)).is_empty() {
                            apply = Some(t.clip);
                        }
                        picture.context_menu(|ui| {
                            if grading {
                                let mut act = None;
                                version_items(ui, p, sheet_id, (t.clip, clip_mode), &mut act);
                                versioning = act.map(|a| (a, t.clip));
                                ui.separator();
                            }
                            if grading && current == Some(i) {
                                let mut act = None;
                                group_items(ui, p, sheet_id, (t.clip, group), &mut act);
                                grouping = act.map(|a| (a, t.clip));
                                ui.separator();
                            } else if grading {
                                let can = !takers(Some(t.clip)).is_empty();
                                if ui
                                    .add_enabled(can, egui::Button::new("Apply Grade"))
                                    .clicked()
                                {
                                    apply = Some(t.clip);
                                    ui.close();
                                }
                                ui.separator();
                            }
                            if ui.button("Mark In").clicked() {
                                action = Some((Mark::In, t.start, t.end));
                                ui.close();
                            }
                            if ui.button("Mark Out").clicked() {
                                action = Some((Mark::Out, t.start, t.end));
                                ui.close();
                            }
                            ui.separator();
                            if ui.button("Render This Clip").clicked() {
                                action = Some((Mark::Clip, t.start, t.end));
                                ui.close();
                            }
                        });
                    }
                });
            });
        let pressed = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()));
        if let Some(spot) = pressed.flatten() {
            self.export.strip_focus = shown.inner_rect.contains(spot);
        }
        let pick = picked.and_then(|(i, mods)| pick(list, selected, current, at, i, mods));
        let apply = apply.map(|from| GradeApply {
            from: Some(ClipRef::Id(from)),
            clips: Some(OneOrMany::Many(
                takers(Some(from)).into_iter().map(ClipRef::Id).collect(),
            )),
            ..Default::default()
        });
        let grouping = grouping.map(|(act, _)| (act, takers(None)));
        let versioning = versioning.map(|(act, clip)| {
            let all = takers(None);
            let clips = match all.contains(&clip) {
                true => all,
                false => vec![clip],
            };
            (act, (clip, clips))
        });
        self.export.strip = Some(strip);
        if let Some(params) = apply {
            self.send_request(Request::Color(ColorCommand::GradeApply(params)));
        }
        if let Some((act, clips)) = grouping {
            self.group_act(sheet_id, act, clips);
        }
        if let Some((act, clips)) = versioning {
            self.version_act(sheet_id, act, clips);
        }
        if cycle {
            self.export.clip_label = match label {
                ClipLabel::Codec => ClipLabel::Name,
                ClipLabel::Name => ClipLabel::Version,
                ClipLabel::Version => ClipLabel::Codec,
            };
        }
        if let Some(p) = pick {
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    thumbnails: Some(OneOrMany::Many(
                        p.clips.into_iter().map(ClipRef::Id).collect(),
                    )),
                    ..Default::default()
                },
            )));
            if let Some(frame) = p.seek {
                self.seek(PlayerId::Timeline, frame, false);
            }
        }
        match action {
            Some((Mark::In, a, _)) => self.mark_in_out_frame(true, a),
            Some((Mark::Out, _, b)) => self.mark_in_out_frame(false, b),
            Some((Mark::Clip, a, b)) => self.render_clip(a, b),
            None => {}
        }
    }

    fn clip_picture(
        &self,
        ctx: &egui::Context,
        p: &Project,
        sheet_id: &SheetId,
        m: &Media,
        t: &Thumb,
    ) -> Option<bridge::Picture> {
        let kept = self.desk.tiles.as_ref()?;
        let aspect = m.aspect()?;
        let height = tiles::tile_height(PICTURE.y * ctx.pixels_per_point());
        let width = (height as f32 * aspect).round().max(1.0) as u32;
        let key = bridge::TileKey {
            of: bridge::Tiled::Graded(t.clip, t.look.clone()),
            frame: t.start,
            height,
        };
        kept.want_graded(p, sheet_id, m, (t.clip, t.start), &key, width)
    }

    fn render_clip(&self, a: i64, b: i64) {
        self.set_marks_request(TimelineCommand::MarksSet {
            part: None,
            mark_in: Some(TimeSpec::Frames(a)),
            out: Some(TimeSpec::Frames(b)),
            duration: None,
        });
    }

    pub(crate) fn strip_targets(&self) -> Vec<ClipId> {
        let Some(s) = self.export.strip.as_ref() else {
            return self.color_clip().into_iter().collect();
        };
        let current = top_at(&s.thumbs, self.snap.timeline.position);
        targets(&s.thumbs, &self.snap.selection.thumbnails, current, None)
    }

    pub(crate) fn selected_strip_clips(&self, p: &Project, sheet_id: &SheetId) -> Vec<ClipId> {
        let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
        let clips = clip_filter::strip(p, sheet_id, filter, vidcut_system::time::now_ms());
        let current = clip_filter::top_at(&clips, self.snap.timeline.position);
        let selected = &self.snap.selection.thumbnails;
        (clips.iter().enumerate())
            .filter(|(i, (_, c))| current == Some(*i) || selected.contains(&c.id))
            .map(|(_, (_, c))| c.id)
            .collect()
    }

    pub(crate) fn current_strip_clip<'a>(
        &self,
        p: &'a Project,
        sheet_id: &SheetId,
    ) -> Option<&'a Clip> {
        let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
        let clips = clip_filter::strip(p, sheet_id, filter, vidcut_system::time::now_ms());
        if let Some(i) = clip_filter::top_at(&clips, self.snap.timeline.position) {
            return Some(clips[i].1.clip);
        }
        let all = clip_filter::strip(p, sheet_id, None, vidcut_system::time::now_ms());
        clip_filter::top_at(&all, self.snap.timeline.position).map(|i| all[i].1.clip)
    }

    pub(crate) fn strip_grades(&self) -> Option<(ClipId, Vec<ClipId>)> {
        if !self.export.strip_focus {
            return None;
        }
        let list = &self.export.strip.as_ref()?.thumbs;
        let current = top_at(list, self.snap.timeline.position)?;
        let clip = list[current].clip;
        let selected = &self.snap.selection.thumbnails;
        Some((clip, targets(list, selected, Some(current), None)))
    }
}

fn targets(
    list: &[Thumb],
    selected: &[ClipId],
    current: Option<usize>,
    from: Option<ClipId>,
) -> Vec<ClipId> {
    (list.iter().enumerate())
        .filter(|(i, t)| current == Some(*i) || selected.contains(&t.clip))
        .filter(|(_, t)| Some(t.clip) != from)
        .map(|(_, t)| t.clip)
        .collect()
}

struct Pick {
    clips: Vec<ClipId>,
    seek: Option<i64>,
}

fn top_at(list: &[Thumb], at: i64) -> Option<usize> {
    (list.iter().enumerate())
        .filter(|(_, t)| t.start <= at && at < t.end)
        .max_by_key(|(_, t)| t.track[1..].parse::<usize>().unwrap_or(0))
        .map(|(i, _)| i)
}

fn pick(
    list: &[Thumb],
    selected: &[ClipId],
    current: Option<usize>,
    at: i64,
    i: usize,
    mods: egui::Modifiers,
) -> Option<Pick> {
    let t = &list[i];
    let pick = match (mods.command, mods.shift) {
        (true, true) => return None,
        (true, false) => {
            let clips = (list.iter())
                .filter(|o| selected.contains(&o.clip) != (o.clip == t.clip))
                .map(|o| o.clip)
                .collect();
            Pick { clips, seek: None }
        }
        (false, true) => {
            let marked = (list.iter().enumerate())
                .filter(|(_, o)| selected.contains(&o.clip))
                .map(|(k, _)| k);
            let ends: Vec<usize> = marked.chain(current).chain([i]).collect();
            let (lo, hi) = (ends.iter().min(), ends.iter().max());
            let clips = (lo.zip(hi).map(|(a, b)| &list[*a..=*b]).unwrap_or_default())
                .iter()
                .map(|o| o.clip)
                .collect();
            Pick { clips, seek: None }
        }
        _ => {
            let inside = t.start <= at && at < t.end;
            let land = if inside { at } else { t.start };
            let clips = match top_at(list, land) == Some(i) {
                true => Vec::new(),
                false => vec![t.clip],
            };
            let seek = (!inside).then_some(t.start);
            Pick { clips, seek }
        }
    };
    Some(pick)
}

fn fit(aspect: f32) -> egui::Vec2 {
    match aspect > PICTURE.x / PICTURE.y {
        true => vec2(PICTURE.x, PICTURE.x / aspect),
        false => vec2(PICTURE.y * aspect, PICTURE.y),
    }
}

enum Mark {
    In,
    Out,
    Clip,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use vidcut_project::model::{GradeVersion, GradeVersions, MediaInfo, Settings};

    #[test]
    fn number_outline_distinguishes_ungraded_single_and_multi_version() {
        assert_eq!(number_outline(false, 1), NumberOutline::None);
        assert_eq!(number_outline(false, 3), NumberOutline::None);
        assert_eq!(number_outline(true, 1), NumberOutline::Single);
        assert_eq!(number_outline(true, 2), NumberOutline::Double);
        assert_eq!(number_outline(true, 5), NumberOutline::Double);
    }

    #[test]
    fn active_version_count_tracks_local_and_remote_lists() {
        let mut p = Project::new(Settings::default());
        let mut m: Media = serde_json::from_value(json!({
            "id": "m1",
            "path": "clip.mov",
            "name": "clip.mov",
            "size": 1,
            "mtime_ns": 0,
            "info": MediaInfo {
                format: "mov".into(),
                duration: 10.0,
                start_time: 0.0,
                video: None,
                audio: Vec::new(),
                timecode: None,
            },
        }))
        .unwrap();
        m.remote_versions = ["R1", "R2", "R3"]
            .map(|name| GradeVersion {
                name: name.into(),
                ..Default::default()
            })
            .map(|v| vidcut_project::model::Copied::new(v, p.fps()))
            .into();
        p.media.push(m);
        let mut c: vidcut_project::model::Timed = serde_json::from_value(json!({
            "id": "c1",
            "media": "m1",
            "start": 0,
            "duration": 24,
            "source_in": 0,
            "video": true,
            "enabled": true,
        }))
        .unwrap();
        assert_eq!(active_version_count(&p, &c), 1);
        c.versions = Some(GradeVersions {
            current: 1,
            remote: false,
            local: vec![
                GradeVersion {
                    name: "V1".into(),
                    grade: None,
                    render_disabled: false,
                    flat_pass: false,
                },
                GradeVersion {
                    name: "V2".into(),
                    grade: None,
                    render_disabled: false,
                    flat_pass: false,
                },
            ],
        });
        assert_eq!(active_version_count(&p, &c), 2);
        c.versions.as_mut().unwrap().remote = true;
        assert_eq!(active_version_count(&p, &c), 3);
    }
}
