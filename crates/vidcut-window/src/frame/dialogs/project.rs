use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use vidcut_project::model::SheetId;

use eframe::egui::{self, RichText};
use vidcut_commands::{Envelope, ProjectCommand, ProjectOpen, ProjectSet, Request, TimelineFormat};
use vidcut_project::Project;
use vidcut_project::luts::LutList;
use vidcut_project::model::{
    DynamicsProfile, LoudnessScale, MonitorLut, OutputColors, ProjectRetime, ProjectUpscaler,
    ResizeFilter, Scaling, TimelineColors, TimelineSettings, TimelineSpace,
};
use vidcut_project::time::{Rational, STANDARD_RATES, TimeSpec};

use crate::bridge;
use crate::controls::dialog::near_center;
use crate::controls::number::Number;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use crate::panels::export::{Ask, Picked};
use vidcut_project::lookup;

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
pub(crate) struct Format {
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
    fn of(p: &Project, sheet_id: &SheetId) -> Self {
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
            auto: bridge::ask().auto_colors(p, sheet_id),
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

    pub(crate) fn of_timeline(
        p: &Project,
        sheet_id: &SheetId,
        own: TimelineSettings,
        start_tc: Option<i64>,
    ) -> Self {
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
            ..Self::of(p, sheet_id)
        }
    }

    pub(crate) fn with_start_of(self, other: &Self) -> Self {
        Self {
            start: other.start.clone(),
            ..self
        }
    }

    pub(crate) fn own_format(&self) -> Option<TimelineFormat> {
        let fps = self.fps()?;
        Some(TimelineFormat {
            fps: Some(fps),
            width: Some(self.width),
            height: Some(self.height),
            drop_frame: Some(self.drop_frame()),
            timeline_colors: Some(self.colors),
            output_colors: Some(self.output_colors),
            scaling: Some(self.scaling),
            resize_filter: Some(self.resize_filter),
        })
    }

    pub(crate) fn own_format_changes(&self, was: &Self) -> TimelineFormat {
        let mut set = TimelineFormat::default();
        if (self.width, self.height) != (was.width, was.height) {
            set.width = Some(self.width);
            set.height = Some(self.height);
        }
        if let Some(f) = self.fps().filter(|&f| Some(f) != was.fps()) {
            set.fps = Some(f);
        }
        if self.drop_frame() != was.drop_frame() {
            set.drop_frame = Some(self.drop_frame());
        }
        if self.colors != was.colors {
            set.timeline_colors = Some(self.colors);
        }
        if self.output_colors != was.output_colors {
            set.output_colors = Some(self.output_colors);
        }
        if self.scaling != was.scaling {
            set.scaling = Some(self.scaling);
        }
        if self.resize_filter != was.resize_filter {
            set.resize_filter = Some(self.resize_filter);
        }
        set
    }

