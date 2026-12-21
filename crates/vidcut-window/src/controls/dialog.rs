use eframe::egui::{self, RichText};

use crate::controls::theme;

pub(crate) fn escape_cancels<T>(ctx: &egui::Context, modal: &egui::ModalResponse<T>) -> bool {
    modal.is_top_modal
        && !modal.any_popup_open
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

pub(crate) fn near_center(ctx: &egui::Context, w: f32, h: f32) -> egui::Pos2 {
    let r = ctx.content_rect();
    egui::pos2(
        (r.center().x - w / 2.0).max(r.left() + 8.0),
        (r.center().y - h / 2.0).max(r.top() + 40.0),
    )
}

pub(crate) const WIDTH: f32 = 420.0;
const LABEL: f32 = 100.0;
const GAP: f32 = 12.0;

pub(crate) fn pick<T: Copy + PartialEq, N: Into<egui::WidgetText>>(
    ui: &mut egui::Ui,
    id: impl egui::AsIdSalt,
    value: &mut T,
    all: impl IntoIterator<Item = T>,
    name: impl Fn(T) -> N,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(name(*value))
        .show_ui(ui, |ui| {
            for v in all {
                ui.selectable_value(value, v, name(v));
            }
        });
}

pub(crate) fn window<R>(
    ctx: &egui::Context,
    title: &str,
    open: &mut bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    window_of(ctx, title, open, WIDTH, add)
}

pub(crate) fn window_of<R>(
    ctx: &egui::Context,
    title: &str,
    open: &mut bool,
    width: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .default_pos(near_center(ctx, width, 400.0))
        .open(open)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .and_then(|r| r.inner)
}

pub(crate) fn tool_window<R>(
    ctx: &egui::Context,
    title: &str,
    open: &mut bool,
    size: [f32; 2],
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    egui::Window::new(title)
        .collapsible(false)
        .resizable(true)
        .default_pos(near_center(ctx, size[0], size[1]))
        .default_size(size)
        .open(open)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .and_then(|r| r.inner)
}

pub(crate) fn form(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(LABEL)
        .spacing([GAP, 8.0])
        .show(ui, add);
}

pub(crate) fn form_width(field: f32) -> f32 {
    LABEL + GAP + field
}

pub(crate) fn row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.label(RichText::new(label).color(theme::colors().text_dim));
    let r = ui.horizontal(add).inner;
    ui.end_row();
    r
}

pub(crate) fn tall_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.scope(|ui| {
        ui.horizontal(|ui| ui.label(RichText::new(label).color(theme::colors().text_dim)))
    });
    let top_down = egui::UiBuilder::new().layout(egui::Layout::top_down(egui::Align::Min));
    let r = ui.scope_builder(top_down, add).inner;
    ui.end_row();
    r
}

pub(crate) fn switch<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, theme::colors().line))
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .inner_margin(2)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(add).inner
        })
        .inner
}

pub(crate) fn advanced(ui: &mut egui::Ui, id: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new("Advanced")
        .id_salt(id)
        .default_open(open)
        .show_unindented(ui, add);
}

pub(crate) fn note(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(text).color(theme::colors().text_dim)).wrap())
}

pub(crate) fn warn(ui: &mut egui::Ui, text: impl Into<String>) -> egui::Response {
    let color = ui.visuals().warn_fg_color;
    ui.add(egui::Label::new(RichText::new(format!("⚠ {}", text.into())).color(color)).wrap())
}

pub(crate) fn why(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).small().color(theme::colors().text_dim));
}

pub(crate) fn scroll_room(ui: &egui::Ui) -> f32 {
    let s = &ui.spacing().scroll;
    s.bar_inner_margin + s.bar_width + s.bar_outer_margin
}

pub(crate) fn footer(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.separator();
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), add);
}

pub(crate) fn main_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> bool {
    main_button_ui(ui, label, enabled).clicked()
}

pub(crate) fn main_button_ui(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let c = theme::colors();
    let button = egui::Button::new(RichText::new(label).color(c.selected_text)).fill(c.selection);
    ui.add_enabled(enabled, button)
}

pub(crate) struct NamePrompt<'a> {
    pub title: &'a str,
    pub(crate) form_id: &'a str,
    pub ok: &'a str,
    pub(crate) empty_why: Option<&'a str>,
}

pub(crate) fn select_all(
    ctx: &egui::Context,
    mut state: egui::text_edit::TextEditState,
    id: egui::Id,
    text: &str,
) {
    let all = egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(text.chars().count()),
    );
    state.cursor.set_char_range(Some(all));
    state.store(ctx, id);
}

pub(crate) fn focused_line(
    ui: &mut egui::Ui,
    text: &mut String,
    focus: &mut bool,
    width: f32,
) -> Option<bool> {
    let output = egui::TextEdit::singleline(text)
        .desired_width(width)
        .show(ui);
    let edit = output.response;
    if *focus {
        edit.request_focus();
        select_all(ui.ctx(), output.state, edit.id, text);
        *focus = false;
    }
    edit.lost_focus()
        .then(|| ui.input(|i| i.key_pressed(egui::Key::Enter)))
}

pub(crate) fn search_line(
    ui: &mut egui::Ui,
    text: &mut String,
    focus: &mut bool,
    width: f32,
) -> bool {
    let output = egui::TextEdit::singleline(text)
        .desired_width(width)
        .show(ui);
    let edit = output.response;
    if !edit.has_focus() {
        edit.request_focus();
    }
    if *focus {
        select_all(ui.ctx(), output.state, edit.id, text);
        *focus = false;
    }
    edit.changed()
}

pub(crate) fn name_window(
    ctx: &egui::Context,
    prompt: NamePrompt<'_>,
    text: &mut String,
    focus: &mut bool,
    extra: impl FnOnce(&mut egui::Ui, &mut String),
) -> Option<bool> {
    let (mut open, mut ok) = (true, false);
    let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    window(ctx, prompt.title, &mut open, |ui| {
        let mut enter = false;
        form(ui, prompt.form_id, |ui| {
            row(ui, "Name", |ui| {
                enter = focused_line(ui, text, focus, 260.0) == Some(true);
            });
            extra(ui, text);
        });
        let named = !text.trim().is_empty();
        footer(ui, |ui| {
            ok = main_button(ui, prompt.ok, named) || (enter && named);
            cancel |= ui.button("Cancel").clicked();
            if !named && let Some(why_text) = prompt.empty_why {
                why(ui, why_text);
            }
        });
    });
    if ok {
        Some(true)
    } else if cancel || !open {
        Some(false)
    } else {
        None
    }
}
