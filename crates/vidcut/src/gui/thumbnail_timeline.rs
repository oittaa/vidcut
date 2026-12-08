use std::cell::OnceCell;
use std::sync::Arc;

use eframe::egui::{self, Rect, RichText, Sense, pos2, vec2};
use serde_json::json;
use vidcut_core::model::{Clip, Media, Project, RenderRange};
use vidcut_core::ops::clip_filter;
use vidcut_core::render::VideoPiece;
use vidcut_core::request::{ClipLabel, Page};

use super::color_groups::group_items;
use super::theme;
use super::tiles;
use super::versions::{remote_in_use, version_items, version_label};
use super::workspace::{Workspace, dim};
use crate::live::PlayerId;

pub(super) const CLIPS_HEIGHT: f32 = 118.0;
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
    clip: String,
    start: i64,
    end: i64,
    media: String,
    look: String,
    piece: OnceCell<Option<VideoPiece>>,
    timecode: String,
    name: String,
    codec: Option<String>,
    group: Option<String>,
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
            .media(&c.media)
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

fn look(p: &Project, settings: &[u8], c: &Clip, m: Option<&Media>) -> String {
    let mut bytes = settings.to_vec();
    let group = c.color_group.as_deref().and_then(|g| p.color_group(g));
    bytes.extend(serde_json::to_vec(&(c, m, group)).unwrap_or_default());
    if let Some(m) = m {
        let lut = m.input_lut_in(&p.settings);
        bytes.extend(crate::thumbcache::look(m, lut).as_bytes());
    }
    vidcut_core::fingerprint::short_digest(&bytes)
}

pub(super) fn source_timecode(p: &Project, c: &Clip, frame: i64) -> String {
    vidcut_core::ops::index::source_timecode(p, c, frame)
}

fn thumbs(p: &Project, filtered: bool, now: u64) -> (Vec<Thumb>, Option<u64>) {
    let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| filtered && !f.is_all());
    let clips = clip_filter::strip_at(p, filter, now);
    let expires = filter.and_then(|f| clip_filter::next_expiry(p, f, now));
    let settings = serde_json::to_vec(&p.settings).unwrap_or_default();
    let list = (clips.into_iter().enumerate())
        .map(|(i, (t, c))| {
            let media = p.media(&c.media);
            let timecode = source_timecode(p, c, c.source_in);
            let codec = match &c.compound {
                Some(_) => Some(COMPOUND.to_string()),
                None => (media.and_then(|m| m.info.video.as_ref())).map(|v| v.codec_display()),
            };
            Thumb {
                number: i + 1,
                track: t.id.clone(),
                clip: c.id.clone(),
                start: c.start,
                end: c.end(),
                media: c.media.clone(),
                look: look(p, &settings, c, media),
                piece: OnceCell::new(),
                timecode,
                name: p.clip_name(c).unwrap_or_default(),
                codec,
                group: c.color_group.clone(),
                version: version_label(p, c),
                remote: remote_in_use(c),
                graded: clip_filter::is_graded(c),
                versions: active_version_count(p, c),
            }
        })
        .collect();
    (list, expires)
}

