use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, RichText};
use serde_json::{Value, json};
use vidcut_project::Project;
use vidcut_project::luts::LutList;
use vidcut_project::model::{
    DynamicsProfile, LoudnessScale, MonitorLut, OutputColors, ProjectRetime, ProjectUpscaler,
    ResizeFilter, Scaling, TimelineColors, TimelineSettings, TimelineSpace,
};
use vidcut_project::time::{Rational, STANDARD_RATES, TimeSpec};

use super::export::{Ask, Picked, near_center};
use super::theme;
use super::workspace::Workspace;
use crate::gui::number::Number;

const SIZES: [(&str, u32, u32); 7] = [
    ("UHD", 3840, 2160),
    ("DCI 4K", 4096, 2160),
    ("QHD", 2560, 1440),
    ("Full HD", 1920, 1080),
    ("HD", 1280, 720),
    ("Vertical", 1080, 1920),
    ("Square", 1080, 1080),
];

const SIDE_FIELD: (u32, u32) = (1, 99999);

const START_HOURS: [i64; 3] = [0, 1, 10];

const SCALINGS: [Scaling; 4] = [Scaling::Crop, Scaling::Fill, Scaling::Fit, Scaling::Stretch];

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Format {
    width: u32,
    height: u32,
    rate: String,
    drop_frame: bool,
    start: String,
    colors: TimelineColors,
    output_colors: OutputColors,
    scaling: Scaling,
    resize_filter: ResizeFilter,
    auto: TimelineSpace,
    retime: ProjectRetime,
    upscaler: ProjectUpscaler,
    input_lut: Option<PathBuf>,
    output_lut: Option<PathBuf>,
    video_monitor_lut: Option<PathBuf>,
    color_viewer_lut: MonitorLut,
    scopes_lut: MonitorLut,
    dynamics: DynamicsProfile,
    layers: Vec<String>,
    target_loudness: f64,
    loudness_scale: LoudnessScale,
    version_names: Vec<String>,
    remote_versions: bool,
    camera_raw: vidcut_project::camera_raw::ProjectCameraRaw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LutRow {
    Input,
    Output,
    VideoMonitor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LutAction {
    Update,
    OpenFolder,
}

impl LutRow {
    fn name(self) -> &'static str {
        match self {
            Self::Input => "Input LUT",
            Self::Output => "Output LUT",
            Self::VideoMonitor => "Video Monitor LUT",
        }
    }
}

impl Default for Format {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            rate: "30".into(),
            drop_frame: false,
            start: "01:00:00:00".into(),
            colors: TimelineColors::Auto,
            output_colors: OutputColors::SameAsTimeline,
            scaling: Scaling::Fit,
            resize_filter: ResizeFilter::Sharper,
            auto: TimelineSpace::Sdr,
            retime: ProjectRetime::Auto,
            upscaler: ProjectUpscaler::Auto,
            input_lut: None,
            output_lut: None,
            video_monitor_lut: None,
            color_viewer_lut: MonitorLut::VideoMonitor,
            scopes_lut: MonitorLut::None,
            dynamics: DynamicsProfile::default(),
            layers: vidcut_project::model::Settings::one_layer(),
            target_loudness: vidcut_project::loudness::TARGET,
            loudness_scale: LoudnessScale::Ebu9,
            version_names: version_fields(&[]),
            remote_versions: false,
            camera_raw: vidcut_project::camera_raw::ProjectCameraRaw::default(),
        }
    }
}

const COLORS: [TimelineColors; 10] = [
    TimelineColors::Auto,
    TimelineColors::Sdr,
    TimelineColors::P3D65,
    TimelineColors::P3D65Gamma24,
    TimelineColors::P3Dci,
    TimelineColors::P3D60,
    TimelineColors::Rec2020,
    TimelineColors::Pq,
    TimelineColors::Hlg,
    TimelineColors::DaVinciWideGamut,
];

const OUTPUT_COLORS: [OutputColors; 9] = [
    OutputColors::SameAsTimeline,
    OutputColors::Sdr,
    OutputColors::P3D65,
    OutputColors::P3D65Gamma24,
    OutputColors::P3Dci,
    OutputColors::P3D60,
    OutputColors::Rec2020,
    OutputColors::Pq,
    OutputColors::Hlg,
];

fn colors_name(space: TimelineSpace) -> &'static str {
    space.title()
}

