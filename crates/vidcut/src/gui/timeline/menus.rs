use super::geometry::Rows;
use super::geometry::Scale;
use super::gesture::Drag;
use super::gesture::Gesture;
use super::gesture::Preview;
use crate::gui::compound::NewCompound;
use crate::gui::theme;
use crate::gui::workspace::Workspace;
use eframe::egui;
use eframe::egui::Align2;
use eframe::egui::Color32;
use eframe::egui::FontId;
use eframe::egui::Pos2;
use eframe::egui::Rect;
use eframe::egui::pos2;
use eframe::egui::vec2;
use serde_json::Value;
use serde_json::json;
use std::collections::HashSet;
use vidcut_core::model::ClipCache;
use vidcut_core::model::ElasticWave;
use vidcut_core::model::PictureTool;
use vidcut_core::model::Project;
use vidcut_core::ops;
use vidcut_core::request::Page;
use vidcut_core::shortcuts::Action;

use super::edit_points::{EditSel, Side, gap_at};
use super::geometry;
use super::{ActiveDrag, TrackRef};

impl Workspace {
    pub(super) fn gap_under(
        &self,
        p: &Project,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> Option<(TrackRef, i64, i64)> {
        let r = rows.at(pos.y)?;
        let track = TrackRef::of(&r.track)?;
        if self.effects_page.page != Page::Edit && track != TrackRef::MAIN {
            return None;
        }
        let t = p.track(&r.track).filter(|t| !t.locked)?;
        let (a, b) = gap_at(t, scale.under(pos.x))?;
        Some((track, a, b))
    }

    pub(crate) fn selected_gap(&self, p: &Project) -> Option<(TrackRef, i64, i64)> {
        let (track, a, b) = self.timeline.gap?;
        let sel = &self.snap.selection;
        let alone =
            sel.clips.is_empty() && sel.cues.is_empty() && self.timeline.lead_edit().is_none();
        let t = p.track(&track.id())?;
        (alone && !t.locked && gap_at(t, a) == Some((a, b))).then_some((track, a, b))
    }

    pub(super) fn paint_gap(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
    ) {
        let Some((track, a, b)) = self.selected_gap(p) else {
            return;
        };
        let Some(row) = rows.get(&track.id()) else {
            return;
        };
        let rect = Rect::from_x_y_ranges(scale.xf(a)..=scale.xf(b), row.rect.rect.y_range());
        match self.effects_page.page {
            Page::Edit => painter.rect_filled(rect, 0.0, Color32::from_white_alpha(40)),
            _ => painter.rect_stroke(
                rect.shrink(1.0),
                0.0,
                egui::Stroke::new(2.0, Color32::from_rgb(240, 70, 70)),
                egui::StrokeKind::Inside,
            ),
        };
    }

    pub(crate) fn delete_edit(&mut self, lift: bool, clears: bool) -> bool {
        let edits = self.timeline.selected_edits();
        if edits.is_empty() {
            return false;
        }
        let both: Vec<EditSel> = edits.into_iter().filter(|e| e.side == Side::Both).collect();
        if both.is_empty() && clears && !lift {
            self.timeline.edit = None;
            self.timeline.edits.clear();
        }
        let Some(p) = self.project_shared().filter(|_| !lift) else {
            return true;
        };
        let join = |q: &Project, e: &EditSel| {
            let t = q.track(&e.track.id())?;
            let clips = t
                .clips
                .iter()
                .filter(|c| c.end() == e.at || c.start == e.at);
            let clips: Vec<String> = clips.map(|c| c.id.clone()).collect();
            Some(json!({ "at": e.at, "clips": clips }))
        };
        let mut q = (*p).clone();
        let mut joins = Vec::new();
        for e in &both {
            let Some(params) = join(&q, e) else { continue };
            let clips: Vec<String> =
                serde_json::from_value(params["clips"].clone()).unwrap_or_default();
            if vidcut_core::ops::join(&mut q, Some(e.at), &clips).is_ok() {
                joins.push(params);
            }
        }
        if joins.is_empty() {
            joins.extend(both.last().and_then(|e| join(&p, e)));
        }
        self.send_each("edit.join", joins);
        true
    }

    pub(crate) fn delete_gap(&self, lift: bool) -> bool {
        let Some(p) = self.project() else {
            return false;
        };
        let Some((track, a, b)) = self.selected_gap(p) else {
            return false;
        };
        let edit = self.effects_page.page == Page::Edit;
        if lift || !(edit || p.settings.ripple_on) {
            return true;
        }
        match self.effects_page.page {
            Page::Edit => self.send(
                "edit.delete_range",
                json!({ "range": format!("{a}f..{b}f"), "across": true, "track": track.id() }),
            ),
            _ => self.send("edit.close_gap", json!({ "at": format!("{a}f") })),
        }
        true
    }

    pub(super) fn click_clip(&mut self, id: &str, mods: egui::Modifiers, p: &Project) {
        self.timeline.gap = None;
        let mut sel = self.snap.selection.clips.clone();
        if mods.command {
            match sel.iter().position(|c| c == id) {
                Some(i) => {
                    sel.remove(i);
                }
                None => sel.push(id.to_string()),
            }
        } else if mods.shift
            && let Some(last) = sel.last().cloned()
            && let Some((ti, _)) = p.find_clip(id)
            && let Some(t) = p.tracks.get(ti)
        {
            let ids: Vec<&str> = t.clips.iter().map(|c| c.id.as_str()).collect();
            if let (Some(a), Some(b)) = (
                ids.iter().position(|c| *c == last),
                ids.iter().position(|c| *c == id),
            ) {
                sel = ids[a.min(b)..=a.max(b)]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
            }
        } else if !sel.iter().any(|c| c == id) {
            sel = vec![id.to_string()];
        }
        self.timeline.set_edit(None);
        let params = if mods.command {
            json!({ "clips": sel })
        } else {
            json!({ "clips": sel, "cues": [] })
        };
        self.send("selection.set", params);
    }

    pub(super) fn link_action(
        &self,
        p: &Project,
        clips: &[String],
    ) -> Option<(bool, &'static str, Vec<String>)> {
        let ids = if self.linked_selection() {
            ops::linked::with_ties(p, clips)
        } else {
            clips.to_vec()
        };
        let chosen: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if chosen.len() < 2 {
            return None;
        }
        let first = ids.first()?;
        let tied = p.tied(first);
        let whole =
            tied.len() + 1 == chosen.len() && tied.iter().all(|o| chosen.contains(o.as_str()));
        Some(if whole {
            (true, "clip.unlink", ids)
        } else {
            (false, "clip.link", ids)
        })
    }

    pub(super) fn range_specs(&self) -> Vec<String> {
        self.snap
            .selection
            .ranges
            .iter()
            .map(|r| format!("{}f..{}f", r.start, r.end))
            .collect()
    }

    pub(super) fn range_menu(&mut self, ui: &mut egui::Ui) {
        let specs = self.range_specs();
        if specs.is_empty() {
            return;
        }
        let edit = self.effects_page.page == Page::Edit;
        if ui.button("Delete Ranges").clicked() {
            self.send(
                "edit.delete_ranges",
                json!({ "ranges": specs, "lift": true, "auto_select": edit }),
            );
            ui.close();
        }
        if ui.button("Ripple Delete Ranges").clicked() {
            self.send(
                "edit.delete_ranges",
                json!({ "ranges": specs, "lift": false, "across": true, "auto_select": edit }),
            );
            ui.close();
        }
        if ui.button("Copy Ranges").clicked() {
            self.send(
                "edit.copy_ranges",
                json!({ "ranges": specs, "auto_select": edit }),
            );
            ui.close();
        }
        if ui.button("Clear Ranges").clicked() {
            self.send("selection.set", json!({ "ranges": [] }));
            ui.close();
        }
    }

    pub(super) fn clip_menu(&mut self, ui: &mut egui::Ui, c: &vidcut_core::model::Clip) {
        if !self.snap.selection.ranges.is_empty() {
            self.range_menu(ui);
            ui.separator();
        }
        let clips = if self.snap.selection.clips.contains(&c.id) {
            self.snap.selection.clips.clone()
        } else {
            vec![c.id.clone()]
        };
        let sounding: Vec<String> = self
            .project()
            .map(|p| {
                vidcut_core::ops::linked::sounds(p, &clips)
                    .into_iter()
                    .filter(|id| p.clip(id).is_some_and(|x| x.audio.is_some()))
                    .collect()
            })
            .unwrap_or_default();
        let muted = self.project().and_then(|p| {
            let first = p.clip(sounding.first()?)?;
            first.audio.as_ref().map(|a| a.muted)
        });
        if c.title.is_some() && ui.button("Edit Title…").clicked() {
            self.open_title(&c.id);
            ui.close();
        }
        let subclip = self
            .project()
            .and_then(|p| p.media(&c.media))
            .is_some_and(|m| m.subclip.is_some());
        if subclip && ui.button("Edit Subclip…").clicked() {
            self.open_edit_subclip(&c.media);
            ui.close();
        }
        let bindings = self.snap.bindings.clone();
        let item = |ui: &mut egui::Ui, label: &str, method: &str, params: Value| {
            if ui.button(label).clicked() {
                self.send(method, params);
                ui.close();
            }
        };
        item(
            ui,
            &bindings.named(
                if c.enabled { "Disable" } else { "Enable" },
                Action::PictureOff,
            ),
            "clip.set",
            json!({ "clips": clips, "enabled": !c.enabled }),
        );
        if let Some(muted) = muted {
            item(
                ui,
                if muted { "Unmute" } else { "Mute" },
                "clip.set",
                json!({ "clips": sounding, "muted": !muted }),
            );
        }
        let current = self.project().and_then(|p| {
            let shown = clips
                .iter()
                .map(|id| p.clip(id).and_then(|c| p.clip_color(c)));
            theme::same_color(shown).map(str::to_string)
        });
        ui.menu_button("Clip Color", |ui| {
            if let Some(color) = theme::clip_color_menu(ui, current.as_deref()) {
                self.send("clip.set", json!({ "clips": clips, "color": color }));
                ui.close();
            }
        });
        ui.separator();
        item(
            ui,
            &bindings.named("Copy", Action::Copy),
            "edit.copy",
            json!({ "clips": clips }),
        );
        item(
            ui,
            &bindings.named("Cut", Action::Cut),
            "edit.cut",
            json!({ "clips": clips, "lift": self.effects_page.page == Page::Edit }),
        );
        let pasted = self.snap.copied_clip.is_some();
        let paste = bindings.named("Paste Attributes…", Action::PasteAttributes);
        let mut attributes = None;
        if ui.add_enabled(pasted, egui::Button::new(paste)).clicked() {
            attributes = Some(true);
            ui.close();
        }
        if ui.button("Remove Attributes…").clicked() {
            attributes = Some(false);
            ui.close();
        }
        item(
            ui,
            &bindings.named("Delete", Action::Delete),
            "edit.delete",
            json!({ "clips": clips, "lift": self.effects_page.page == Page::Edit }),
        );
        item(
            ui,
            &bindings.named("Lift", Action::Lift),
            "edit.delete",
            json!({ "clips": clips, "lift": true }),
        );
        let linkable = self
            .project()
            .filter(|_| self.effects_page.page != Page::Cut);
        let linking = linkable.and_then(|p| self.link_action(p, &clips));
        let fixes = linkable.and_then(|p| ops::linked::fixes(p, &c.id));
        if linking.is_some() || fixes.is_some() {
            ui.separator();
        }
        if let Some((mut linked, method, ids)) = linking {
            let label = bindings.named("Link Clips", Action::LinkClips);
            if ui.checkbox(&mut linked, label).clicked() {
                self.send(method, json!({ "clips": ids }));
                ui.close();
            }
        }
        if let Some(on) = fixes {
            let names = [
                ("Slip Into Place", "slip"),
                ("Move Into Place", "move"),
                ("Slip Others Into Place", "slip_others"),
                ("Move Others Into Place", "move_others"),
            ];
            for ((label, how), on) in names.into_iter().zip(on) {
                if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                    let gap = self.effects_page.page == Page::Edit;
                    self.send(
                        "edit.resync",
                        json!({ "clip": c.id, "how": how, "gap": gap }),
                    );
                    ui.close();
                }
            }
        }
        if c.compound.is_some() {
            ui.separator();
            let cut_page = self.effects_page.page == Page::Cut;
            if !cut_page {
                item(
                    ui,
                    "Open in Timeline",
                    "compound.open",
                    json!({ "clip": c.id }),
                );
            }
            let decompose = egui::Button::new("Decompose in Place");
            if ui.add_enabled(!cut_page, decompose).clicked() {
                self.send("edit.decompose", json!({ "clips": [c.id] }));
                ui.close();
            }
            self.clip_angle_menu(ui, c);
        }
        let able = (self.project()).is_some_and(|p| vidcut_core::ops::takes::able(p, c).is_ok());
        if self.effects_page.page == Page::Edit && able {
            ui.separator();
            if ui.button("Take Selector").clicked() {
                self.open_takes(c);
                ui.close();
            }
            let more = c.takes.as_ref().is_some_and(|t| t.list.len() > 1);
            if more && ui.button("Finalize Take").clicked() {
                self.send("take.finalize", json!({ "clip": c.id }));
                ui.close();
            }
        }
        match attributes {
            Some(true) => self.open_paste_attributes(clips.clone()),
            Some(false) => self.open_remove_attributes(clips.clone()),
            None => {}
        }
        ui.separator();
        let nestable = self
            .project()
            .is_some_and(|p| !vidcut_core::ops::compound::nestable(p, &clips).is_empty());
        if ui
            .add_enabled(nestable, egui::Button::new("New Compound Clip…"))
            .clicked()
        {
            let (fps, drop) = self.new_compound_rate();
            self.new_compound = Some(NewCompound::new(clips.clone(), fps, drop));
            ui.close();
        }
        if vidcut_core::ops::picture::has_picture(c) {
            ui.separator();
            let at = self.snap.player(crate::live::PlayerId::Timeline).position;
            for (label, action, tool) in [
                ("Transform", Action::Transform, PictureTool::Transform),
                ("Crop", Action::Crop, PictureTool::Crop),
                (
                    "Dynamic Zoom",
                    Action::DynamicZoom,
                    PictureTool::DynamicZoom,
                ),
            ] {
                let label = match (action, self.effects_page.page) {
                    (Action::Transform, Page::Cut) => label.to_string(),
                    _ => bindings.named(label, action),
                };
                if ui.button(label).clicked() {
                    self.send("selection.set", json!({ "clips": [c.id] }));
                    if !(c.start..c.end()).contains(&at) {
                        self.send("player.seek", json!({ "at": c.start }));
                    }
                    let shown = crate::gui::placing::Overlay::Tool(tool);
                    self.timeline.picture_grab.show(shown);
                    ui.close();
                }
            }
            for (label, tool) in [
                ("Reset Transform", "transform"),
                ("Reset Crop", "crop"),
                ("Reset Dynamic Zoom", "dynamic_zoom"),
            ] {
                if ui.button(label).clicked() {
                    self.send("picture.clear", json!({ "clips": clips, "tool": tool }));
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui
            .button(bindings.named("Change Clip Duration…", Action::ChangeDuration))
            .clicked()
        {
            self.timeline.duration_dialog = Some(String::new());
            ui.close();
        }
        let change_speed = bindings.named("Change Speed…", Action::ChangeSpeed);
        if c.generator.is_some() && !c.takes_speed() {
            ui.add_enabled(false, egui::Button::new(change_speed));
            ui.add_enabled(false, egui::Button::new("Add Speed Point"));
        } else if c.takes_speed() && ui.button(change_speed).clicked() {
            self.open_speed_dialog();
            ui.close();
        }
        if crate::gui::keyframe_editor::takes_speed(self.project(), c) {
            let play = self.snap.timeline.position;
            let why = crate::gui::keyframe_editor::add_speed_key_why(&[c], play);
            let r = ui.add_enabled(why.is_none(), egui::Button::new("Add Speed Point"));
            let r = match why {
                Some(why) => r.on_disabled_hover_text(why),
                None => r,
            };
            if r.clicked() {
                self.send(
                    "keyframes.add",
                    json!({ "clips": [c.id], "param": "speed", "at": play }),
                );
                ui.close();
            }
        }
        if self.effects_page.page == Page::Audio && c.takes_speed() && !sounding.is_empty() {
            self.elastic_menu(ui, &sounding);
        }
        if let Some(first) = sounding.first() {
            let heard = self
                .project()
                .and_then(|p| crate::gui::isolation::heard(p, first))
                .flatten();
            let on = crate::gui::isolation::Isolate::Clips(sounding.clone());
            let label = bindings.named("Voice Isolation", Action::VoiceIsolation);
            if self.isolation_controls(ui, on, heard, &label) {
                ui.close();
            }
            ui.menu_button("Audio Operations", |ui| {
                if ui.button("Ripple Delete Silence…").clicked() {
                    self.open_silence(clips.clone());
                    ui.close();
                }
                if ui.button("Normalize Audio Levels…").clicked() {
                    self.open_normalize(sounding.clone());
                    ui.close();
                }
                ui.separator();
                for (label, action, fade) in [
                    ("Fade In to Playhead", Action::FadeInToPlayhead, "in"),
                    ("Fade Out to Playhead", Action::FadeOutToPlayhead, "out"),
                ] {
                    if ui.button(bindings.named(label, action)).clicked() {
                        self.send(
                            "clip.fade_to_playhead",
                            json!({ "clips": sounding, "fade": fade }),
                        );
                        ui.close();
                    }
                }
                if ui.button("Batch Fades…").clicked() {
                    self.open_batch_fades(sounding.clone());
                    ui.close();
                }
            });
        }
        if c.video && ui.button("Detect Scene Cuts").clicked() {
            self.send("edit.detect_scene_cuts", json!({ "clips": clips }));
            ui.close();
        }
        let media: Vec<String> = self.project().map_or(Vec::new(), |p| {
            clips
                .iter()
                .filter_map(|id| p.clip(id))
                .map(|c| c.media.clone())
                .collect()
        });
        self.alpha_mode_menu(ui, &media);
        self.render_cache_menu(ui, &clips);
        self.cached_effects_menu(ui, c);
        self.audio_channel_menu(ui, c);
    }

    pub(super) fn elastic_menu(&mut self, ui: &mut egui::Ui, sounding: &[String]) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(first) = sounding.first() else {
            return;
        };
        let waves: Vec<ElasticWave> = sounding
            .iter()
            .filter_map(|id| p.clip(id)?.audio.as_ref().map(|a| a.elastic_wave))
            .collect();
        let current = waves
            .first()
            .copied()
            .filter(|w| waves.iter().all(|x| x == w));
        let shown = self
            .elastic_clip(&p)
            .is_some_and(|v| sounding.iter().any(|id| id == v));
        let keyed = sounding
            .iter()
            .filter_map(|id| p.clip(id))
            .any(|c| !geometry::elastic_keys(c).is_empty());
        let key = self
            .timeline
            .elastic_key
            .clone()
            .filter(|(clip, _)| sounding.contains(clip));
        ui.separator();
        ui.menu_button("Elastic Wave", |ui| {
            for w in ElasticWave::ALL {
                if ui.selectable_label(current == Some(w), w.title()).clicked() {
                    if current != Some(w) {
                        self.send("clip.set", json!({ "clips": sounding, "elastic_wave": w }));
                    }
                    if !w.is_off() {
                        self.view_elastic(&p, Some(first));
                    } else if shown {
                        self.timeline.elastic_view = None;
                    }
                    ui.close();
                }
            }
            if current.is_none_or(|w| w.is_off()) {
                return;
            }
            ui.separator();
            if ui.selectable_label(shown, "Elastic View").clicked() {
                self.view_elastic(&p, (!shown).then_some(first.as_str()));
                ui.close();
            }
            if ui
                .add_enabled(keyed, egui::Button::new("Clear Timing Points"))
                .clicked()
            {
                self.timeline.clear_timing = Some(sounding.to_vec());
                ui.close();
            }
            if ui
                .add_enabled(key.is_some(), egui::Button::new("Remove Speed Keyframe"))
                .clicked()
                && let Some((clip, at)) = &key
            {
                self.send(
                    "keyframes.remove",
                    json!({ "clips": [clip], "param": "speed", "at": [at] }),
                );
                ui.close();
            }
        });
    }

    pub(super) fn render_cache_menu(&mut self, ui: &mut egui::Ui, clips: &[String]) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let pictured: Vec<&vidcut_core::model::Clip> = clips
            .iter()
            .filter_map(|id| p.clip(id))
            .filter(|c| c.video && !c.media.is_empty())
            .collect();
        let Some(first) = pictured.first() else {
            return;
        };
        let current = pictured
            .iter()
            .all(|c| c.render_cache == first.render_cache)
            .then_some(first.render_cache);
        let ids: Vec<&str> = pictured.iter().map(|c| c.id.as_str()).collect();
        ui.separator();
        ui.menu_button("Render Cache", |ui| {
            for v in [ClipCache::Auto, ClipCache::On, ClipCache::Off] {
                if ui.selectable_label(current == Some(v), v.title()).clicked() {
                    if current != Some(v) {
                        self.send("clip.set", json!({ "clips": ids, "render_cache": v }));
                    }
                    ui.close();
                }
            }
        });
    }

    pub(super) fn cached_effects_menu(&mut self, ui: &mut egui::Ui, c: &vidcut_core::model::Clip) {
        let effects = c.picture.as_ref().map_or(&[][..], |x| &x.effects);
        if effects.is_empty() {
            return;
        }
        ui.menu_button("Render Cache Effects", |ui| {
            for (i, e) in effects.iter().enumerate() {
                let mut on = e.render_cache;
                if ui.checkbox(&mut on, e.kind().name()).changed() {
                    self.send(
                        "effects.set",
                        json!({ "clip": c.id, "effect": i, "render_cache": on }),
                    );
                    ui.close();
                }
            }
        });
    }

    pub(super) fn drag_tooltip(&self, ui: &egui::Ui, pv: &Preview) {
        let Some(pos) = ui.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let (text, pos) = if let Some(g) = &pv.gains {
            (
                format!("{:+.1} dB", g.shown),
                pos2(pos.x, g.y.unwrap_or(pos.y)),
            )
        } else if let Some((delta, duration)) = pv.delta {
            let text = match duration {
                Some(d) => format!("{delta:+}  ({})", self.src_tc(d)),
                None => format!("{delta:+}"),
            };
            (text, pos)
        } else if pv.request.is_some()
            && let Some(note) = &pv.note
        {
            (note.clone(), pos)
        } else {
            return;
        };
        let text = if pv.blocked {
            format!("{text}  ⏱ keep dragging to overwrite")
        } else {
            text
        };
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("timeline-drag-tip"),
        ));
        let galley = painter.layout_no_wrap(text, FontId::monospace(11.0), Color32::WHITE);
        let at = pos + vec2(14.0, -24.0);
        painter.rect_filled(
            Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
            3.0,
            Color32::from_black_alpha(200),
        );
        painter.galley(at, galley, Color32::WHITE);
    }

    pub(crate) fn start_bin_drag(&mut self, path: &str, press: Pos2) {
        if path.is_empty() {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Bin {
                    path: path.to_string(),
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_media_drag(
        &mut self,
        (media, range): (&str, (i64, i64)),
        rest: Vec<(String, (i64, i64))>,
        grab: usize,
        press: Pos2,
    ) {
        self.start_media_stream_drag((media, range), rest, grab, None, press);
    }

    pub(crate) fn start_media_stream_drag(
        &mut self,
        (media, range): (&str, (i64, i64)),
        rest: Vec<(String, (i64, i64))>,
        grab: usize,
        audio_stream: Option<u32>,
        press: Pos2,
    ) {
        if range.1 <= range.0 {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Media {
                    media: media.to_string(),
                    range,
                    video_only: audio_stream.is_none() && self.video_only,
                    audio_only: audio_stream.is_some() || self.audio_only,
                    audio_stream,
                    rest,
                    grab,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_compound_drag(
        &mut self,
        (compound, nested): (&str, bool),
        name: &str,
        len: i64,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Compound {
                    compound: compound.to_string(),
                    name: name.to_string(),
                    len,
                    nested,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_subtitle_drag(&mut self, media: &str, press: Pos2) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(m) = p.media(media) else { return };
        let read = std::fs::read(&m.path)
            .map_err(|e| e.to_string())
            .and_then(|b| vidcut_core::subtitles::parse(&b, &m.path).map_err(|e| e.message));
        let read = match read {
            Ok((read, ..)) => read,
            Err(e) => {
                self.say(format!("{}: {e}", m.name));
                return;
            }
        };
        let first = read
            .cues
            .iter()
            .map(|c| c.start)
            .fold(f64::INFINITY, f64::min);
        let fps = p.fps().as_f64();
        let frame = |t: f64| ((t - first) * fps).round() as i64;
        let cues: Vec<(i64, i64)> = read
            .cues
            .iter()
            .map(|c| (frame(c.start), frame(c.end).max(frame(c.start) + 1)))
            .collect();
        if cues.is_empty() {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Subtitles {
                    media: media.to_string(),
                    cues,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_title_drag(
        &mut self,
        p: &Project,
        template: crate::gui::title_browser::Template,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Title {
                    template: Box::new(template),
                    len: vidcut_core::ops::titles::default_length(p),
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_generator_drag(
        &mut self,
        (kind, settings, label): (
            vidcut_core::model::GeneratorKind,
            vidcut_core::request::GeneratorSettings,
            String,
        ),
        len: i64,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(
                Gesture::Generator {
                    kind,
                    settings,
                    label,
                    len,
                },
                press,
            ),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_adjustment_drag(&mut self, len: i64, press: Pos2) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Adjustment { len }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_transition_drag(
        &mut self,
        (kind, label): (vidcut_core::model::PictureTransition, &'static str),
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Transition { kind, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_audio_transition_drag(
        &mut self,
        (kind, label): (vidcut_core::model::AudioTransition, &'static str),
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::AudioTransition { kind, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_effect_drag(
        &mut self,
        (kind, label): (vidcut_core::model::EffectType, &'static str),
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Effect { kind, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_audio_plugin_drag(
        &mut self,
        format: vidcut_core::model::PluginFormat,
        id: String,
        label: String,
        press: Pos2,
    ) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::AudioPlugin { format, id, label }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn start_look_drag(&mut self, name: String, press: Pos2) {
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag {
            drag: Drag::new(Gesture::Look { name }, press),
            upper: false,
            preview: Preview::default(),
        });
    }

    pub(crate) fn media_drag_overlay(&self, ctx: &egui::Context) {
        if let Some(text) = self.bin_drag_label()
            && let Some(pos) = ctx.input(|i| i.pointer.latest_pos())
        {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("bin-drag"),
            ));
            let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
            let at = pos + vec2(12.0, 10.0);
            painter.rect_filled(
                Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
                3.0,
                theme::colors().clip,
            );
            painter.galley(at, galley, Color32::WHITE);
            return;
        }
        let Some(d) = &self.timeline.drag else { return };
        let (name, range) = match &d.drag.gesture {
            Gesture::Media { media, range, .. } => (
                self.project()
                    .and_then(|p| p.media(media))
                    .map_or(media.clone(), |m| m.name.clone()),
                Some(*range),
            ),
            Gesture::Subtitles { media, cues } => (
                self.project()
                    .and_then(|p| p.media(media))
                    .map_or(media.clone(), |m| m.name.clone()),
                Some((0, cues.iter().map(|c| c.1).max().unwrap_or(0))),
            ),
            Gesture::Compound { name, len, .. } => (name.clone(), Some((0, *len))),
            Gesture::Title { template, len } => (template.label.clone(), Some((0, *len))),
            Gesture::Generator { label, len, .. } => (label.clone(), Some((0, *len))),
            Gesture::Adjustment { len } => (
                vidcut_core::model::Clip::ADJUSTMENT_CLIP.to_string(),
                Some((0, *len)),
            ),
            Gesture::Transition { label, kind } => (
                (*label).to_string(),
                Some((
                    0,
                    self.project()
                        .map_or(0, |p| vidcut_core::ops::default_transition_length(p, kind)),
                )),
            ),
            Gesture::AudioTransition { label, .. } => (
                (*label).to_string(),
                Some((
                    0,
                    self.project()
                        .map_or(0, vidcut_core::ops::default_audio_transition_length),
                )),
            ),
            Gesture::Effect { label, .. } => ((*label).to_string(), None),
            Gesture::AudioPlugin { label, .. } => (label.clone(), None),
            Gesture::Look { name } => (name.clone(), None),
            _ => return,
        };
        let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("media-drag"),
        ));
        let name = crate::gui::pool::elide(&name, 30);
        let length = |n: i64| match &d.drag.gesture {
            Gesture::Media { media, .. } => self
                .project()
                .and_then(|p| Some(p.clip_timecode(p.media(media)?, n)))
                .unwrap_or_else(|| self.src_tc(n)),
            _ => self.src_tc(n),
        };
        let text = match range {
            Some((a, b)) => format!("{name}  {}", length(b - a)),
            None => name,
        };
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
        let at = pos + vec2(12.0, 10.0);
        painter.rect_filled(
            Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
            3.0,
            theme::colors().clip,
        );
        painter.galley(at, galley, Color32::WHITE);
        let extra_y = if d.preview.request.is_none()
            && let Some(note) = &d.preview.note
        {
            painter.text(
                at + vec2(0.0, 20.0),
                Align2::LEFT_TOP,
                note,
                FontId::proportional(10.0),
                theme::colors().accent,
            );
            14.0
        } else {
            0.0
        };
        if d.preview.request.is_none() && self.overlay_item(pos, &d.drag.gesture).is_none() {
            painter.text(
                at + vec2(0.0, 20.0 + extra_y),
                Align2::LEFT_TOP,
                match (&d.drag.gesture, range) {
                    (Gesture::Look { .. }, _) => "drop on a subtitle track header",
                    (_, Some(_)) => "drop on the timeline",
                    (_, None) => "drop on a clip",
                },
                FontId::proportional(10.0),
                theme::colors().text_dim,
            );
        }
    }
}
