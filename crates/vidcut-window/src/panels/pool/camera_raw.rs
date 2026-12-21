use eframe::egui;
use vidcut_project::camera_raw::{
    BRAW_BLACK_LEVEL_RANGE, BRAW_CONTRAST_RANGE, BRAW_MIDPOINT_RANGE, BRAW_ROLLOFF_RANGE,
    BRAW_SATURATION_RANGE, BRAW_WHITE_LEVEL_RANGE, BrawChange, BrawColorSpace, BrawGamma,
    BrawLutSource, BrawSettings, CinemaDngChange, CinemaDngSettings, ClipCameraRaw,
    ClipDecodeQuality, ClipDecodeUsing, ClipRawChange, DNG_SHARPNESS_RANGE, DNG_SLIDER_RANGE,
    DngColorSpace, DngGamma, EXPOSURE_RANGE, KELVIN_RANGE, ProjectCameraRaw, ProjectDecodeUsing,
    ProjectRawChange, RawColorScience, RawDecodeQuality, RawFormat, RawInfo, ResolvedCameraRaw,
    ResolvedRawParams, TINT_RANGE, WhiteBalancePreset,
};

use crate::controls::dialog;
use crate::controls::number::Number;

#[derive(Default)]
pub(crate) struct ClipRawAction {
    pub(crate) changed: Option<ClipRawChange>,
    pub(crate) reset: bool,
    pub(crate) save_sidecar: bool,
    pub(crate) reload_sidecar: bool,
}

type MetaFlags<'a> = (&'a mut bool, &'a mut bool, &'a mut bool);

pub(crate) fn project_controls(
    ui: &mut egui::Ui,
    raw: &mut ProjectCameraRaw,
    profile: &mut RawFormat,
) {
    ui.horizontal(|ui| {
        ui.label("RAW Profile");
        dialog::switch(ui, |ui| {
            for f in RawFormat::ALL {
                ui.selectable_value(profile, f, f.title());
            }
        });
    });
    ui.add_space(4.0);
    match *profile {
        RawFormat::CinemaDng => {
            let d = &mut raw.cinema_dng;
            egui::Grid::new(ui.scope_id().with("proj-raw-dng-top"))
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    pick_row(
                        ui,
                        "Decode Quality",
                        "proj-dng-quality",
                        &mut d.decode_quality,
                        RawDecodeQuality::DNG_ALL,
                        |q| q.title(),
                    );
                    ui.label("Decode Using");
                    egui::ComboBox::from_id_salt("proj-dng-using")
                        .selected_text(d.decode_using.title(RawFormat::CinemaDng))
                        .show_ui(ui, |ui| {
                            for u in ProjectDecodeUsing::ALL {
                                ui.selectable_value(
                                    &mut d.decode_using,
                                    u,
                                    u.title(RawFormat::CinemaDng),
                                );
                            }
                        });
                    ui.end_row();
                });
            let editable = d.decode_using == ProjectDecodeUsing::Project;
            if editable {
                ui.add_space(4.0);
                let edits = dng_fields(
                    ui,
                    "proj-dng",
                    d.settings.clone().balanced(None),
                    true,
                    Some((
                        &mut d.exposure_from_metadata,
                        &mut d.color_temp_from_metadata,
                        &mut d.tint_from_metadata,
                    )),
                );
                if edits.is_some() {
                    let _ = d.change(&ProjectRawChange {
                        settings: edits,
                        ..Default::default()
                    });
                }
            }
        }
        RawFormat::BlackmagicRaw => {
            let b = &mut raw.blackmagic_raw;
            egui::Grid::new(ui.scope_id().with("proj-raw-braw-top"))
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    pick_row(
                        ui,
                        "Decode Quality",
                        "proj-braw-quality",
                        &mut b.decode_quality,
                        RawDecodeQuality::BRAW_ALL,
                        |q| q.title(),
                    );
                    ui.label("Decode Using");
                    egui::ComboBox::from_id_salt("proj-braw-using")
                        .selected_text(b.decode_using.title(RawFormat::BlackmagicRaw))
                        .show_ui(ui, |ui| {
                            for u in ProjectDecodeUsing::ALL {
                                ui.selectable_value(
                                    &mut b.decode_using,
                                    u,
                                    u.title(RawFormat::BlackmagicRaw),
                                );
                            }
                        });
                    ui.end_row();
                });
            let editable = b.decode_using == ProjectDecodeUsing::Project;
            if editable {
                ui.add_space(4.0);
                let edits = braw_fields(
                    ui,
                    "proj-braw",
                    b.settings.clone().balanced(None),
                    &[],
                    true,
                    Some((
                        &mut b.exposure_from_metadata,
                        &mut b.color_temp_from_metadata,
                        &mut b.tint_from_metadata,
                    )),
                );
                if edits.is_some() {
                    let _ = b.change(&ProjectRawChange {
                        settings: edits,
                        ..Default::default()
                    });
                }
            }
        }
    }
}

