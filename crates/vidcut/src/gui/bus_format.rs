use eframe::egui::{self, vec2};
use serde_json::{Value, json};
use vidcut_core::model::{BUS_CHANNELS_MOST, BUSES_MOST, Bus, TrackFormat};
use vidcut_core::ops::buses::free_number;

use super::dialog;
use super::export::Ask;
use super::workspace::Workspace;

const WIDTH: f32 = 460.0;

const LIST_HEIGHT: f32 = 300.0;

const NAME_WIDTH: f32 = 200.0;

#[derive(Debug, Clone, PartialEq)]
struct Row {
    bus: Option<String>,
    number: usize,
    name: String,
    format: TrackFormat,
}

#[derive(Debug)]
pub struct BusFormat {
    from: Vec<Row>,
    rows: Vec<Row>,
    selected: Option<usize>,
    asked: Option<Ask>,
    error: Option<String>,
}

impl BusFormat {
    fn of(buses: &[Bus]) -> Self {
        let rows: Vec<Row> = (buses.iter())
            .map(|b| Row {
                bus: Some(b.id()),
                number: b.number,
                name: b.name.clone(),
                format: b.format,
            })
            .collect();
        Self {
            from: rows.clone(),
            rows,
            selected: None,
            asked: None,
            error: None,
        }
    }

    fn add(&mut self) {
        let numbers: Vec<usize> = self.rows.iter().map(|r| r.number).collect();
        let number = free_number(&numbers);
        self.rows.push(Row {
            bus: None,
            number,
            name: format!("Bus {number}"),
            format: TrackFormat::Stereo,
        });
        self.selected = Some(self.rows.len() - 1);
    }

    fn removable(&self) -> Option<usize> {
        self.selected.filter(|&i| i > 0 && i < self.rows.len())
    }

    fn remove(&mut self) {
        if let Some(i) = self.removable() {
            self.rows.remove(i);
            self.selected = None;
        }
    }

    fn params(&self) -> Value {
        let rows: Vec<Value> = (self.rows.iter())
            .map(|r| {
                let mut row = json!({ "name": r.name, "format": r.format });
                if let Some(b) = &r.bus {
                    row["bus"] = json!(b);
                }
                row
            })
            .collect();
        json!({ "buses": rows })
    }
}

fn used(rows: &[Row]) -> String {
    let channels: usize = rows.iter().map(|r| r.format.channels()).sum();
    format!(
        "Used: {}/{BUSES_MOST} ({channels}/{BUS_CHANNELS_MOST})",
        rows.len()
    )
}

fn format_menu(ui: &mut egui::Ui, id: usize, format: &mut TrackFormat) {
    egui::ComboBox::from_id_salt(("bus-format-format", id))
        .selected_text(format.title())
        .show_ui(ui, |ui| {
            for f in TrackFormat::NAMED {
                ui.selectable_value(format, f, f.title());
            }
        });
}

impl Workspace {
    pub(super) fn audio_menu(&mut self, ui: &mut egui::Ui) {
        let can = self.project().is_some_and(|p| p.compound_path.is_empty());
        if ui
            .add_enabled(can, egui::Button::new("Bus Format…"))
            .clicked()
        {
            self.open_bus_format();
            ui.close();
        }
    }

    pub(super) fn open_bus_format(&mut self) {
        if let Some(p) = self.project_shared() {
            self.mixer.bus_format = Some(BusFormat::of(&p.buses()));
        }
    }

    pub(super) fn bus_format_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.mixer.bus_format.take() else {
            return;
        };
        if let Some(result) = d.asked.as_ref().and_then(Ask::take) {
            d.asked = None;
            match result {
                Ok(_) => return,
                Err(e) => d.error = Some(e.message),
            }
        }
        let busy = d.asked.is_some();
        let mut open = true;
        let mut done = false;
        dialog::window_of(ctx, "Bus Format", &mut open, WIDTH, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(LIST_HEIGHT)
                    .show(ui, |ui| {
                        egui::Grid::new("bus-format-list")
                            .num_columns(4)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("");
                                ui.strong("Name");
                                ui.strong("Format");
                                ui.strong("Channels");
                                ui.end_row();
                                for (i, r) in d.rows.iter_mut().enumerate() {
                                    let on = d.selected == Some(i);
                                    if ui.selectable_label(on, (i + 1).to_string()).clicked() {
                                        d.selected = Some(i);
                                    }
                                    let name = egui::TextEdit::singleline(&mut r.name);
                                    let size = vec2(NAME_WIDTH, ui.spacing().interact_size.y);
                                    if ui.add_sized(size, name).gained_focus() {
                                        d.selected = Some(i);
                                    }
                                    format_menu(ui, i, &mut r.format);
                                    ui.label(r.format.channels().to_string());
                                    ui.end_row();
                                }
                            });
                    });
                ui.horizontal(|ui| {
                    if ui.button("Add Bus").clicked() {
                        d.add();
                    }
                    let can = d.removable().is_some();
                    if ui.add_enabled(can, egui::Button::new("Remove")).clicked() {
                        d.remove();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(used(&d.rows));
                    });
                });
            });
            if let Some(e) = &d.error {
                dialog::warn(ui, e.clone());
            }
            dialog::footer(ui, |ui| {
                if dialog::main_button(ui, "OK", !busy) {
                    d.error = None;
                    match d.rows == d.from {
                        true => done = true,
                        false => {
                            let params = d.params();
                            d.asked = Some(Ask::send(&self.live, ctx, "bus.format", params));
                        }
                    }
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if !open || done {
            if let Some(a) = &d.asked {
                a.stop();
            }
            return;
        }
        self.mixer.bus_format = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(bus: Option<&str>, number: usize, format: TrackFormat) -> Row {
        Row {
            bus: bus.map(str::to_string),
            number,
            name: format!("Bus {number}"),
            format,
        }
    }

    #[test]
    fn used_counts_the_rows_and_their_channels() {
        let rows = [
            row(Some("B1"), 1, TrackFormat::Stereo),
            row(None, 2, TrackFormat::FiveOne),
        ];
        assert_eq!(used(&rows), "Used: 2/256 (8/512)");
    }

    #[test]
    fn a_new_row_leaves_out_the_bus() {
        let mut d = BusFormat::of(&[Bus::first()]);
        d.add();
        assert_eq!(
            d.params(),
            json!({ "buses": [
                { "bus": "B1", "name": "Bus 1", "format": "stereo" },
                { "name": "Bus 2", "format": "stereo" },
            ]})
        );
    }

    #[test]
    fn a_new_row_takes_the_lowest_free_number() {
        let mut d = BusFormat::of(&[Bus::first(), Bus::new(4, TrackFormat::Stereo)]);
        d.add();
        d.add();
        let names: Vec<&str> = d.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Bus 1", "Bus 4", "Bus 2", "Bus 3"]);
    }

    #[test]
    fn bus_1_cannot_be_removed() {
        let mut d = BusFormat::of(&[Bus::first()]);
        d.add();
        d.selected = Some(0);
        d.remove();
        assert_eq!(d.rows.len(), 2);
    }
}