impl Format {
    fn of(p: &Project) -> Self {
        let s = &p.settings;
        Self {
            width: s.width,
            height: s.height,
            rate: rate_text(s.fps),
            drop_frame: s.drop_frame,
            start: p.timecode(0),
            colors: s.timeline_colors,
            output_colors: s.output_colors,
            scaling: s.scaling,
            resize_filter: s.resize_filter,
            auto: vidcut_plan::render::auto_colors(p),
            retime: p.settings.retime,
            upscaler: p.settings.upscaler,
            input_lut: p.settings.input_lut.clone(),
            output_lut: p.settings.output_lut.clone(),
            video_monitor_lut: p.settings.video_monitor_lut.clone(),
            color_viewer_lut: p.settings.color_viewer_lut.clone(),
            scopes_lut: p.settings.scopes_lut.clone(),
            dynamics: p.settings.dynamics_profile,
            layers: p.settings.node_stack_layers.clone(),
            target_loudness: p.settings.target_loudness,
            loudness_scale: p.settings.loudness_scale,
            version_names: version_fields(&p.settings.version_names),
            remote_versions: p.settings.remote_versions,
            camera_raw: p.settings.camera_raw.clone(),
        }
    }

    pub(super) fn of_timeline(p: &Project, own: TimelineSettings, start_tc: Option<i64>) -> Self {
        let drop = own.counts_drop_frame();
        let tc = match start_tc {
            Some(tc) => vidcut_project::time::format_timecode(0, own.fps, tc, drop),
            None => {
                let (sep, digits) = (if drop { ';' } else { ':' }, own.fps.frame_digits());
                format!("01:00:00{sep}{:0digits$}", 0)
            }
        };
        Self {
            width: own.width,
            height: own.height,
            rate: rate_text(own.fps),
            drop_frame: own.drop_frame,
            start: tc,
            colors: own.timeline_colors,
            output_colors: own.output_colors,
            scaling: own.scaling,
            resize_filter: own.resize_filter,
            ..Self::of(p)
        }
    }

    pub(super) fn with_start_of(self, other: &Self) -> Self {
        Self {
            start: other.start.clone(),
            ..self
        }
    }

    pub(super) fn own(&self) -> Option<Value> {
        let fps = self.fps()?;
        Some(json!({
            "fps": rate_text(fps),
            "width": self.width,
            "height": self.height,
            "drop_frame": self.drop_frame(),
            "timeline_colors": self.colors,
            "output_colors": self.output_colors,
            "scaling": self.scaling,
            "resize_filter": self.resize_filter,
        }))
    }

    pub(super) fn own_changes(&self, was: &Self) -> Value {
        let mut set = serde_json::Map::new();
        if (self.width, self.height) != (was.width, was.height) {
            set.insert("width".into(), json!(self.width));
            set.insert("height".into(), json!(self.height));
        }
        if let Some(f) = self.fps().filter(|&f| Some(f) != was.fps()) {
            set.insert("fps".into(), json!(rate_text(f)));
        }
        if self.drop_frame() != was.drop_frame() {
            set.insert("drop_frame".into(), json!(self.drop_frame()));
        }
        if self.colors != was.colors {
            set.insert("timeline_colors".into(), json!(self.colors));
        }
        if self.output_colors != was.output_colors {
            set.insert("output_colors".into(), json!(self.output_colors));
        }
        if self.scaling != was.scaling {
            set.insert("scaling".into(), json!(self.scaling));
        }
        if self.resize_filter != was.resize_filter {
            set.insert("resize_filter".into(), json!(self.resize_filter));
        }
        Value::Object(set)
    }