pub(crate) fn clip_controls(
    ui: &mut egui::Ui,
    salt: &str,
    project: &ProjectCameraRaw,
    clip: Option<&ClipCameraRaw>,
    info: &RawInfo,
    show_actions: bool,
) -> ClipRawAction {
    let mut action = ClipRawAction::default();
    let now = clip.cloned().unwrap_or_default();
    let mut edits = ClipRawChange::default();
    let resolved = ResolvedCameraRaw::resolve(project, clip, info, false);

    ui.horizontal(|ui| {
        ui.strong(info.format.title());
        if let Some(cam) = &info.camera {
            ui.label(cam);
        }
        if show_actions {
            if ui
                .add_enabled(clip.is_some(), egui::Button::new("Reset"))
                .clicked()
            {
                action.reset = true;
            }
            if info.format == RawFormat::BlackmagicRaw {
                if ui.button("Update Sidecar").clicked() {
                    action.save_sidecar = true;
                }
                if ui.button("Reload Sidecar").clicked() {
                    action.reload_sidecar = true;
                }
            }
        }
    });
    ui.add_space(4.0);

    egui::Grid::new(ui.scope_id().with((salt, "top")))
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Decode Quality");
            let qualities = match info.format {
                RawFormat::CinemaDng => ClipDecodeQuality::DNG_ALL.as_slice(),
                RawFormat::BlackmagicRaw => ClipDecodeQuality::BRAW_ALL.as_slice(),
            };
            let mut quality = now.decode_quality;
            dialog::pick(
                ui,
                (salt, "quality"),
                &mut quality,
                qualities.iter().copied(),
                |q| q.title(),
            );
            edits.decode_quality = (quality != now.decode_quality).then_some(quality);
            ui.end_row();

            ui.label("Decode Using");
            let mut using = now.decode_using;
            dialog::pick(ui, (salt, "using"), &mut using, ClipDecodeUsing::ALL, |u| {
                u.title(info.format)
            });
            edits.decode_using = (using != now.decode_using).then_some(using);
            ui.end_row();
        });

    ui.add_space(4.0);
    let editable = now.decode_using == ClipDecodeUsing::Clip;
    match resolved.params {
        ResolvedRawParams::CinemaDng(shown) => {
            let edited = dng_fields(ui, salt, shown, editable, None);
            edits.cinema_dng = edited.filter(|_| editable);
        }
        ResolvedRawParams::BlackmagicRaw(mut shown) => {
            if let Some(own) = now.blackmagic_raw.filter(|_| editable) {
                shown.iso = own.iso;
            }
            let edited = braw_fields(ui, salt, shown, &info.iso_list, editable, None);
            edits.blackmagic_raw = edited.filter(|_| editable);
        }
    }

    action.changed = (edits != ClipRawChange::default()).then_some(edits);
    action
}