impl Workspace {
    pub(super) fn thumbnail_timeline(&mut self, ui: &mut egui::Ui) {
        let Some(project) = self.project_shared() else {
            return;
        };
        let export = self.effects_page.page == vidcut_core::request::Page::Export;
        let filtered = !export || self.export.render.as_ref().is_some_and(|d| d.per_clip);
        let now = crate::when::now_ms();
        let strip = match self.export.strip.take() {
            Some(s)
                if Arc::ptr_eq(&s.project, &project)
                    && s.filtered == filtered
                    && s.expires.is_none_or(|at| now < at) =>
            {
                s
            }
            _ => {
                let (thumbs, expires) = thumbs(&project, filtered, now);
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
        let grading = self.effects_page.page == Page::Color;
        let takers = |from: &str| targets(list, selected, current, from);
        let mut apply = None;
        let group = self.current_color_group();
        let clip_mode = self.shown_level().group().is_none();
        let mut grouping = None;
        let mut versioning = None;
        let tied = (current.map(|i| &list[i])).and_then(|t| Some((t.media.as_str(), t.remote?)));
        let sharing = |t: &Thumb| tied == Some((t.media.as_str(), t.remote.unwrap_or(0)));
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
                                && let Some(m) = p.media(&t.media)
                                && let Some(texture) = self.clip_picture(ui.ctx(), p, m, t)
                            {
                                let aspect =
                                    tiles::media_aspect(m).unwrap_or(PICTURE.x / PICTURE.y);
                                let shown = Rect::from_center_size(rect.center(), fit(aspect));
                                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                                painter.image(texture, shown, uv, egui::Color32::WHITE);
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
                        if grading && picture.middle_clicked() && !takers(&t.clip).is_empty() {
                            apply = Some(t.clip.clone());
                        }
                        picture.context_menu(|ui| {
                            if grading {
                                let mut act = None;
                                version_items(ui, p, (&t.clip, clip_mode), &mut act);
                                versioning = act.map(|a| (a, t.clip.clone()));
                                ui.separator();
                            }
                            if grading && current == Some(i) {
                                let mut act = None;
                                group_items(ui, p, (&t.clip, group.as_deref()), &mut act);
                                grouping = act.map(|a| (a, t.clip.clone()));
                                ui.separator();
                            } else if grading {
                                let can = !takers(&t.clip).is_empty();
                                if ui
                                    .add_enabled(can, egui::Button::new("Apply Grade"))
                                    .clicked()
                                {
                                    apply = Some(t.clip.clone());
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
        let apply = apply.map(|from| {
            let clips = takers(&from);
            json!({ "from": from, "clips": clips })
        });
        let grouping = grouping.map(|(act, _)| (act, takers("")));
        let versioning = versioning.map(|(act, clip)| {
            let all = takers("");
            let clips = match all.contains(&clip) {
                true => all,
                false => vec![clip.clone()],
            };
            (act, (clip, clips))
        });
        self.export.strip = Some(strip);
        if let Some(params) = apply {
            self.send("grade.apply", params);
        }
        if let Some((act, clips)) = grouping {
            self.group_act(act, clips);
        }
        if let Some((act, clips)) = versioning {
            self.version_act(act, clips);
        }
        if cycle {
            self.export.clip_label = match label {
                ClipLabel::Codec => ClipLabel::Name,
                ClipLabel::Name => ClipLabel::Version,
                ClipLabel::Version => ClipLabel::Codec,
            };
        }
        if let Some(p) = pick {
            self.send("selection.set", json!({ "thumbnails": p.clips }));
            if let Some(frame) = p.seek {
                self.seek(PlayerId::Timeline, frame, false);
            }
        }
        match action {
            Some((Mark::In, a, _)) => self.mark_in_out("in", a),
            Some((Mark::Out, _, b)) => self.mark_in_out("out", b),
            Some((Mark::Clip, a, b)) => self.render_clip(a, b),
            None => {}
        }
    }

    fn clip_picture(
        &self,
        ctx: &egui::Context,
        p: &Project,
        m: &Media,
        t: &Thumb,
    ) -> Option<egui::TextureId> {
        let kept = self.tiles.as_ref()?;
        let aspect = tiles::media_aspect(m)?;
        let height = tiles::tile_height(PICTURE.y * ctx.pixels_per_point());
        let width = (height as f32 * aspect).round().max(1.0) as u32;
        let key = tiles::TileKey {
            media: format!("{}@{}", t.clip, t.look),
            frame: t.start,
            height,
        };
        kept.want(&key, || {
            let piece = t
                .piece
                .get_or_init(|| vidcut_core::render::graded_frame(p, &t.clip, t.start).ok());
            Some(kept.clip_job(p, m, piece.clone()?, &key, width))
        })
    }

    fn render_clip(&self, a: i64, b: i64) {
        let marks = json!({ "in": a, "out": b });
        if self.render_mode() == RenderRange::InOut {
            self.send("marks.set", marks);
            return;
        }
        let commands = json!([
            { "method": "marks.set", "params": marks },
            { "method": "timeline.set", "params": { "render": RenderRange::InOut } },
        ]);
        self.send("apply", json!({ "commands": commands }));
    }

    pub(super) fn strip_targets(&self) -> Vec<String> {
        let Some(s) = self.export.strip.as_ref() else {
            return self.color_clip().into_iter().collect();
        };
        let current = top_at(&s.thumbs, self.snap.timeline.position);
        targets(&s.thumbs, &self.snap.selection.thumbnails, current, "")
    }

    pub(super) fn selected_strip_clips(&self, p: &Project) -> Vec<String> {
        let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
        let clips = clip_filter::strip(p, filter);
        let current = clip_filter::top_at(&clips, self.snap.timeline.position);
        let selected = &self.snap.selection.thumbnails;
        (clips.iter().enumerate())
            .filter(|(i, (_, c))| current == Some(*i) || selected.contains(&c.id))
            .map(|(_, (_, c))| c.id.clone())
            .collect()
    }

    pub(super) fn current_strip_clip<'a>(&self, p: &'a Project) -> Option<&'a Clip> {
        let filter = (p.timeline().map(|t| &t.clip_filter)).filter(|f| !f.is_all());
        let clips = clip_filter::strip(p, filter);
        if let Some(i) = clip_filter::top_at(&clips, self.snap.timeline.position) {
            return Some(clips[i].1);
        }
        let all = clip_filter::strip(p, None);
        clip_filter::top_at(&all, self.snap.timeline.position).map(|i| all[i].1)
    }

    pub(super) fn strip_grades(&self) -> Option<(String, Vec<String>)> {
        if !self.export.strip_focus {
            return None;
        }
        let list = &self.export.strip.as_ref()?.thumbs;
        let current = top_at(list, self.snap.timeline.position)?;
        let clip = list[current].clip.clone();
        let selected = &self.snap.selection.thumbnails;
        Some((clip, targets(list, selected, Some(current), "")))
    }
}

fn targets(list: &[Thumb], selected: &[String], current: Option<usize>, from: &str) -> Vec<String> {
    (list.iter().enumerate())
        .filter(|(i, t)| current == Some(*i) || selected.contains(&t.clip))
        .filter(|(_, t)| t.clip != from)
        .map(|(_, t)| t.clip.clone())
        .collect()
}

struct Pick {
    clips: Vec<String>,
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
    selected: &[String],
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
                .map(|o| o.clip.clone())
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
                .map(|o| o.clip.clone())
                .collect();
            Pick { clips, seek: None }
        }
        _ => {
            let inside = t.start <= at && at < t.end;
            let land = if inside { at } else { t.start };
            let clips = match top_at(list, land) == Some(i) {
                true => Vec::new(),
                false => vec![t.clip.clone()],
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
    use vidcut_core::model::{GradeVersion, GradeVersions, MediaInfo, Settings};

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
        m.remote_versions = vec![
            GradeVersion {
                name: "R1".into(),
                grade: None,
                render_disabled: false,
                flat_pass: false,
            },
            GradeVersion {
                name: "R2".into(),
                grade: None,
                render_disabled: false,
                flat_pass: false,
            },
            GradeVersion {
                name: "R3".into(),
                grade: None,
                render_disabled: false,
                flat_pass: false,
            },
        ];
        p.media.push(m);
        let mut c: Clip = serde_json::from_value(json!({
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
