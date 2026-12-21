use eframe::egui;
use egui_phosphor::regular::CHECK;
use vidcut_commands::{ClipRef, ColorCommand, GradeVersionSet, OneOrMany, Request};
use vidcut_project::model::{Clip, ClipId, GradeVersion, Project, VersionKind};
use vidcut_project::model::{ColorGroupId, SheetId};

use crate::controls::dialog;
use vidcut_project::lookup::grade_versions::{fresh_name, remote};
use vidcut_project::lookup::group_versions;

struct Naming {
    group: Option<ColorGroupId>,
    clips: Vec<ClipId>,
    kind: VersionKind,
    version: Option<usize>,
    text: String,
    focus: bool,
    first_mark_only: bool,
}

#[derive(Default)]
pub(crate) struct Versions {
    naming: Option<Naming>,
}

pub(crate) enum VersionFlag {
    RenderDisabled,
    FlatPass,
}

pub(crate) enum VersionAct {
    Create(VersionKind),
    Load(VersionKind, usize),
    Rename(VersionKind, usize),
    Delete(VersionKind, usize),
    Flag(VersionKind, usize, VersionFlag, bool),
    ToLocal(usize),
    DeleteAll(Option<VersionKind>),
    DeleteUnused,
    Use(VersionKind),
    Copy(VersionKind),
}

struct Listed<'a> {
    local: Vec<GradeVersion>,
    remote: Vec<&'a GradeVersion>,
    current: usize,
    on_remote: bool,
    pooled: bool,
}

