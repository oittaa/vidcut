use crate::bridge;
use std::sync::Arc;
use vidcut_project::model::SheetId;

use crate::controls::theme;
use crate::controls::theme::dim;
use crate::controls::tiles;
use crate::panels::export::ExportUi;
use eframe::egui::{self, Rect, RichText, Sense, pos2, vec2};
use vidcut_commands::{
    ClipLabel, ClipRef, ColorCommand, GradeApply, OneOrMany, Request, SelectionSet, TimelineCommand,
};
use vidcut_project::lookup;
use vidcut_project::lookup::clip_filter;
use vidcut_project::lookup::grade_versions::remote_in_use;
use vidcut_project::model::{Clip, ClipId, ColorGroupId, Media, MediaId, Project, Timed};

pub(crate) const CLIPS_HEIGHT: f32 = 118.0;
const PICTURE: egui::Vec2 = vec2(96.0, 54.0);
const CELL_GAP: f32 = 8.0;
const COMPOUND: &str = "Compound Clip";

pub(crate) struct Strip {
    project: Arc<Project>,
    filtered: bool,
    expires: Option<u64>,
    thumbs: Vec<Thumb>,
}

impl Strip {
    pub(crate) fn is_empty(&self) -> bool {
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

use vidcut_project::lookup::grade_versions::active_version_count;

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

fn thumbs(
    p: &Project,
    sheet_id: &SheetId,
    filtered: bool,
    now: u64,
    version_label: &dyn Fn(&Project, &Clip) -> String,
) -> (Vec<Thumb>, Option<u64>) {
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

pub(crate) struct StripEnv<'a> {
    pub(crate) project: Option<Arc<Project>>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) export_page: bool,
    pub(crate) grading: bool,
    pub(crate) position: i64,
    pub(crate) selected: &'a [ClipId],
    pub(crate) group: Option<ColorGroupId>,
    pub(crate) tiles: Option<&'a dyn crate::bridge::Strips>,
    pub(crate) version_label: &'a dyn Fn(&Project, &Clip) -> String,
    pub(crate) version_menu: &'a mut dyn FnMut(&mut egui::Ui, &Project, ClipId),
    pub(crate) group_menu: &'a mut dyn FnMut(&mut egui::Ui, &Project, ClipId),
}

pub(crate) struct StripOut {
    pub(crate) send: Vec<Request>,
    pub(crate) seek: Option<i64>,
    pub(crate) mark: Option<(bool, i64)>,
    pub(crate) render_clip: Option<(i64, i64)>,
    pub(crate) takers: Vec<ClipId>,
}

impl ExportUi {
    pub(crate) fn thumbnail_timeline(
        &mut self,
        ui: &mut egui::Ui,
        env: &mut StripEnv<'_>,
    ) -> StripOut {
        let mut out = StripOut {
            send: Vec::new(),
            seek: None,
            mark: None,
            render_clip: None,
            takers: Vec::new(),
        };
        let Some(project) = env.project.clone() else {
            return out;
        };
        let filtered = !env.export_page || self.render.as_ref().is_some_and(|d| d.per_clip);
        let now = crate::now_ms();
        let strip = match self.strip.take() {
            Some(s)
                if Arc::ptr_eq(&s.project, &project)
                    && s.filtered == filtered
                    && s.expires.is_none_or(|at| now < at) =>
            {
                s
            }
            _ => {
                let (thumbs, expires) =
                    thumbs(&project, env.sheet_id, filtered, now, env.version_label);
                Strip {
                    thumbs,
                    filtered,
                    expires,
                    project,
                }
            }
        };
        let (p, list) = (&*strip.project, &strip.thumbs);
        let at = env.position;
        let current = top_at(list, at);
        let label = self.clip_label;
        let colors = theme::colors();
        let selected = env.selected;
        let mut picked = None;
        let mut action: Option<(Mark, i64, i64)> = None;
        let mut cycle = false;
        let grading = env.grading;
        let takers = |from: Option<ClipId>| targets(list, selected, current, from);
        let mut apply = None;
        let group = env.group;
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
                                && let Some(kept) = env.tiles
                                && let Some(texture) =
                                    clip_picture(kept, ui.ctx(), p, env.sheet_id, m, t)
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
                                (env.version_menu)(ui, p, t.clip);
                                ui.separator();
                            }
                            if grading && current == Some(i) {
                                (env.group_menu)(ui, p, t.clip);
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
            self.strip_focus = shown.inner_rect.contains(spot);
        }
        let pick = picked.and_then(|(i, mods)| pick(list, selected, current, at, i, mods));
        let apply = apply.map(|from| GradeApply {
            from: Some(ClipRef::Id(from)),
            clips: Some(OneOrMany::Many(
                takers(Some(from)).into_iter().map(ClipRef::Id).collect(),
            )),
            ..Default::default()
        });
        out.takers = takers(None);
        self.strip = Some(strip);
        if let Some(params) = apply {
            out.send
                .push(Request::Color(ColorCommand::GradeApply(params)));
        }
        if cycle {
            self.clip_label = match label {
                ClipLabel::Codec => ClipLabel::Name,
                ClipLabel::Name => ClipLabel::Version,
                ClipLabel::Version => ClipLabel::Codec,
            };
        }
        if let Some(p) = pick {
            out.send
                .push(Request::Timeline(TimelineCommand::SelectionSet(
                    SelectionSet {
                        thumbnails: Some(OneOrMany::Many(
                            p.clips.into_iter().map(ClipRef::Id).collect(),
                        )),
                        ..Default::default()
                    },
                )));
            out.seek = p.seek;
        }
        match action {
            Some((Mark::In, a, _)) => out.mark = Some((true, a)),
            Some((Mark::Out, _, b)) => out.mark = Some((false, b)),
            Some((Mark::Clip, a, b)) => out.render_clip = Some((a, b)),
            None => {}
        }
        out
    }