fn dng_fields(
    ui: &mut egui::Ui,
    salt: &str,
    shown: CinemaDngSettings,
    editable: bool,
    meta: Option<MetaFlags<'_>>,
) -> Option<CinemaDngChange> {
    let mut edited = shown.clone();
    let s = &mut edited;
    ui.add_enabled_ui(editable, |ui| {
        egui::Grid::new(ui.scope_id().with((salt, "dng-grid")))
            .num_columns(2)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                pick_row(
                    ui,
                    "Color Science",
                    (salt, "dng-cs"),
                    &mut s.color_science,
                    RawColorScience::DNG_ALL,
                    |cs| cs.title(),
                );

                pick_row(
                    ui,
                    "White Balance",
                    (salt, "dng-wb"),
                    &mut s.white_balance,
                    WhiteBalancePreset::ALL,
                    |wb| wb.title(),
                );

                pick_row(
                    ui,
                    "Color Space",
                    (salt, "dng-space"),
                    &mut s.color_space,
                    DngColorSpace::ALL,
                    |cs| cs.title(),
                );

                pick_row(
                    ui,
                    "Gamma",
                    (salt, "dng-gamma"),
                    &mut s.gamma,
                    DngGamma::ALL,
                    |g| g.title(),
                );

                light_rows(ui, (&mut s.exposure, &mut s.color_temp, &mut s.tint), meta);
                switch_row(ui, "Highlight Recovery", &mut s.highlight_recovery);

                switch_row(ui, "Apply Pre Tone Curve", &mut s.apply_pre_tone_curve);

                ui.label("");
                ui.add_enabled(
                    !s.apply_pre_tone_curve,
                    egui::Checkbox::new(&mut s.apply_soft_clip, "Apply Soft Clip"),
                );
                ui.end_row();

                slider_row(ui, "Sharpness", &mut s.sharpness, DNG_SHARPNESS_RANGE, 0.5);
                slider_row(ui, "Highlights", &mut s.highlights, DNG_SLIDER_RANGE, 0.5);
                slider_row(ui, "Shadows", &mut s.shadows, DNG_SLIDER_RANGE, 0.5);
                slider_row(ui, "Color Boost", &mut s.color_boost, DNG_SLIDER_RANGE, 0.5);
                slider_row(ui, "Saturation", &mut s.saturation, DNG_SLIDER_RANGE, 0.5);
                slider_row(
                    ui,
                    "Midtone Detail",
                    &mut s.midtone_detail,
                    DNG_SLIDER_RANGE,
                    0.5,
                );
                slider_row(ui, "Lift", &mut s.lift, DNG_SLIDER_RANGE, 0.5);
                slider_row(ui, "Gain", &mut s.gain, DNG_SLIDER_RANGE, 0.5);
                slider_row(ui, "Contrast", &mut s.contrast, DNG_SLIDER_RANGE, 0.5);
            });
    });
    edited.edits_since(&shown)
}

