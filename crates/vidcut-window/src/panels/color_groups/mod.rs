use eframe::egui;
use egui_phosphor::regular::CHECK;
use vidcut_commands::{ClipRef, ColorCommand, OneOrMany, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, ColorGroupId, Project};

use crate::controls::dialog;
use crate::frame::workspace::Workspace;
use vidcut_project::lookup::color_groups::proposed_name;
use vidcut_project::lookup::group_versions;

struct Naming {
    group: Option<ColorGroupId>,
    clips: Vec<ClipId>,
    text: String,
    focus: bool,
}

#[derive(Default)]
pub(crate) struct ColorGroups {
    seen: Option<ClipId>,
    current: Option<ColorGroupId>,
    naming: Option<Naming>,
    deleting: Option<ColorGroupId>,
    deleting_version: Option<(ColorGroupId, Option<usize>)>,
}

pub(crate) enum GroupAct {
    Collapse,
    AddCurrent,
    AddNew,
    Remove,
    Assign(ColorGroupId),
    Load(ColorGroupId),
    Rename(ColorGroupId),
    Delete(ColorGroupId),
    CreateVersion(ColorGroupId),
    DeleteVersions(ColorGroupId),
    LoadVersion(ColorGroupId, usize),
    RenameVersion(ColorGroupId, usize),
    DeleteVersion(ColorGroupId, usize),
}

fn ticked(on: bool, text: &str) -> String {
    format!("{}  {text}", if on { CHECK } else { "   " })
}

pub(crate) fn group_items(
    ui: &mut egui::Ui,
    p: &Project,
    sheet_id: &SheetId,
    (clip, current): (ClipId, Option<ColorGroupId>),
    act: &mut Option<GroupAct>,
) {
    let grouped = (p.clip(sheet_id, clip).and_then(|c| c.color_group))
        .is_some_and(|g| p.color_group(g).is_some());
    let mut pick = |ui: &mut egui::Ui, on: bool, text: &str, a: GroupAct| {
        if ui.add_enabled(on, egui::Button::new(text)).clicked() {
            *act = Some(a);
            ui.close();
        }
    };
    pick(ui, grouped, "Collapse Group Grades", GroupAct::Collapse);
    pick(
        ui,
        current.is_some(),
        "Add into Current Group",
        GroupAct::AddCurrent,
    );
    pick(ui, true, "Add into a New Group", GroupAct::AddNew);
    pick(ui, true, "Remove from Group", GroupAct::Remove);
    ui.add_enabled_ui(!p.color_groups.is_empty(), |ui| {
        ui.menu_button("Groups", |ui| {
            for g in &p.color_groups {
                let on = current == Some(g.id);
                ui.menu_button(ticked(on, &g.name), |ui| {
                    let id = || g.id;
                    pick(ui, true, "Assign to Group", GroupAct::Assign(id()));
                    pick(ui, true, "Load", GroupAct::Load(id()));
                    pick(ui, true, "Rename", GroupAct::Rename(id()));
                    pick(ui, true, "Delete", GroupAct::Delete(id()));
                    let v = group_versions::listed(g);
                    ui.menu_button("Versions", |ui| {
                        let create = GroupAct::CreateVersion(id());
                        pick(ui, true, "Create New Version…", create);
                        let all = GroupAct::DeleteVersions(id());
                        pick(ui, v.list.len() > 1, "Delete All Versions…", all);
                    });
                    for (i, x) in v.list.iter().enumerate() {
                        let (n, used) = (i + 1, v.current == i + 1);
                        ui.menu_button(ticked(used, &x.name), |ui| {
                            pick(ui, !used, "Load", GroupAct::LoadVersion(id(), n));
                            let rename = GroupAct::RenameVersion(id(), n);
                            pick(ui, true, "Rename…", rename);
                            let delete = GroupAct::DeleteVersion(id(), n);
                            pick(ui, !used, "Delete…", delete);
                        });
                    }
                });
            }
        });
    });
}

impl Workspace {
    pub(crate) fn current_color_group(&self) -> Option<ColorGroupId> {
        let p = self.project()?;
        let id = self.color.groups.current?;
        p.color_group(id).map(|g| g.id)
    }

    pub(crate) fn keep_color_group(&mut self, sheet_id: &SheetId) {
        let clip = self.color_clip();
        if clip == self.color.groups.seen {
            return;
        }
        self.color.groups.seen = clip;
        if let Some(id) = self.color_group(sheet_id) {
            self.color.groups.current = Some(id);
        }
    }

    pub(crate) fn set_color_group(&mut self, id: ColorGroupId) -> Result<(), String> {
        let known = self.project().is_some_and(|p| p.color_group(id).is_some());
        if !known {
            return Err(format!("No color group {id}"));
        }
        self.color.groups.current = Some(id);
        Ok(())
    }

