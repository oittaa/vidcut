use eframe::egui;
use egui_phosphor::regular::CHECK;
use serde_json::json;
use vidcut_core::model::{Clip, GradeVersion, Project, VersionKind};
use vidcut_core::ops::grade_versions::fresh_name;
use vidcut_core::ops::group_versions;

use super::dialog;
use super::workspace::Workspace;

struct Naming {
    group: Option<String>,
    clips: Vec<String>,
    kind: VersionKind,
    version: Option<usize>,
    text: String,
    focus: bool,
    first_mark_only: bool,
}

#[derive(Default)]
pub(super) struct Versions {
    naming: Option<Naming>,
}

pub(super) enum VersionAct {
    Create(VersionKind),
    Load(VersionKind, usize),
    Rename(VersionKind, usize),
    Delete(VersionKind, usize),
    Flag(VersionKind, usize, &'static str, bool),
    ToLocal(usize),
    DeleteAll(Option<VersionKind>),
    DeleteUnused,
    Use(VersionKind),
    Copy(VersionKind),
}

struct Listed<'a> {
    local: Vec<GradeVersion>,
    remote: &'a [GradeVersion],
    current: usize,
    on_remote: bool,
    pooled: bool,
}

fn listed<'a>(p: &'a Project, c: &Clip) -> Listed<'a> {
    let media = p.media(&c.media);
    let remote = media.map_or(&[][..], |m| m.remote_versions.as_slice());
    let pooled = media.is_some();
    match &c.versions {
        Some(v) => Listed {
            local: v.local.clone(),
            remote,
            current: v.current,
            on_remote: v.remote,
            pooled,
        },
        None => Listed {
            local: vec![GradeVersion::default()],
            remote,
            current: 1,
            on_remote: false,
            pooled,
        },
    }
}

impl Listed<'_> {
    fn of(&self, kind: VersionKind) -> &[GradeVersion] {
        match kind {
            VersionKind::Local => &self.local,
            VersionKind::Remote => self.remote,
        }
    }

    fn uses(&self, kind: VersionKind, n: usize) -> bool {
        self.on_remote == (kind == VersionKind::Remote) && self.current == n
    }

    fn kind(&self) -> VersionKind {
        match self.on_remote {
            true => VersionKind::Remote,
            false => VersionKind::Local,
        }
    }
}

pub(super) fn version_label(p: &Project, c: &Clip) -> String {
    let l = listed(p, c);
    let shown = (l.of(l.kind()).get(l.current - 1))
        .map_or_else(|| format!("Version {}", l.current), |v| v.shown(l.current));
    match l.on_remote {
        true => format!("{shown} (R)"),
        false => shown,
    }
}

pub(super) fn remote_in_use(c: &Clip) -> Option<usize> {
    c.versions.as_ref().filter(|v| v.remote).map(|v| v.current)
}

fn item(ui: &mut egui::Ui, on: bool, text: &str, a: VersionAct, act: &mut Option<VersionAct>) {
    if ui.add_enabled(on, egui::Button::new(text)).clicked() {
        *act = Some(a);
        ui.close();
    }
}

fn kind_items(ui: &mut egui::Ui, l: &Listed, kind: VersionKind, act: &mut Option<VersionAct>) {
    let list = l.of(kind);
    let title = match kind {
        VersionKind::Local => "Local Versions",
        VersionKind::Remote => "Remote Versions",
    };
    let kept = usize::from(l.kind() == kind);
    ui.menu_button(title, |ui| {
        item(
            ui,
            true,
            "Create New Version",
            VersionAct::Create(kind),
            act,
        );
        let all = VersionAct::DeleteAll(Some(kind));
        item(ui, list.len() > kept, "Delete All Versions", all, act);
    });
    for (i, v) in list.iter().enumerate() {
        let n = i + 1;
        let used = l.uses(kind, n);
        let mark = if used { CHECK } else { "   " };
        ui.menu_button(format!("{mark}  {}", v.shown(n)), |ui| {
            item(ui, true, "Load", VersionAct::Load(kind, n), act);
            item(ui, true, "Rename", VersionAct::Rename(kind, n), act);
            item(ui, !used, "Delete", VersionAct::Delete(kind, n), act);
            let shown = v.render_disabled && !v.flat_pass;
            for (key, text, on, ticked) in [
                (
                    "render_disabled",
                    "Render Disabled",
                    v.render_disabled,
                    shown,
                ),
                ("flat_pass", "Enable Flat Pass", v.flat_pass, v.flat_pass),
            ] {
                let mark = if ticked { CHECK } else { "   " };
                let flag = VersionAct::Flag(kind, n, key, !on);
                item(ui, true, &format!("{mark}  {text}"), flag, act);
            }
            if kind == VersionKind::Remote {
                item(ui, true, "Copy to Local", VersionAct::ToLocal(n), act);
            }
        });
    }
}