    pub(crate) fn strip_targets(
        &self,
        color_clip: Option<ClipId>,
        position: i64,
        selected: &[ClipId],
    ) -> Vec<ClipId> {
        let Some(s) = self.strip.as_ref() else {
            return color_clip.into_iter().collect();
        };
        let current = top_at(&s.thumbs, position);
        targets(&s.thumbs, selected, current, None)
    }

    pub(crate) fn strip_grades(
        &self,
        position: i64,
        selected: &[ClipId],
    ) -> Option<(ClipId, Vec<ClipId>)> {
        if !self.strip_focus {
            return None;
        }
        let list = &self.strip.as_ref()?.thumbs;
        let current = top_at(list, position)?;
        let clip = list[current].clip;
        Some((clip, targets(list, selected, Some(current), None)))
    }
}

fn clip_picture(
    kept: &dyn crate::bridge::Strips,
    ctx: &egui::Context,
    p: &Project,
    sheet_id: &SheetId,
    m: &Media,
    t: &Thumb,
) -> Option<bridge::Picture> {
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

pub(crate) fn selected_strip_clips(
    p: &Project,
    sheet_id: &SheetId,
    position: i64,
    selected: &[ClipId],
) -> Vec<ClipId> {
    let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
    let clips = clip_filter::strip(p, sheet_id, filter, crate::now_ms());
    let current = clip_filter::top_at(&clips, position);
    (clips.iter().enumerate())
        .filter(|(i, (_, c))| current == Some(*i) || selected.contains(&c.id))
        .map(|(_, (_, c))| c.id)
        .collect()
}

pub(crate) fn current_strip_clip<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    position: i64,
) -> Option<&'a Clip> {
    let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
    let clips = clip_filter::strip(p, sheet_id, filter, crate::now_ms());
    if let Some(i) = clip_filter::top_at(&clips, position) {
        return Some(clips[i].1.clip);
    }
    let all = clip_filter::strip(p, sheet_id, None, crate::now_ms());
    clip_filter::top_at(&all, position).map(|i| all[i].1.clip)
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
