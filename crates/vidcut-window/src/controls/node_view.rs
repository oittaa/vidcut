use eframe::egui;
use vidcut_project::model::{Clip, Composition};
use vidcut_settings::shortcuts::{Action, Bindings};

pub(crate) const VIEWER_NAMES: [&str; 2] = ["Left Viewer", "Right Viewer"];

pub(crate) fn view_keys(b: &Bindings) -> [String; 3] {
    [Action::ClearViewers, Action::ViewLeft, Action::ViewRight]
        .map(|a| b.first(a).unwrap_or_default())
}

pub(crate) fn view_on_menu(
    ui: &mut egui::Ui,
    keys: &[String; 3],
    viewed: &[Option<String>; 2],
    name: &str,
) -> Option<Option<usize>> {
    let mut picked = None;
    ui.menu_button("View On", |ui| {
        let on = [0, 1].map(|i| viewed[i].as_deref() == Some(name));
        let rows = [
            (None, "None", false),
            (Some(0), VIEWER_NAMES[0], on[0]),
            (Some(1), VIEWER_NAMES[1], on[1]),
        ];
        for ((side, text, checked), key) in rows.into_iter().zip(keys) {
            let button = egui::Button::selectable(checked, text).shortcut_text(key.as_str());
            if ui.add(button).clicked() {
                picked = Some(side);
                ui.close();
            }
        }
    });
    picked
}

pub(crate) fn stored_composition(c: &Clip) -> Composition {
    c.picture
        .as_ref()
        .and_then(|p| p.composition.clone())
        .unwrap_or_else(Composition::plain)
}