pub(super) fn version_items(
    ui: &mut egui::Ui,
    p: &Project,
    (clip, clip_mode): (&str, bool),
    act: &mut Option<VersionAct>,
) {
    let Some(c) = p.clip(clip) else {
        return;
    };
    let l = listed(p, c);
    if clip_mode {
        kind_items(ui, &l, VersionKind::Local, act);
        if l.pooled {
            kind_items(ui, &l, VersionKind::Remote, act);
        }
        ui.separator();
        let more = l.local.len() + l.remote.len() > 1;
        let all = VersionAct::DeleteAll(None);
        item(ui, more, "Delete All Versions", all, act);
    }
    let unused = l.of(l.kind()).len() > 1;
    let tidy = VersionAct::DeleteUnused;
    item(ui, unused, "Delete Unused Versions", tidy, act);
    ui.separator();
    let (local, remote) = (VersionKind::Local, VersionKind::Remote);
    let to_local = VersionAct::Copy(local);
    item(ui, true, "Copy Remote Grades to Local", to_local, act);
    let to_remote = VersionAct::Copy(remote);
    item(ui, true, "Copy Local Grades to Remote", to_remote, act);
    item(ui, true, "Use Local Grades", VersionAct::Use(local), act);
    item(ui, true, "Use Remote Grades", VersionAct::Use(remote), act);
}