    pub(super) fn edit_scaling(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new(ui.scope_id().with("scaling"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Mismatched Resolution Files");
                egui::ComboBox::from_id_salt("timeline scaling")
                    .selected_text(self.scaling.title())
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for s in SCALINGS {
                            ui.selectable_value(&mut self.scaling, s, s.title());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                let label = ui.label("Resize Filter");
                egui::ComboBox::from_id_salt("timeline resize filter")
                    .selected_text(self.resize_filter.title())
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for f in ResizeFilter::ALL {
                            ui.selectable_value(&mut self.resize_filter, f, f.title());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
            });
    }

    fn edit_ai(&mut self, ui: &mut egui::Ui) {
        use super::upscale::{PROJECT_UPSCALERS, label_of, project_upscaler_text};
        egui::Grid::new(ui.scope_id().with("ai"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Retime Process");
                let text = super::retime_process::project_text;
                egui::ComboBox::from_id_salt("project retime")
                    .selected_text(text(self.retime))
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for r in super::retime_process::PROJECT_PROCESSES {
                            ui.selectable_value(&mut self.retime, r, text(r));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                let label = ui.label("Upscaler");
                let now = label_of(PROJECT_UPSCALERS, self.upscaler);
                egui::ComboBox::from_id_salt("project upscaler")
                    .selected_text(project_upscaler_text(self.upscaler, now))
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for &(u, text) in PROJECT_UPSCALERS {
                            let text = project_upscaler_text(u, text);
                            ui.selectable_value(&mut self.upscaler, u, text);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
            });
    }

    fn edit_dynamics(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new(ui.scope_id().with("dynamics"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Dynamics Profile");
                ui.horizontal(|ui| {
                    let last = vidcut_project::grade_keys::LAST_PROFILE;
                    for (v, name) in [
                        (&mut self.dynamics.start, "Start"),
                        (&mut self.dynamics.end, "End"),
                    ] {
                        ui.label(name);
                        let r = ui.add(Number::new(v).range(0..=last).speed(0.1));
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name)
                        });
                    }
                });
                ui.end_row();
            });
    }

    fn edit_loudness(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new(ui.scope_id().with("loudness"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Target Loudness Level");
                ui.add(
                    Number::new(&mut self.target_loudness)
                        .range(vidcut_project::loudness::LOUDNESS)
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix(" LUFS"),
                )
                .labelled_by(label.id);
                ui.end_row();
                ui.label("Loudness Scale");
                super::dialog::switch(ui, |ui| {
                    for scale in [LoudnessScale::Ebu9, LoudnessScale::Ebu18] {
                        ui.selectable_value(&mut self.loudness_scale, scale, scale.title());
                    }
                });
                ui.end_row();
            });
    }

    fn edit_versions(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Versions").show(ui, |ui| {
            egui::Grid::new(ui.scope_id().with("version-names"))
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    let label = ui.label("New Clips");
                    super::dialog::switch(ui, |ui| {
                        let on = &mut self.remote_versions;
                        let local = ui.selectable_value(on, false, "Local Versions");
                        local | ui.selectable_value(on, true, "Remote Versions")
                    })
                    .labelled_by(label.id);
                    ui.end_row();
                    for (i, name) in self.version_names.iter_mut().enumerate() {
                        let label = ui.label(format!("Name {}", i + 1));
                        let edit = egui::TextEdit::singleline(name).desired_width(160.0);
                        ui.add(edit).labelled_by(label.id);
                        ui.end_row();
                    }
                });
        });
    }

    fn edit_layers(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new(ui.scope_id().with("node-stack-layers"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Node Stack Layers");
                let mut count = self.layers.len();
                egui::ComboBox::from_id_salt("node-stack-layers")
                    .selected_text(count.to_string())
                    .show_ui(ui, |ui| {
                        for n in 1..=vidcut_edit::ops::grade::NODE_STACK_LAYERS {
                            ui.selectable_value(&mut count, n, n.to_string());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                let named = |n: usize| vidcut_project::model::Settings::layer_name(n + 1);
                while self.layers.len() < count {
                    self.layers.push(named(self.layers.len()));
                }
                self.layers.truncate(count);
                if count < 2 {
                    return;
                }
                for (i, name) in self.layers.iter_mut().enumerate() {
                    let label = ui.label(format!("Layer {}", i + 1));
                    let edit = egui::TextEdit::singleline(name).desired_width(120.0);
                    ui.add(edit).labelled_by(label.id);
                    ui.end_row();
                }
            });
    }

    fn colors_text(&self, colors: TimelineColors) -> String {
        match colors {
            TimelineColors::Auto => format!("Auto ({})", colors_name(self.auto)),
            TimelineColors::Sdr => colors_name(TimelineSpace::Sdr).into(),
            TimelineColors::P3D65 => colors_name(TimelineSpace::P3D65).into(),
            TimelineColors::P3D65Gamma24 => colors_name(TimelineSpace::P3D65Gamma24).into(),
            TimelineColors::P3Dci => colors_name(TimelineSpace::P3Dci).into(),
            TimelineColors::P3D60 => colors_name(TimelineSpace::P3D60).into(),
            TimelineColors::Rec2020 => colors_name(TimelineSpace::Rec2020).into(),
            TimelineColors::Pq => colors_name(TimelineSpace::Pq).into(),
            TimelineColors::Hlg => colors_name(TimelineSpace::Hlg).into(),
            TimelineColors::DaVinciWideGamut => colors_name(TimelineSpace::DaVinciWideGamut).into(),
        }
    }

    fn lut_mut(&mut self, row: LutRow) -> &mut Option<PathBuf> {
        match row {
            LutRow::Input => &mut self.input_lut,
            LutRow::Output => &mut self.output_lut,
            LutRow::VideoMonitor => &mut self.video_monitor_lut,
        }
    }

    pub(super) fn edit_colors(&mut self, ui: &mut egui::Ui) {
        self.colors_grid(ui, None);
    }

    fn colors_grid(&mut self, ui: &mut egui::Ui, luts: Option<&LutList>) -> Option<LutAction> {
        let mut action = None;
        egui::Grid::new(ui.scope_id().with("colors"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Timeline Color Space");
                egui::ComboBox::from_id_salt("timeline colors")
                    .selected_text(self.colors_text(self.colors))
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        for c in COLORS {
                            if ui
                                .selectable_label(self.colors == c, self.colors_text(c))
                                .clicked()
                            {
                                self.colors = c;
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                let label = ui.label("Output Color Space");
                egui::ComboBox::from_id_salt("output colors")
                    .selected_text(self.output_colors.title())
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        for c in OUTPUT_COLORS {
                            ui.selectable_value(&mut self.output_colors, c, c.title());
                        }
                    })
                    .response
                    .labelled_by(label.id);
                ui.end_row();
                let Some(list) = luts else {
                    return;
                };
                for row in [LutRow::Input, LutRow::Output, LutRow::VideoMonitor] {
                    let label = ui.label(row.name());
                    let now = self.lut_mut(row).clone();
                    let (r, pick) = super::luts::combo(ui, row.name(), list, now.as_deref(), 240.0);
                    r.labelled_by(label.id);
                    if let Some(path) = pick {
                        *self.lut_mut(row) = path;
                    }
                    ui.end_row();
                }
                let monitors = [
                    ("Color Viewer LUT", &mut self.color_viewer_lut),
                    ("Scopes LUT", &mut self.scopes_lut),
                ];
                for (name, now) in monitors {
                    let label = ui.label(name);
                    let (r, pick) = super::luts::monitor_combo(ui, name, list, now, 240.0);
                    r.labelled_by(label.id);
                    if let Some(lut) = pick {
                        *now = lut;
                    }
                    ui.end_row();
                }
                ui.label("");
                ui.horizontal(|ui| {
                    if ui.button("Update Lists").clicked() {
                        action = Some(LutAction::Update);
                    }
                    if ui.button("Open LUT Folder").clicked() {
                        action = Some(LutAction::OpenFolder);
                    }
                });
                ui.end_row();
            });
        action
    }

    pub(super) fn fps(&self) -> Option<Rational> {
        self.rate.trim().parse().ok()
    }

    fn drop_frame(&self) -> bool {
        self.drop_frame && self.fps().is_some_and(Rational::has_drop_frame)
    }

    pub(super) fn start(&self) -> Option<&str> {
        let t = self.start.trim();
        matches!(TimeSpec::parse(t), Ok(TimeSpec::Timecode(..))).then_some(t)
    }

    pub(super) fn same_start(&self, was: &Self) -> bool {
        self.start().and_then(timecode_fields) == was.start().and_then(timecode_fields)
    }

    pub(super) fn edit_start(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new(ui.scope_id().with("start"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Start Timecode");
                ui.horizontal(|ui| {
                    let sep = if self.drop_frame() { ';' } else { ':' };
                    let digits = self.fps().map_or(2, Rational::frame_digits);
                    let offered: Vec<String> = START_HOURS
                        .iter()
                        .map(|h| format!("{h:02}:00:00{sep}{:0digits$}", 0))
                        .collect();
                    let same = |a: &str, b: &str| {
                        timecode_fields(a).is_some_and(|x| timecode_fields(b) == Some(x))
                    };
                    let named = offered
                        .iter()
                        .find(|o| same(&self.start, o))
                        .cloned()
                        .unwrap_or_else(|| "Other".into());
                    egui::ComboBox::from_id_salt("start timecode")
                        .selected_text(named)
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for o in &offered {
                                if ui.selectable_label(same(&self.start, o), o).clicked() {
                                    self.start = o.clone();
                                }
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    let r =
                        ui.add(egui::TextEdit::singleline(&mut self.start).desired_width(100.0));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::TextInput,
                            true,
                            "Start timecode value",
                        )
                    });
                    if self.start().is_none() {
                        ui.label(
                            RichText::new("a timecode, like 01:00:00:00")
                                .color(theme::colors().error),
                        );
                    }
                });
                ui.end_row();
            });
    }

    pub(super) fn edit(&mut self, ui: &mut egui::Ui, rate_locked: Option<&str>) {
        let rate_enabled = rate_locked.is_none();
        egui::Grid::new(ui.scope_id().with("format"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Resolution");
                ui.horizontal(|ui| {
                    let named = SIZES
                        .iter()
                        .find(|s| (s.1, s.2) == (self.width, self.height))
                        .map_or("Custom".to_string(), |s| size_name(*s));
                    egui::ComboBox::from_id_salt("resolution")
                        .selected_text(named)
                        .width(170.0)
                        .show_ui(ui, |ui| {
                            for s in SIZES {
                                let on = (s.1, s.2) == (self.width, self.height);
                                if ui.selectable_label(on, size_name(s)).clicked() {
                                    (self.width, self.height) = (s.1, s.2);
                                }
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    for (side, name) in [(&mut self.width, "Width"), (&mut self.height, "Height")] {
                        let r = ui.add(
                            Number::new(side)
                                .range(SIDE_FIELD.0..=SIDE_FIELD.1)
                                .speed(1.0)
                                .suffix(" px"),
                        );
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name)
                        });
                        if name == "Width" {
                            ui.label("×");
                        }
                    }
                });
                ui.end_row();
                let label = ui.label("Frame Rate");
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(rate_enabled, |ui| {
                        let current = self.fps();
                        egui::ComboBox::from_id_salt("frame rate")
                            .selected_text(match current {
                                Some(f) if is_standard(f) => format!("{} fps", f.decimal()),
                                _ => "Other".into(),
                            })
                            .width(110.0)
                            .show_ui(ui, |ui| {
                                for (n, d) in STANDARD_RATES {
                                    let f = Rational::new(n, d).expect("standard rate");
                                    let text = format!("{} fps", f.decimal());
                                    if ui.selectable_label(current == Some(f), text).clicked() {
                                        self.rate = f.decimal();
                                    }
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        let r =
                            ui.add(egui::TextEdit::singleline(&mut self.rate).desired_width(90.0));
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::TextInput,
                                true,
                                "Frame rate value",
                            )
                        });
                        if current.is_none() {
                            ui.label(
                                RichText::new("a rate above 0, like 25 or 30000/1001")
                                    .color(theme::colors().error),
                            );
                        }
                    });
                    if let Some(why) = rate_locked {
                        super::dialog::why(ui, why);
                    }
                });
                ui.end_row();
                if self.fps().is_some_and(Rational::has_drop_frame) {
                    ui.label("Timecode");
                    let drop = egui::Checkbox::new(&mut self.drop_frame, "Drop-frame");
                    ui.add_enabled(rate_enabled, drop);
                    ui.end_row();
                }
            });
    }
}