    pub(crate) fn group_act(&mut self, sheet_id: &SheetId, act: GroupAct, clips: Vec<ClipId>) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let grouped: Vec<ClipId> = (clips.iter().copied())
            .filter(|&id| {
                (p.clip(sheet_id, id).and_then(|c| c.color_group))
                    .is_some_and(|g| p.color_group(g).is_some())
            })
            .collect();
        if grouped.is_empty() && matches!(act, GroupAct::Collapse | GroupAct::Remove) {
            return;
        }
        let clip_refs = |list: &[ClipId]| -> OneOrMany<ClipRef> {
            OneOrMany::Many(list.iter().copied().map(ClipRef::Id).collect())
        };
        match act {
            GroupAct::Collapse => {
                self.send_request(Request::Color(ColorCommand::ColorGroupCollapse {
                    clips: clip_refs(&grouped),
                }))
            }
            GroupAct::Remove => {
                self.send_request(Request::Color(ColorCommand::ColorGroupUnassign {
                    clips: clip_refs(&grouped),
                }))
            }
            GroupAct::AddCurrent => {
                if let Some(group) = self.current_color_group() {
                    self.send_request(Request::Color(ColorCommand::ColorGroupAssign {
                        group,
                        clips: clip_refs(&clips),
                    }));
                }
            }
            GroupAct::Assign(group) => {
                self.send_request(Request::Color(ColorCommand::ColorGroupAssign {
                    group,
                    clips: clip_refs(&clips),
                }));
                self.color.groups.current = Some(group);
            }
            GroupAct::AddNew => {
                self.color.groups.naming = Some(Naming {
                    group: None,
                    clips,
                    text: proposed_name(&p),
                    focus: true,
                });
            }
            GroupAct::Rename(group) => {
                let Some(g) = p.color_group(group) else {
                    return;
                };
                self.color.groups.naming = Some(Naming {
                    text: g.name.clone(),
                    group: Some(group),
                    clips: Vec::new(),
                    focus: true,
                });
            }
            GroupAct::Load(group) => self.color.groups.current = Some(group),
            GroupAct::Delete(group) => self.color.groups.deleting = Some(group),
            GroupAct::CreateVersion(group) => self.name_group_version(group, None),
            GroupAct::RenameVersion(group, n) => self.name_group_version(group, Some(n)),
            GroupAct::LoadVersion(group, n) => {
                self.send_request(Request::Color(ColorCommand::ColorGroupVersionLoad {
                    group,
                    version: n,
                }))
            }
            GroupAct::DeleteVersions(group) => {
                self.color.groups.deleting_version = Some((group, None));
            }
            GroupAct::DeleteVersion(group, n) => {
                self.color.groups.deleting_version = Some((group, Some(n)));
            }
        }
    }

    pub(crate) fn color_group_windows(&mut self, ctx: &egui::Context) {
        self.group_name_window(ctx);
        self.delete_group_window(ctx);
        self.delete_group_version_window(ctx);
    }

    fn delete_group_version_window(&mut self, ctx: &egui::Context) {
        let Some((id, n)) = self.color.groups.deleting_version.take() else {
            return;
        };
        let Some(v) =
            (self.project()).and_then(|p| Some(group_versions::listed(p.color_group(id)?)))
        else {
            return;
        };
        let name = |n: usize| (v.list.get(n - 1)).map_or_else(String::new, |x| x.name.clone());
        let (title, text) = match n {
            Some(n) => ("Delete Group Version?", format!("Delete {}?", name(n))),
            None => (
                "Delete All Group Versions?",
                format!("Only {} stays.", name(v.current)),
            ),
        };
        let (mut open, mut delete, mut cancel) = (true, false, false);
        dialog::window(ctx, title, &mut open, |ui| {
            ui.label(text);
            dialog::footer(ui, |ui| {
                delete = dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            self.send_request(Request::Color(ColorCommand::ColorGroupVersionRemove {
                group: id,
                version: n,
            }));
        } else if open && !cancel {
            self.color.groups.deleting_version = Some((id, n));
        }
    }

    fn group_name_window(&mut self, ctx: &egui::Context) {
        let Some(n) = &mut self.color.groups.naming else {
            return;
        };
        let Some(ok) = dialog::name_window(
            ctx,
            dialog::NamePrompt {
                title: "Group Name",
                form_id: "group-name-form",
                ok: "OK",
                empty_why: None,
            },
            &mut n.text,
            &mut n.focus,
            |_, _| {},
        ) else {
            return;
        };
        let Some(n) = self.color.groups.naming.take() else {
            return;
        };
        if !ok {
            return;
        }
        let name = n.text.trim();
        match n.group {
            Some(group) => {
                self.send_request(Request::Color(ColorCommand::ColorGroupRename {
                    group,
                    name: name.to_owned(),
                }));
            }
            None => {
                let next = (self.project()).map(|p| p.next_id.peek_color_group());
                let clips = OneOrMany::Many(n.clips.into_iter().map(ClipRef::Id).collect());
                self.send_request(Request::Color(ColorCommand::ColorGroupAdd {
                    clips,
                    name: Some(name.to_owned()),
                }));
                self.color.groups.current = next;
            }
        }
    }

    fn delete_group_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.color.groups.deleting.take() else {
            return;
        };
        let Some(name) = (self.project()).and_then(|p| Some(p.color_group(id)?.name.clone()))
        else {
            return;
        };
        let (mut open, mut delete, mut cancel) = (true, false, false);
        dialog::window(ctx, "Delete Clip Group?", &mut open, |ui| {
            ui.label(format!("Delete {name}?"));
            dialog::footer(ui, |ui| {
                delete = dialog::main_button(ui, "Delete", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if delete {
            self.send_request(Request::Color(ColorCommand::ColorGroupRemove { group: id }));
        } else if open && !cancel {
            self.color.groups.deleting = Some(id);
        }
    }
}