impl Workspace {
    pub(super) fn version_act(&mut self, act: VersionAct, (clip, clips): (String, Vec<String>)) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(c) = p.clip(&clip) else {
            return;
        };
        let l = listed(&p, c);
        let naming = |kind: VersionKind, version: Option<usize>, text: String| Naming {
            group: None,
            clips: clips.clone(),
            kind,
            version,
            text,
            focus: true,
            first_mark_only: false,
        };
        match act {
            VersionAct::Create(kind) => {
                let text = fresh_name(l.of(kind));
                self.versions.naming = Some(naming(kind, None, text));
            }
            VersionAct::Rename(kind, n) => {
                let text = (l.of(kind).get(n - 1))
                    .map(|v| v.shown(n))
                    .unwrap_or_default();
                self.versions.naming = Some(naming(kind, Some(n), text));
            }
            VersionAct::Load(kind, n) => self.send(
                "grade.version.load",
                json!({ "clips": clips, "version": n, "kind": kind }),
            ),
            VersionAct::Delete(kind, n) => self.send(
                "grade.version.remove",
                json!({ "clips": clips, "version": n, "kind": kind }),
            ),
            VersionAct::Flag(kind, n, key, on) => {
                let mut params = json!({ "clips": clips, "version": n, "kind": kind });
                params[key] = json!(on);
                self.send("grade.version.set", params);
            }
            VersionAct::ToLocal(n) => self.send(
                "grade.version.to_local",
                json!({ "clips": clips, "version": n }),
            ),
            VersionAct::DeleteAll(Some(kind)) => self.send(
                "grade.version.remove",
                json!({ "clips": clips, "kind": kind }),
            ),
            VersionAct::DeleteAll(None) => {
                self.send("grade.version.remove", json!({ "clips": clips }));
            }
            VersionAct::DeleteUnused => {
                self.send("grade.version.remove_unused", json!({ "clips": clips }));
            }
            VersionAct::Use(kind) => self.send("grade.version.use", json!({ "kind": kind })),
            VersionAct::Copy(to) => self.send("grade.version.copy", json!({ "to": to })),
        }
    }

    pub(super) fn name_group_version(&mut self, group: String, version: Option<usize>) {
        let Some(g) = self.project().and_then(|p| p.color_group(&group)) else {
            return;
        };
        let v = group_versions::listed(g);
        let text = match version {
            Some(n) => (v.list.get(n - 1)).map_or_else(String::new, |x| x.name.clone()),
            None => group_versions::fresh_name(&v.list),
        };
        self.versions.naming = Some(Naming {
            group: Some(group),
            clips: Vec::new(),
            kind: VersionKind::Local,
            version,
            text,
            focus: true,
            first_mark_only: false,
        });
    }

    pub(super) fn version_name_window(&mut self, ctx: &egui::Context) {
        let names = (self.project())
            .map(|p| p.settings.version_names.clone())
            .unwrap_or_default();
        let Some(n) = &mut self.versions.naming else {
            return;
        };
        let (mut open, mut ok) = (true, false);
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let title = match (&n.group, n.version) {
            (Some(_), _) => "Group Version Name",
            (None, Some(_)) => "Version Name",
            (None, None) => "New Version",
        };
        dialog::window(ctx, title, &mut open, |ui| {
            let mut enter = false;
            dialog::form(ui, "version-name-form", |ui| {
                dialog::row(ui, "Name", |ui| {
                    let output = egui::TextEdit::singleline(&mut n.text)
                        .desired_width(260.0)
                        .show(ui);
                    let edit = output.response;
                    if n.focus {
                        edit.request_focus();
                        let mut state = output.state;
                        let all = egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(n.text.chars().count()),
                        );
                        state.cursor.set_char_range(Some(all));
                        state.store(ui.ctx(), edit.id);
                        n.focus = false;
                    }
                    enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
                if !names.is_empty() {
                    dialog::row(ui, "Preset", |ui| {
                        egui::ComboBox::from_id_salt("version-name-preset")
                            .selected_text("Choose")
                            .show_ui(ui, |ui| {
                                for name in &names {
                                    if ui.selectable_label(n.text == *name, name).clicked() {
                                        n.text.clone_from(name);
                                    }
                                }
                            });
                    });
                }
                if n.version.is_none() && n.group.is_none() {
                    dialog::row(ui, "Options", |ui| {
                        dialog::switch(ui, |ui| {
                            let only = &mut n.first_mark_only;
                            ui.selectable_value(only, false, "Copy All Marks");
                            ui.selectable_value(only, true, "Copy First Mark Only");
                        });
                    });
                }
            });
            let named = !n.text.trim().is_empty();
            dialog::footer(ui, |ui| {
                ok = dialog::main_button(ui, "OK", named) || (enter && named);
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if !(ok || cancel || !open) {
            return;
        }
        let Some(n) = self.versions.naming.take() else {
            return;
        };
        if !ok {
            return;
        }
        let name = n.text.trim();
        if let Some(group) = n.group {
            match n.version {
                Some(version) => self.send(
                    "color_group.version.rename",
                    json!({ "group": group, "version": version, "name": name }),
                ),
                None => self.send(
                    "color_group.version.add",
                    json!({ "group": group, "name": name }),
                ),
            }
            return;
        }
        match n.version {
            Some(version) => self.send(
                "grade.version.rename",
                json!({ "clips": n.clips, "version": version, "name": name, "kind": n.kind }),
            ),
            None => self.send(
                "grade.version.add",
                json!({
                    "clips": n.clips,
                    "name": name,
                    "kind": n.kind,
                    "first_mark_only": n.first_mark_only,
                }),
            ),
        }
    }

    pub(super) fn grade_version_menu(&mut self, ui: &mut egui::Ui) {
        use vidcut_core::shortcuts::Action;
        for (action, text) in [
            (Action::GradeVersionPrevious, "Previous Version"),
            (Action::GradeVersionNext, "Next Version"),
            (Action::GradeVersionAdd, "Add Version"),
            (Action::GradeVersionDefault, "Default Version"),
        ] {
            let key = self.snap.bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(key);
            if ui.add(button).clicked() {
                self.grade_version_key(action);
                ui.close();
            }
        }
    }

    pub(super) fn grade_version_key(&mut self, action: vidcut_core::shortcuts::Action) {
        use vidcut_core::shortcuts::Action;
        if let Some(group) = (self.shown_level().group()).and_then(|_| self.color_group()) {
            match action {
                Action::GradeVersionPrevious => {
                    self.send("color_group.version.previous", json!({ "group": group }));
                }
                Action::GradeVersionNext => {
                    self.send("color_group.version.next", json!({ "group": group }));
                }
                Action::GradeVersionAdd => {
                    self.send("color_group.version.add", json!({ "group": group }));
                }
                Action::GradeVersionDefault => self.send(
                    "color_group.version.load",
                    json!({ "group": group, "version": 1 }),
                ),
                _ => {}
            }
            return;
        }
        let clips = self.strip_targets();
        if clips.is_empty() {
            return;
        }
        match action {
            Action::GradeVersionPrevious => {
                self.send("grade.version.previous", json!({ "clips": clips }));
            }
            Action::GradeVersionNext => self.send("grade.version.next", json!({ "clips": clips })),
            Action::GradeVersionAdd => self.send("grade.version.add", json!({ "clips": clips })),
            Action::GradeVersionDefault => {
                self.send(
                    "grade.version.load",
                    json!({ "clips": clips, "version": 1 }),
                );
            }
            _ => {}
        }
    }
}