fn size_name((name, w, h): (&str, u32, u32)) -> String {
    format!("{name} {w} × {h}")
}

fn timecode_fields(t: &str) -> Option<(i64, i64, i64, i64)> {
    match TimeSpec::parse(t.trim()) {
        Ok(TimeSpec::Timecode(h, m, s, f, _)) => Some((h, m, s, f)),
        _ => None,
    }
}

fn is_standard(f: Rational) -> bool {
    STANDARD_RATES.contains(&(f.num(), f.den()))
}

fn rate_text(f: Rational) -> String {
    let d = f.decimal();
    if d.parse::<Rational>() == Ok(f) {
        d
    } else {
        f.to_string()
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct NewProject {
    choose: bool,
    format: Format,
    from: Option<OtioFile>,
}

#[derive(Debug, Clone)]
pub(super) struct OtioFile {
    otio: PathBuf,
    target: PathBuf,
    ours: bool,
    format: Format,
}

impl OtioFile {
    pub(super) fn read(otio: PathBuf) -> Result<Self, String> {
        use vidcut_core::Env;
        let file = crate::env::AvEnv::new()
            .open_timeline(&otio, None, false)
            .map_err(|e| e.message)?;
        let doc: Value = serde_json::from_str(&file.text)
            .map_err(|e| format!("{} isn't an OTIO file: {e}", file_name(&otio)))?;
        let t = vidcut_core::otio::import(&doc, None).map_err(|e| e.message)?;
        Ok(Self {
            target: otio.with_extension("vidcut"),
            ours: vidcut_core::otio::holds_project(&doc),
            format: Format {
                rate: rate_text(t.fps),
                ..Format::default()
            },
            otio,
        })
    }
}

pub(super) type Found = Arc<Mutex<Option<Result<OtioFile, String>>>>;

enum OpenOtio {
    Taken(OtioFile),
    SaveAs(OtioFile, Picked),
    Opening(OtioFile, Ask),
}

#[derive(Default)]
pub(super) struct ProjectUi {
    new: Option<NewProject>,
    settings: Option<(Format, Format)>,
    raw_profile: Option<vidcut_project::camera_raw::RawFormat>,
    pub(super) found: Found,
    otio: Option<OpenOtio>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

impl Workspace {
    pub(super) fn open_new_project(&mut self) {
        self.project_ui.new = Some(NewProject::default());
    }

    fn otio_next(&mut self, ctx: &egui::Context, f: OtioFile) {
        if f.target.exists() {
            self.project_ui.otio = Some(OpenOtio::Taken(f));
        } else if f.ours {
            self.open_otio(ctx, f, json!({}));
        } else {
            self.project_ui.new = Some(NewProject {
                choose: false,
                format: f.format.clone(),
                from: Some(f),
            });
        }
    }

    fn open_otio(&mut self, ctx: &egui::Context, f: OtioFile, format: Value) {
        let mut params = json!({ "path": f.otio, "save_as": f.target });
        if let (Some(p), Some(more)) = (params.as_object_mut(), format.as_object()) {
            p.extend(more.clone());
        }
        self.say(format!("Opening {}…", file_name(&f.otio)));
        let ask = Ask::send(&self.live, ctx, "project.open", params);
        self.project_ui.otio = Some(OpenOtio::Opening(f, ask));
    }

    fn open_otio_window(&mut self, ctx: &egui::Context) {
        let found = self
            .project_ui
            .found
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        match found {
            Some(Ok(f)) => self.otio_next(ctx, f),
            Some(Err(message)) => self.say(message),
            None => {}
        }
        let Some(state) = self.project_ui.otio.take() else {
            return;
        };
        self.project_ui.otio = match state {
            OpenOtio::Taken(f) => {
                let mut choice = None;
                let modal = egui::Modal::new(egui::Id::unique("otio-open-taken")).show(ctx, |ui| {
                    ui.label(format!(
                        "{} exists already. Open it, or save {} under another name.",
                        file_name(&f.target),
                        file_name(&f.otio)
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Open It").clicked() {
                            choice = Some(Some(true));
                        }
                        if ui.button("Save As…").clicked() {
                            choice = Some(Some(false));
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(None);
                        }
                    });
                });
                if choice.is_none() && super::workspace::escape_cancels(ctx, &modal) {
                    choice = Some(None);
                }
                match choice {
                    None => Some(OpenOtio::Taken(f)),
                    Some(None) => None,
                    Some(Some(true)) => {
                        self.send("project.open", json!({ "path": f.target }));
                        None
                    }
                    Some(Some(false)) => {
                        let dialogs = self.dialogs.clone();
                        let folder = f.target.parent().map(Path::to_path_buf).unwrap_or_default();
                        let name = file_name(&f.target);
                        let picked = Picked::ask(ctx, move || {
                            dialogs.save_file("Save the Project As", &folder, &name, &["vidcut"])
                        });
                        Some(OpenOtio::SaveAs(f, picked))
                    }
                }
            }
            OpenOtio::SaveAs(mut f, picked) => match picked.take() {
                None => Some(OpenOtio::SaveAs(f, picked)),
                Some(None) => None,
                Some(Some(mut path)) => {
                    if path.extension().is_none() {
                        path.set_extension("vidcut");
                    }
                    f.target = path;
                    self.otio_next(ctx, f);
                    self.project_ui.otio.take()
                }
            },
            OpenOtio::Opening(f, ask) => match ask.take() {
                None => Some(OpenOtio::Opening(f, ask)),
                Some(Ok(r)) => {
                    let warnings: Vec<String> = r.result["warnings"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|w| w.as_str().map(String::from))
                        .collect();
                    if !warnings.is_empty() {
                        self.show_import_warnings(file_name(&f.otio), warnings);
                    }
                    None
                }
                Some(Err(e)) => {
                    self.say(format!(
                        "Couldn't open {}: {}",
                        file_name(&f.otio),
                        e.message
                    ));
                    None
                }
            },
        };
    }

    pub(super) fn open_project_settings(&mut self) {
        if let Some(p) = self.project() {
            let now = Format::of(p);
            self.project_ui.settings = Some((now.clone(), now));
        }
    }

    pub(super) fn project_windows(&mut self, ctx: &egui::Context) {
        self.new_project_window(ctx);
        self.project_settings_window(ctx);
        self.open_otio_window(ctx);
    }

    fn new_project_window(&mut self, ctx: &egui::Context) {
        let Some(mut new) = self.project_ui.new.take() else {
            return;
        };
        let mut open = true;
        let mut cancel = false;
        let mut create = None;
        egui::Window::new("New Project")
            .collapsible(false)
            .resizable(false)
            .default_pos(near_center(ctx, 420.0, 200.0))
            .open(&mut open)
            .show(ctx, |ui| {
                let auto = match &new.from {
                    Some(f) => {
                        ui.label(format!(
                            "The project from {}, an OpenTimelineIO file from another editor:",
                            file_name(&f.otio)
                        ));
                        "Take the file's frame rate and start, and its first video's size"
                    }
                    None => "Take the format of the first video added",
                };
                ui.radio_value(&mut new.choose, false, auto);
                ui.radio_value(&mut new.choose, true, "Choose it now:");
                ui.add_enabled_ui(new.choose, |ui| {
                    ui.indent("format", |ui| new.format.edit(ui, None));
                });
                ui.label(
                    RichText::new("The frame rate can change until a timeline exists.")
                        .small()
                        .color(theme::colors().text_dim),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let ok = !new.choose || new.format.fps().is_some();
                    let button = if new.from.is_some() {
                        "Create"
                    } else {
                        "Create…"
                    };
                    if ui.add_enabled(ok, egui::Button::new(button)).clicked() {
                        let format = if new.choose {
                            let fps = new.format.fps().expect("checked");
                            let mut format = json!({
                                "fps": rate_text(fps),
                                "width": new.format.width,
                                "height": new.format.height,
                            });
                            if new.format.drop_frame() {
                                format["drop_frame"] = json!(true);
                            }
                            format
                        } else {
                            json!({})
                        };
                        create = Some(format);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if let Some(format) = create {
            match new.from {
                Some(f) => self.open_otio(ctx, f, format),
                None => self.pick_project(ctx, Some(format)),
            }
        } else if open && !cancel {
            self.project_ui.new = Some(new);
        }
    }

    fn project_settings_window(&mut self, ctx: &egui::Context) {
        let Some((mut format, was)) = self.project_ui.settings.take() else {
            return;
        };
        let Some(p) = self.project() else {
            return;
        };
        let empty = p.timelines.is_empty();
        let mut open = true;
        let mut cancel = false;
        let mut apply = None;
        let mut lut_action = None;
        let luts = &*self.snap.luts;
        let mut raw_profile = self
            .project_ui
            .raw_profile
            .unwrap_or(vidcut_project::camera_raw::RawFormat::CinemaDng);
        egui::Window::new("Project Settings")
            .collapsible(false)
            .resizable(false)
            .default_pos(near_center(ctx, 420.0, 160.0))
            .open(&mut open)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(560.0)
                    .show(ui, |ui| {
                        format.edit(ui, (!empty).then_some("only with no timelines"));
                        format.edit_scaling(ui);
                        lut_action = format.colors_grid(ui, Some(luts));
                        egui::CollapsingHeader::new("Camera Raw").show(ui, |ui| {
                            super::camera_raw::project_controls(
                                ui,
                                &mut format.camera_raw,
                                &mut raw_profile,
                            );
                        });
                        format.edit_ai(ui);
                        format.edit_dynamics(ui);
                        format.edit_layers(ui);
                        format.edit_loudness(ui);
                        format.edit_versions(ui);
                    });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let changes = changes(&format, &was);
                    let ok = format.fps().is_some()
                        && format.layers.iter().all(|n| !n.trim().is_empty())
                        && changes.as_object().is_some_and(|c| !c.is_empty());
                    if ui.add_enabled(ok, egui::Button::new("Apply")).clicked() {
                        apply = Some(changes);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        self.project_ui.raw_profile = Some(raw_profile);
        match lut_action {
            Some(LutAction::Update) => self.update_luts(),
            Some(LutAction::OpenFolder) => self.open_lut_folder(),
            None => {}
        }
        if let Some(changes) = apply {
            self.send_asking("project.set", changes);
        } else if open && !cancel {
            self.project_ui.settings = Some((format, was));
        }
    }
}

fn version_fields(names: &[String]) -> Vec<String> {
    let mut out = names.to_vec();
    out.resize(
        vidcut_edit::ops::grade_versions::VERSION_NAMES,
        String::new(),
    );
    out
}

fn changes(now: &Format, was: &Format) -> Value {
    let mut set = serde_json::Map::new();
    if (now.width, now.height) != (was.width, was.height) {
        set.insert("width".into(), json!(now.width));
        set.insert("height".into(), json!(now.height));
    }
    if let Some(f) = now.fps().filter(|&f| Some(f) != was.fps()) {
        set.insert("fps".into(), json!(f.to_string()));
    }
    if now.drop_frame() != was.drop_frame() {
        set.insert("drop_frame".into(), json!(now.drop_frame()));
    }
    if now.colors != was.colors {
        set.insert("timeline_colors".into(), json!(now.colors));
    }
    if now.output_colors != was.output_colors {
        set.insert("output_colors".into(), json!(now.output_colors));
    }
    if now.scaling != was.scaling {
        set.insert("scaling".into(), json!(now.scaling));
    }
    if now.resize_filter != was.resize_filter {
        set.insert("resize_filter".into(), json!(now.resize_filter));
    }
    if now.retime != was.retime {
        set.insert("retime".into(), json!(now.retime));
    }
    if now.upscaler != was.upscaler {
        set.insert("upscaler".into(), json!(now.upscaler));
    }
    if now.input_lut != was.input_lut {
        let path = now.input_lut.clone().unwrap_or_default();
        set.insert("input_lut".into(), json!(path));
    }
    if now.output_lut != was.output_lut {
        let path = now.output_lut.clone().unwrap_or_default();
        set.insert("output_lut".into(), json!(path));
    }
    if now.video_monitor_lut != was.video_monitor_lut {
        let path = now.video_monitor_lut.clone().unwrap_or_default();
        set.insert("video_monitor_lut".into(), json!(path));
    }
    let monitors = [
        (
            (&now.color_viewer_lut, &was.color_viewer_lut),
            ("color_viewer_lut", "color_viewer_follows"),
        ),
        (
            (&now.scopes_lut, &was.scopes_lut),
            ("scopes_lut", "scopes_follow"),
        ),
    ];
    for ((now, was), (lut, follows)) in monitors {
        if now == was {
            continue;
        }
        match now {
            MonitorLut::VideoMonitor => set.insert(follows.into(), json!(true)),
            MonitorLut::None => set.insert(lut.into(), json!("")),
            MonitorLut::File(path) => set.insert(lut.into(), json!(path)),
        };
    }
    if now.dynamics != was.dynamics {
        set.insert("dynamics_profile".into(), json!(now.dynamics));
    }
    if now.layers != was.layers {
        set.insert("node_stack_layers".into(), json!(now.layers));
    }
    if now.target_loudness != was.target_loudness {
        set.insert("target_loudness".into(), json!(now.target_loudness));
    }
    if now.loudness_scale != was.loudness_scale {
        set.insert("loudness_scale".into(), json!(now.loudness_scale));
    }
    if now.version_names != was.version_names {
        set.insert("version_names".into(), json!(now.version_names));
    }
    if now.remote_versions != was.remote_versions {
        set.insert("remote_versions".into(), json!(now.remote_versions));
    }
    if now.camera_raw != was.camera_raw {
        set.insert("camera_raw".into(), json!(now.camera_raw.whole()));
    }
    Value::Object(set)
}