    pub(crate) fn edit_scaling(&mut self, ui: &mut egui::Ui) {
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
        use crate::panels::inspector::upscale::{
            PROJECT_UPSCALERS, label_of, project_upscaler_text,
        };
        egui::Grid::new(ui.scope_id().with("ai"))
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let label = ui.label("Retime Process");
                let text = crate::panels::timeline::retime_process::project_text;
                egui::ComboBox::from_id_salt("project retime")
                    .selected_text(text(self.retime))
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        for r in crate::panels::timeline::retime_process::PROJECT_PROCESSES {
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
                crate::controls::dialog::switch(ui, |ui| {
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
                    crate::controls::dialog::switch(ui, |ui| {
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
                        for n in 1..=lookup::grade::NODE_STACK_LAYERS {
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

    pub(crate) fn edit_colors(&mut self, ui: &mut egui::Ui) {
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
                    let (r, pick) = crate::panels::library::luts::combo(
                        ui,
                        row.name(),
                        list,
                        now.as_deref(),
                        240.0,
                    );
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
                    let (r, pick) =
                        crate::panels::library::luts::monitor_combo(ui, name, list, now, 240.0);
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

    pub(crate) fn fps(&self) -> Option<Rational> {
        self.rate.trim().parse().ok()
    }

    fn drop_frame(&self) -> bool {
        self.drop_frame && self.fps().is_some_and(Rational::has_drop_frame)
    }

    pub(crate) fn start(&self) -> Option<&str> {
        let t = self.start.trim();
        matches!(TimeSpec::parse(t), Ok(TimeSpec::Timecode(..))).then_some(t)
    }

    pub(crate) fn same_start(&self, was: &Self) -> bool {
        self.start().and_then(timecode_fields) == was.start().and_then(timecode_fields)
    }

    pub(crate) fn edit_start(&mut self, ui: &mut egui::Ui) {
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

    pub(crate) fn edit(&mut self, ui: &mut egui::Ui) {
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
                    let r = ui.add(egui::TextEdit::singleline(&mut self.rate).desired_width(90.0));
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Frame rate value")
                    });
                    if current.is_none() {
                        ui.label(
                            RichText::new("a rate above 0, like 25 or 30000/1001")
                                .color(theme::colors().error),
                        );
                    }
                });
                ui.end_row();
                if self.fps().is_some_and(Rational::has_drop_frame) {
                    ui.label("Timecode");
                    ui.checkbox(&mut self.drop_frame, "Drop-frame");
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
        let t = bridge::ask().otio_file(&otio).map_err(|e| e.message)?;
        Ok(Self {
            target: otio.with_extension("vidcut"),
            ours: t.ours,
            format: Format {
                rate: rate_text(t.fps),
                ..Format::default()
            },
            otio,
        })
    }
}

pub(super) type Found = Arc<Mutex<Option<Result<OtioFile, String>>>>;

#[derive(Clone, Default)]
pub(crate) struct NewFormat {
    fps: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    drop_frame: Option<bool>,
}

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
    picking: Option<(Option<NewFormat>, Picked)>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

impl Workspace {
    fn otio_next(&mut self, ctx: &egui::Context, f: OtioFile) {
        if f.target.exists() {
            self.dialogs.project.otio = Some(OpenOtio::Taken(f));
        } else if f.ours {
            self.open_otio(ctx, f, NewFormat::default());
        } else {
            self.dialogs.project.new = Some(NewProject {
                choose: false,
                format: f.format.clone(),
                from: Some(f),
            });
        }
    }

    fn open_otio(&mut self, ctx: &egui::Context, f: OtioFile, format: NewFormat) {
        let mut open = ProjectOpen::new(f.otio.clone());
        open.save_as = Some(f.target.clone());
        open.fps = format.fps;
        open.width = format.width;
        open.height = format.height;
        open.drop_frame = format.drop_frame;
        self.say(format!("Opening {}…", file_name(&f.otio)));
        let ask = Ask::send_request(
            &self.live,
            ctx,
            Request::Project(ProjectCommand::ProjectOpen(open)),
        );
        self.dialogs.project.otio = Some(OpenOtio::Opening(f, ask));
    }

    fn open_otio_window(&mut self, ctx: &egui::Context) {
        if let Some((new, picked)) = self.dialogs.project.picking.take() {
            match picked.take() {
                None => self.dialogs.project.picking = Some((new, picked)),
                Some(None) => {}
                Some(Some(mut path)) => {
                    use crate::controls::folders::Kind;
                    let folders = &self.desk.folders;
                    if new.is_none() && vidcut_project::lookup::timelines::is_timeline_file(&path) {
                        folders.remember(Kind::Projects, &path);
                        let file = crate::frame::dialogs::project::OtioFile::read(path);
                        *self
                            .dialogs
                            .project
                            .found
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(file);
                        ctx.request_repaint();
                    } else {
                        let open = if let Some(format) = new {
                            let force = path.extension().is_some();
                            if path.extension().is_none() {
                                path.set_extension("vidcut");
                            }
                            let mut open = ProjectOpen::new(path.clone());
                            open.create = true;
                            open.force = force;
                            open.fps = format.fps;
                            open.width = format.width;
                            open.height = format.height;
                            open.drop_frame = format.drop_frame;
                            open
                        } else {
                            ProjectOpen::new(path.clone())
                        };
                        folders.remember(Kind::Projects, &path);
                        self.live.send(Envelope::new(Request::Project(
                            ProjectCommand::ProjectOpen(open),
                        )));
                    }
                }
            }
        }
        let found = self
            .dialogs
            .project
            .found
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        match found {
            Some(Ok(f)) => self.otio_next(ctx, f),
            Some(Err(message)) => self.say(message),
            None => {}
        }
        let Some(state) = self.dialogs.project.otio.take() else {
            return;
        };
        self.dialogs.project.otio = match state {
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
                if choice.is_none() && crate::frame::workspace::escape_cancels(ctx, &modal) {
                    choice = Some(None);
                }
                match choice {
                    None => Some(OpenOtio::Taken(f)),
                    Some(None) => None,
                    Some(Some(true)) => {
                        self.send_request(Request::Project(ProjectCommand::ProjectOpen(
                            ProjectOpen::new(f.target),
                        )));
                        None
                    }
                    Some(Some(false)) => {
                        let dialogs = self.desk.pickers.clone();
                        let folder = f.target.parent().map(Path::to_path_buf).unwrap_or_default();
                        let name = file_name(&f.target);
                        let picked = Picked::ask(
                            ctx,
                            dialogs.save_file("Save the Project As", &folder, &name, &["vidcut"]),
                        );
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
                    self.dialogs.project.otio.take()
                }
            },
            OpenOtio::Opening(f, ask) => match ask.take() {
                None => Some(OpenOtio::Opening(f, ask)),
                Some(Ok(r)) => {
                    let warnings = r.result.warning_messages().to_vec();
                    if !warnings.is_empty() {
                        self.export
                            .show_import_warnings(file_name(&f.otio), warnings);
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

    pub(crate) fn open_project_settings(&mut self, sheet_id: &SheetId) {
        if let Some(p) = self.project() {
            let now = Format::of(p, sheet_id);
            self.dialogs.project.settings = Some((now.clone(), now));
        }
    }

    pub(crate) fn project_windows(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        self.new_project_window(ctx);
        self.project_settings_window(sheet_id, ctx);
        self.open_otio_window(ctx);
    }

    fn new_project_window(&mut self, ctx: &egui::Context) {
        let Some(mut new) = self.dialogs.project.new.take() else {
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
                    ui.indent("format", |ui| new.format.edit(ui));
                });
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
                            NewFormat {
                                fps: Some(rate_text(fps)),
                                width: Some(new.format.width),
                                height: Some(new.format.height),
                                drop_frame: new.format.drop_frame().then_some(true),
                            }
                        } else {
                            NewFormat::default()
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
            self.dialogs.project.new = Some(new);
        }
    }

    fn project_settings_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some((mut format, was)) = self.dialogs.project.settings.take() else {
            return;
        };
        if self.project().is_none() {
            return;
        }
        let mut open = true;
        let mut cancel = false;
        let mut apply = None;
        let mut lut_action = None;
        let luts = &*self.snap.luts;
        let mut raw_profile = self
            .dialogs
            .project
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
                        format.edit(ui);
                        format.edit_scaling(ui);
                        lut_action = format.colors_grid(ui, Some(luts));
                        egui::CollapsingHeader::new("Camera Raw").show(ui, |ui| {
                            crate::panels::pool::camera_raw::project_controls(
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
                        && changes != ProjectSet::default();
                    if ui.add_enabled(ok, egui::Button::new("Apply")).clicked() {
                        apply = Some(changes);
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        self.dialogs.project.raw_profile = Some(raw_profile);
        match lut_action {
            Some(LutAction::Update) => self.update_luts(),
            Some(LutAction::OpenFolder) => self.open_lut_folder(),
            None => {}
        }
        if let Some(changes) = apply {
            self.send_asking_request(
                sheet_id,
                Request::Project(ProjectCommand::ProjectSet(changes)),
            );
        } else if open && !cancel {
            self.dialogs.project.settings = Some((format, was));
        }
    }

    pub(crate) fn start_screen(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.label(RichText::new("vidcut").size(36.0).strong());
            ui.label(RichText::new("a scriptable video editor").color(theme::colors().text_dim));
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 260.0).max(0.0) / 2.0);
                if ui.button("New Project…").clicked() {
                    self.dialogs.open_new_project();
                }
                if ui.button("Open Project…").clicked() {
                    self.pick_project(ui.ctx(), None);
                }
            });
            if !self.dialogs.recent.is_empty() {
                ui.add_space(24.0);
                ui.label(RichText::new("Recent").color(theme::colors().text_dim));
                for p in self.dialogs.recent.clone() {
                    if ui.link(p.display().to_string()).clicked() {
                        self.send_request(Request::Project(ProjectCommand::ProjectOpen(
                            ProjectOpen::new(p),
                        )));
                    }
                }
            }
        });
    }

    pub(crate) fn pick_project(&mut self, ctx: &egui::Context, new: Option<NewFormat>) {
        use crate::controls::folders::Kind;
        let folder = self
            .desk
            .folders
            .get(Kind::Projects)
            .or_else(|| self.project_folder())
            .or_else(|| {
                self.dialogs
                    .recent
                    .first()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
            })
            .unwrap_or_default();
        let fut = if new.is_some() {
            self.desk
                .pickers
                .save_file("New Project", &folder, "untitled.vidcut", &["vidcut"])
        } else {
            self.desk
                .pickers
                .pick_file("Open Project", &folder, &["vidcut", "otio", "otioz"])
        };
        self.dialogs.project.picking = Some((new, Picked::ask(ctx, fut)));
    }
}

fn version_fields(names: &[String]) -> Vec<String> {
    let mut out = names.to_vec();
    out.resize(lookup::grade_versions::VERSION_NAMES, String::new());
    out
}

fn changes(now: &Format, was: &Format) -> ProjectSet {
    let mut set = ProjectSet::default();
    if (now.width, now.height) != (was.width, was.height) {
        set.width = Some(now.width);
        set.height = Some(now.height);
    }
    if let Some(f) = now.fps().filter(|&f| Some(f) != was.fps()) {
        set.fps = Some(f);
    }
    if now.drop_frame() != was.drop_frame() {
        set.drop_frame = Some(now.drop_frame());
    }
    if now.colors != was.colors {
        set.timeline_colors = Some(now.colors);
    }
    if now.output_colors != was.output_colors {
        set.output_colors = Some(now.output_colors);
    }
    if now.scaling != was.scaling {
        set.scaling = Some(now.scaling);
    }
    if now.resize_filter != was.resize_filter {
        set.resize_filter = Some(now.resize_filter);
    }
    if now.retime != was.retime {
        set.retime = Some(now.retime);
    }
    if now.upscaler != was.upscaler {
        set.upscaler = Some(now.upscaler);
    }
    if now.input_lut != was.input_lut {
        set.input_lut = Some(now.input_lut.clone().unwrap_or_default());
    }
    if now.output_lut != was.output_lut {
        set.output_lut = Some(now.output_lut.clone().unwrap_or_default());
    }
    if now.video_monitor_lut != was.video_monitor_lut {
        set.video_monitor_lut = Some(now.video_monitor_lut.clone().unwrap_or_default());
    }
    if now.color_viewer_lut != was.color_viewer_lut {
        match &now.color_viewer_lut {
            MonitorLut::VideoMonitor => set.color_viewer_follows = true,
            MonitorLut::None => set.color_viewer_lut = Some(PathBuf::new()),
            MonitorLut::File(path) => set.color_viewer_lut = Some(path.clone()),
        }
    }
    if now.scopes_lut != was.scopes_lut {
        match &now.scopes_lut {
            MonitorLut::VideoMonitor => set.scopes_follow = true,
            MonitorLut::None => set.scopes_lut = Some(PathBuf::new()),
            MonitorLut::File(path) => set.scopes_lut = Some(path.clone()),
        }
    }
    if now.dynamics != was.dynamics {
        set.dynamics_profile = Some(now.dynamics);
    }
    if now.layers != was.layers {
        set.node_stack_layers = Some(now.layers.clone());
    }
    if now.target_loudness != was.target_loudness {
        set.target_loudness = Some(now.target_loudness);
    }
    if now.loudness_scale != was.loudness_scale {
        set.loudness_scale = Some(now.loudness_scale);
    }
    if now.version_names != was.version_names {
        set.version_names = Some(now.version_names.clone());
    }
    if now.remote_versions != was.remote_versions {
        set.remote_versions = Some(now.remote_versions);
    }
    if now.camera_raw != was.camera_raw {
        set.camera_raw = Some(Box::new(now.camera_raw.whole()));
    }
    set
}

impl crate::frame::dialogs::DialogsUi {
    pub(crate) fn open_new_project(&mut self) {
        self.project.new = Some(NewProject::default());
    }
}