fn listed<'a>(p: &'a Project, c: &Clip) -> Listed<'a> {
    let remote = remote(p, c).collect();
    let pooled = p.clip_media(c).is_some();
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
    fn of(&self, kind: VersionKind) -> Vec<&GradeVersion> {
        match kind {
            VersionKind::Local => self.local.iter().collect(),
            VersionKind::Remote => self.remote.clone(),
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

pub(crate) fn version_label(p: &Project, c: &Clip) -> String {
    let l = listed(p, c);
    let shown = (l.of(l.kind()).get(l.current - 1))
        .map_or_else(|| format!("Version {}", l.current), |v| v.shown(l.current));
    match l.on_remote {
        true => format!("{shown} (R)"),
        false => shown,
    }
}

pub(crate) use vidcut_project::lookup::grade_versions::remote_in_use;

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
                    VersionFlag::RenderDisabled,
                    "Render Disabled",
                    v.render_disabled,
                    shown,
                ),
                (
                    VersionFlag::FlatPass,
                    "Enable Flat Pass",
                    v.flat_pass,
                    v.flat_pass,
                ),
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

pub(crate) fn version_items(
    ui: &mut egui::Ui,
    p: &Project,
    sheet_id: &SheetId,
    (clip, clip_mode): (ClipId, bool),
    act: &mut Option<VersionAct>,
) {
    let Some(c) = p.clip(sheet_id, clip) else {
        return;
    };
    let l = listed(p, &c);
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

impl Versions {
    pub(crate) fn act(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        act: VersionAct,
        (clip, clips): (ClipId, Vec<ClipId>),
    ) -> Option<Request> {
        let p = project?;
        let c = p.clip(sheet_id, clip)?;
        let l = listed(p, &c);
        let naming = |kind: VersionKind, version: Option<usize>, text: String| Naming {
            group: None,
            clips: clips.clone(),
            kind,
            version,
            text,
            focus: true,
            first_mark_only: false,
        };
        let clip_refs = |list: &[ClipId]| -> OneOrMany<ClipRef> {
            OneOrMany::Many(list.iter().copied().map(ClipRef::Id).collect())
        };
        let req = match act {
            VersionAct::Create(kind) => {
                let text = fresh_name(l.of(kind).into_iter());
                self.naming = Some(naming(kind, None, text));
                return None;
            }
            VersionAct::Rename(kind, n) => {
                let text = (l.of(kind).get(n - 1))
                    .map(|v| v.shown(n))
                    .unwrap_or_default();
                self.naming = Some(naming(kind, Some(n), text));
                return None;
            }
            VersionAct::Load(kind, version) => Request::Color(ColorCommand::GradeVersionLoad {
                clips: clip_refs(&clips),
                version,
                kind: Some(kind),
            }),
            VersionAct::Delete(kind, version) => Request::Color(ColorCommand::GradeVersionRemove {
                clips: clip_refs(&clips),
                version: Some(version),
                kind: Some(kind),
            }),
            VersionAct::Flag(kind, version, key, on) => {
                let mut cmd = GradeVersionSet::new(clip_refs(&clips), version);
                cmd.kind = Some(kind);
                match key {
                    VersionFlag::RenderDisabled => cmd.render_disabled = Some(on),
                    VersionFlag::FlatPass => cmd.flat_pass = Some(on),
                }
                Request::Color(ColorCommand::GradeVersionSet(cmd))
            }
            VersionAct::ToLocal(version) => Request::Color(ColorCommand::GradeVersionToLocal {
                clips: clip_refs(&clips),
                version: Some(version),
            }),
            VersionAct::DeleteAll(kind) => Request::Color(ColorCommand::GradeVersionRemove {
                clips: clip_refs(&clips),
                version: None,
                kind,
            }),
            VersionAct::DeleteUnused => Request::Color(ColorCommand::GradeVersionRemoveUnused {
                clips: clip_refs(&clips),
            }),
            VersionAct::Use(kind) => Request::Color(ColorCommand::GradeVersionUse { kind }),
            VersionAct::Copy(to) => Request::Color(ColorCommand::GradeVersionCopy { to }),
        };
        Some(req)
    }

    pub(crate) fn name_group(
        &mut self,
        project: Option<&Project>,
        group: ColorGroupId,
        version: Option<usize>,
    ) {
        let Some(g) = project.and_then(|p| p.color_group(group)) else {
            return;
        };
        let v = group_versions::listed(g);
        let text = match version {
            Some(n) => (v.list.get(n - 1)).map_or_else(String::new, |x| x.name.clone()),
            None => group_versions::fresh_name(&v.list),
        };
        self.naming = Some(Naming {
            group: Some(group),
            clips: Vec::new(),
            kind: VersionKind::Local,
            version,
            text,
            focus: true,
            first_mark_only: false,
        });
    }

    pub(crate) fn name_window(
        &mut self,
        project: Option<&Project>,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let names = project
            .map(|p| p.settings.version_names.clone())
            .unwrap_or_default();
        let n = self.naming.as_mut()?;
        let title = match (&n.group, n.version) {
            (Some(_), _) => "Group Version Name",
            (None, Some(_)) => "Version Name",
            (None, None) => "New Version",
        };
        let show_options = n.version.is_none() && n.group.is_none();
        let only = &mut n.first_mark_only;
        let ok = dialog::name_window(
            ctx,
            dialog::NamePrompt {
                title,
                form_id: "version-name-form",
                ok: "OK",
                empty_why: None,
            },
            &mut n.text,
            &mut n.focus,
            |ui, text| {
                if !names.is_empty() {
                    dialog::row(ui, "Preset", |ui| {
                        egui::ComboBox::from_id_salt("version-name-preset")
                            .selected_text("Choose")
                            .show_ui(ui, |ui| {
                                for name in &names {
                                    if ui.selectable_label(*text == *name, name).clicked() {
                                        text.clone_from(name);
                                    }
                                }
                            });
                    });
                }
                if show_options {
                    dialog::row(ui, "Options", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(only, false, "Copy All Marks");
                            ui.selectable_value(only, true, "Copy First Mark Only");
                        });
                    });
                }
            },
        )?;
        let n = self.naming.take()?;
        if !ok {
            return None;
        }
        let name = n.text.trim();
        if let Some(group) = n.group {
            return Some(match n.version {
                Some(version) => Request::Color(ColorCommand::ColorGroupVersionRename {
                    group,
                    version,
                    name: name.to_owned(),
                }),
                None => Request::Color(ColorCommand::ColorGroupVersionAdd {
                    group,
                    name: Some(name.to_owned()),
                }),
            });
        }
        let clips = OneOrMany::Many(n.clips.into_iter().map(ClipRef::Id).collect());
        Some(match n.version {
            Some(version) => Request::Color(ColorCommand::GradeVersionRename {
                clips,
                version,
                name: name.to_owned(),
                kind: Some(n.kind),
            }),
            None => Request::Color(ColorCommand::GradeVersionAdd {
                clips,
                name: Some(name.to_owned()),
                first_mark_only: n.first_mark_only,
                kind: Some(n.kind),
            }),
        })
    }

    pub(crate) fn menu(
        ui: &mut egui::Ui,
        bindings: &vidcut_settings::shortcuts::Bindings,
    ) -> Option<vidcut_settings::shortcuts::Action> {
        use vidcut_settings::shortcuts::Action;
        for (action, text) in [
            (Action::GradeVersionPrevious, "Previous Version"),
            (Action::GradeVersionNext, "Next Version"),
            (Action::GradeVersionAdd, "Add Version"),
            (Action::GradeVersionDefault, "Default Version"),
        ] {
            let key = bindings.first(action).unwrap_or_default();
            let button = egui::Button::new(text).shortcut_text(key);
            if ui.add(button).clicked() {
                ui.close();
                return Some(action);
            }
        }
        None
    }

    pub(crate) fn key_request(
        group: Option<ColorGroupId>,
        clips: Vec<ClipId>,
        action: vidcut_settings::shortcuts::Action,
    ) -> Option<Request> {
        use vidcut_settings::shortcuts::Action;
        if let Some(group) = group {
            return match action {
                Action::GradeVersionPrevious => {
                    Some(Request::Color(ColorCommand::ColorGroupVersionPrevious {
                        group,
                    }))
                }
                Action::GradeVersionNext => {
                    Some(Request::Color(ColorCommand::ColorGroupVersionNext {
                        group,
                    }))
                }
                Action::GradeVersionAdd => {
                    Some(Request::Color(ColorCommand::ColorGroupVersionAdd {
                        group,
                        name: None,
                    }))
                }
                Action::GradeVersionDefault => {
                    Some(Request::Color(ColorCommand::ColorGroupVersionLoad {
                        group,
                        version: 1,
                    }))
                }
                _ => None,
            };
        }
        if clips.is_empty() {
            return None;
        }
        let clips = OneOrMany::Many(clips.into_iter().map(ClipRef::Id).collect());
        match action {
            Action::GradeVersionPrevious => {
                Some(Request::Color(ColorCommand::GradeVersionPrevious { clips }))
            }
            Action::GradeVersionNext => {
                Some(Request::Color(ColorCommand::GradeVersionNext { clips }))
            }
            Action::GradeVersionAdd => Some(Request::Color(ColorCommand::GradeVersionAdd {
                clips,
                name: None,
                first_mark_only: false,
                kind: None,
            })),
            Action::GradeVersionDefault => Some(Request::Color(ColorCommand::GradeVersionLoad {
                clips,
                version: 1,
                kind: None,
            })),
            _ => None,
        }
    }
}