fn braw_fields(
    ui: &mut egui::Ui,
    salt: &str,
    shown: BrawSettings,
    iso_list: &[u32],
    editable: bool,
    meta: Option<MetaFlags<'_>>,
) -> Option<BrawChange> {
    let mut edited = shown.clone();
    let s = &mut edited;
    ui.add_enabled_ui(editable, |ui| {
        egui::Grid::new(ui.scope_id().with((salt, "braw-grid")))
            .num_columns(2)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                pick_row(
                    ui,
                    "Color Science",
                    (salt, "braw-cs"),
                    &mut s.color_science,
                    RawColorScience::BRAW_ALL,
                    |cs| cs.title(),
                );

                pick_row(
                    ui,
                    "White Balance",
                    (salt, "braw-wb"),
                    &mut s.white_balance,
                    WhiteBalancePreset::ALL,
                    |wb| wb.title(),
                );

                pick_row(
                    ui,
                    "Color Space",
                    (salt, "braw-space"),
                    &mut s.color_space,
                    BrawColorSpace::ALL,
                    |cs| cs.title(),
                );

                pick_row(
                    ui,
                    "Gamma",
                    (salt, "braw-gamma"),
                    &mut s.gamma,
                    BrawGamma::ALL,
                    |g| g.title(),
                );

                ui.label("ISO");
                let iso_choices: &[u32] = if iso_list.is_empty() {
                    &[100, 200, 400, 800, 1250, 1600, 3200, 6400]
                } else {
                    iso_list
                };
                let iso_label = s
                    .iso
                    .map_or_else(|| "Camera Metadata".to_string(), |n| n.to_string());
                egui::ComboBox::from_id_salt((salt, "braw-iso"))
                    .selected_text(iso_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut s.iso, None, "Camera Metadata");
                        for &iso in iso_choices {
                            ui.selectable_value(&mut s.iso, Some(iso), iso.to_string());
                        }
                    });
                ui.end_row();

                light_rows(ui, (&mut s.exposure, &mut s.color_temp, &mut s.tint), meta);
                switch_row(ui, "Highlight Recovery", &mut s.highlight_recovery);

                switch_row(ui, "Gamut Compression", &mut s.gamut_compression);

                ui.label("Apply LUT");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut s.apply_lut, "");
                    ui.add_enabled_ui(s.apply_lut, |ui| {
                        dialog::switch(ui, |ui| {
                            for src in BrawLutSource::ALL {
                                ui.selectable_value(&mut s.lut_source, src, src.title());
                            }
                        });
                    });
                });
                ui.end_row();

                if s.gamma.is_custom() {
                    slider_row(
                        ui,
                        "Saturation",
                        &mut s.saturation,
                        BRAW_SATURATION_RANGE,
                        0.02,
                    );
                    slider_row(ui, "Contrast", &mut s.contrast, BRAW_CONTRAST_RANGE, 0.02);
                    slider_row(ui, "Midpoint", &mut s.midpoint, BRAW_MIDPOINT_RANGE, 0.01);
                    slider_row(
                        ui,
                        "Highlight Rolloff",
                        &mut s.highlight_rolloff,
                        BRAW_ROLLOFF_RANGE,
                        0.02,
                    );
                    slider_row(
                        ui,
                        "Shadow Rolloff",
                        &mut s.shadow_rolloff,
                        BRAW_ROLLOFF_RANGE,
                        0.02,
                    );
                    slider_row(
                        ui,
                        "White Level",
                        &mut s.white_level,
                        BRAW_WHITE_LEVEL_RANGE,
                        0.02,
                    );
                    slider_row(
                        ui,
                        "Black Level",
                        &mut s.black_level,
                        BRAW_BLACK_LEVEL_RANGE,
                        0.02,
                    );
                    switch_row(ui, "Use Video Black Level", &mut s.use_video_black_level);
                }
            });
    });
    edited.edits_since(&shown)
}

fn light_rows(
    ui: &mut egui::Ui,
    (exposure, color_temp, tint): (&mut f64, &mut f64, &mut f64),
    meta: Option<MetaFlags<'_>>,
) {
    let (of_exposure, of_temp, of_tint) = match meta {
        Some((e, c, t)) => (Some(e), Some(c), Some(t)),
        None => (None, None, None),
    };
    let exposure = Number::new(exposure)
        .range(EXPOSURE_RANGE)
        .speed(0.05)
        .fixed_decimals(2);
    metered_row(ui, "Exposure", exposure, of_exposure);
    let color_temp = Number::new(color_temp)
        .range(KELVIN_RANGE)
        .speed(25.0)
        .fixed_decimals(0)
        .suffix(" K");
    metered_row(ui, "Color Temp", color_temp, of_temp);
    let tint = Number::new(tint)
        .range(TINT_RANGE)
        .speed(0.5)
        .fixed_decimals(1);
    metered_row(ui, "Tint", tint, of_tint);
}

fn metered_row(ui: &mut egui::Ui, label: &str, number: Number<'_>, from_camera: Option<&mut bool>) {
    ui.label(label);
    ui.horizontal(|ui| {
        ui.add_enabled(from_camera.as_ref().is_none_or(|on| !**on), number);
        if let Some(on) = from_camera {
            ui.checkbox(on, "Use Camera Metadata");
        }
    });
    ui.end_row();
}

fn switch_row(ui: &mut egui::Ui, label: &str, on: &mut bool) {
    ui.label("");
    ui.checkbox(on, label);
    ui.end_row();
}

fn pick_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    id: impl egui::AsIdSalt,
    value: &mut T,
    all: impl IntoIterator<Item = T>,
    name: impl Fn(T) -> &'static str,
) {
    ui.label(label);
    dialog::pick(ui, id, value, all, name);
    ui.end_row();
}

fn slider_row(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) {
    ui.label(name);
    ui.add(
        Number::new(value)
            .range(range)
            .speed(speed)
            .fixed_decimals(2),
    );
    ui.end_row();
}
