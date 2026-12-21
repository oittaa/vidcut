use eframe::egui;

use crate::controls::dialog::escape_cancels;
use crate::controls::theme::dim;
use crate::panels::export::export_page::{AddChoice, ExportDialog, ExportDialogReply, SaveJob};

pub(crate) fn show(ctx: &egui::Context, dialog: &ExportDialog) -> Option<ExportDialogReply> {
    match dialog {
        ExportDialog::UpdateJob { name } => {
            ask_update_job(ctx, name).map(ExportDialogReply::UpdateJob)
        }
        ExportDialog::DuplicatePaths => {
            ask_duplicate_paths(ctx).then_some(ExportDialogReply::DuplicatePathsOk)
        }
        ExportDialog::ApplyFilter => ask_apply_filter(ctx).map(ExportDialogReply::ApplyFilter),
        ExportDialog::SingleClipFilter => {
            ask_clear_filter(ctx).map(ExportDialogReply::SingleClipFilter)
        }
        ExportDialog::ReRender => match ask_rerender(ctx) {
            Some(again) => Some(ExportDialogReply::ReRender(Some(again))),
            None if ctx.input(|i| i.key_pressed(egui::Key::Escape)) => {
                focus_reset(ctx, "render-again-focus");
                Some(ExportDialogReply::ReRender(None))
            }
            None => None,
        },
        ExportDialog::ReplaceQueue { existing } => {
            ask_replace(ctx, existing).map(ExportDialogReply::ReplaceQueue)
        }
        ExportDialog::AddReplace { existing, rename } => {
            ask_add_replace(ctx, existing, *rename).map(ExportDialogReply::AddReplace)
        }
        ExportDialog::PresetOverwrite { message } => {
            ask_preset_overwrite(ctx, message).map(ExportDialogReply::PresetOverwrite)
        }
    }
}

fn ask_update_job(ctx: &egui::Context, name: &str) -> Option<SaveJob> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-update-job")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Update Render Job?");
        ui.label(format!("{name} is being edited and has unsaved changes."));
        crate::controls::dialog::footer(ui, |ui| {
            let update = crate::controls::dialog::main_button_ui(ui, "Update Job", true);
            focus_once(ui.ctx(), "render-update-focus", &update);
            if update.clicked() {
                answer = Some(SaveJob::Update);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(SaveJob::Cancel);
            }
            if ui.button("Discard Changes").clicked() {
                answer = Some(SaveJob::Discard);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(SaveJob::Cancel);
    }
    if answer.is_some() {
        focus_reset(ctx, "render-update-focus");
    }
    answer
}

fn ask_duplicate_paths(ctx: &egui::Context) -> bool {
    let mut done = false;
    let modal = egui::Modal::new(egui::Id::unique("render-duplicate-paths")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Duplicate Render Paths");
        ui.label("Enter unique sub-folder names for each additional output in the render settings");
        crate::controls::dialog::footer(ui, |ui| {
            let ok = crate::controls::dialog::main_button_ui(ui, "OK", true);
            focus_once(ui.ctx(), "render-duplicate-focus", &ok);
            done = ok.clicked();
        });
    });
    if escape_cancels(ctx, &modal) {
        done = true;
    }
    if done {
        focus_reset(ctx, "render-duplicate-focus");
    }
    done
}

fn ask_apply_filter(ctx: &egui::Context) -> Option<bool> {
    ask_filter(
        ctx,
        "Unable to Apply Filter",
        "Clip filters need Individual Clips. Apply the filter and switch?",
        "Apply Filter",
    )
}

fn ask_clear_filter(ctx: &egui::Context) -> Option<bool> {
    ask_filter(
        ctx,
        "Cannot Render Single Clip",
        "To render a single clip, clear the clip filter.",
        "Clear Filter",
    )
}

fn ask_filter(ctx: &egui::Context, title: &str, text: &str, main: &str) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-filter")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading(title);
        ui.label(text);
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, main, true) {
                answer = Some(true);
            }
            let cancel = ui.button("Cancel");
            focus_once(ui.ctx(), "render-filter-focus", &cancel);
            if cancel.clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    if answer.is_some() {
        focus_reset(ctx, "render-filter-focus");
    }
    answer
}

fn ask_rerender(ctx: &egui::Context) -> Option<bool> {
    let mut answer = None;
    egui::Modal::new(egui::Id::unique("render-again")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Re-Render Jobs?");
        ui.label("These jobs were rendered already. Render them again?");
        crate::controls::dialog::footer(ui, |ui| {
            let render = crate::controls::dialog::main_button_ui(ui, "Render", true);
            focus_once(ui.ctx(), "render-again-focus", &render);
            if render.clicked() {
                answer = Some(true);
            }
            if ui.button("Don't Render").clicked() {
                answer = Some(false);
            }
        });
    });
    if answer.is_some() {
        focus_reset(ctx, "render-again-focus");
    }
    answer
}

fn ask_add_replace(ctx: &egui::Context, existing: &[String], rename: bool) -> Option<AddChoice> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-add-replace")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Replace Existing File?");
        ui.label("This render replaces a file with the same name.");
        for f in existing.iter().take(3) {
            ui.add(egui::Label::new(dim(f)).truncate());
        }
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, "Replace", true) {
                answer = Some(AddChoice::Replace);
            }
            if rename && ui.button("Rename").clicked() {
                answer = Some(AddChoice::Rename);
            }
            let cancel = ui.button("Cancel");
            focus_once(ui.ctx(), "render-add-focus", &cancel);
            if cancel.clicked() {
                answer = Some(AddChoice::Cancel);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(AddChoice::Cancel);
    }
    if answer.is_some() {
        focus_reset(ctx, "render-add-focus");
    }
    answer
}

fn ask_replace(ctx: &egui::Context, existing: &[String]) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("render-replace")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading("Replace Existing File?");
        ui.label("This render replaces a file with the same name.");
        for f in existing.iter().take(3) {
            ui.add(egui::Label::new(dim(f)).truncate());
        }
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, "Replace", true) {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    if escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    answer
}

fn ask_preset_overwrite(ctx: &egui::Context, message: &str) -> Option<bool> {
    let mut choice = None;
    let modal = egui::Modal::new(egui::Id::unique("preset-import-overwrite")).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.heading("Replace Existing Preset?");
        ui.add(egui::Label::new(message).wrap());
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, "Replace", true) {
                choice = Some(true);
            }
            if ui.button("Cancel").clicked() {
                choice = Some(false);
            }
        });
    });
    if choice.is_none() && escape_cancels(ctx, &modal) {
        choice = Some(false);
    }
    choice
}

fn focus_once(ctx: &egui::Context, key: &str, button: &egui::Response) {
    let id = egui::Id::unique(key);
    if !ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
        button.request_focus();
        ctx.data_mut(|d| d.insert_temp(id, true));
    }
}

fn focus_reset(ctx: &egui::Context, key: &str) {
    ctx.data_mut(|d| d.remove::<bool>(egui::Id::unique(key)));
}
