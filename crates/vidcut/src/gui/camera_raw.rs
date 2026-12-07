use eframe::egui;
use vidcut_core::camera_raw::{
    BRAW_BLACK_LEVEL_RANGE, BRAW_CONTRAST_RANGE, BRAW_MIDPOINT_RANGE, BRAW_ROLLOFF_RANGE,
    BRAW_SATURATION_RANGE, BRAW_WHITE_LEVEL_RANGE, BrawColorSpace, BrawGamma, BrawLutSource,
    BrawSettings, CinemaDngSettings, ClipCameraRaw, ClipDecodeQuality, ClipDecodeUsing,
    DNG_SHARPNESS_RANGE, DNG_SLIDER_RANGE, DngColorSpace, DngGamma, EXPOSURE_RANGE, KELVIN_RANGE,
    ProjectCameraRaw, ProjectDecodeUsing, RawColorScience, RawDecodeQuality, RawFormat, RawInfo,
    ResolvedCameraRaw, ResolvedRawParams, TINT_RANGE, WhiteBalancePreset,
};

use super::dialog;

#[derive(Default)]
pub(super) struct ClipRawAction {
    pub(super) changed: Option<ClipCameraRaw>,
    pub(super) reset: bool,
    pub(super) save_sidecar: bool,
    pub(super) reload_sidecar: bool,
}

type MetaFlags<'a> = (&'a mut bool, &'a mut bool, &'a mut bool);

pub(super) fn project_controls(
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
                    ui.label("Decode Quality");
                    egui::ComboBox::from_id_salt("proj-dng-quality")
                        .selected_text(d.decode_quality.title())
                        .show_ui(ui, |ui| {
                            for q in RawDecodeQuality::DNG_ALL {
                                ui.selectable_value(&mut d.decode_quality, q, q.title());
                            }
                        });
                    ui.end_row();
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
                let _ = dng_fields(
                    ui,
                    "proj-dng",
                    &mut d.settings,
                    true,
                    Some((
                        &mut d.exposure_from_metadata,
                        &mut d.color_temp_from_metadata,
                        &mut d.tint_from_metadata,
                    )),
                );
            }
        }
        RawFormat::BlackmagicRaw => {
            let b = &mut raw.blackmagic_raw;
            egui::Grid::new(ui.scope_id().with("proj-raw-braw-top"))
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Decode Quality");
                    egui::ComboBox::from_id_salt("proj-braw-quality")
                        .selected_text(b.decode_quality.title())
                        .show_ui(ui, |ui| {
                            for q in RawDecodeQuality::BRAW_ALL {
                                ui.selectable_value(&mut b.decode_quality, q, q.title());
                            }
                        });
                    ui.end_row();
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
                let _ = braw_fields(
                    ui,
                    "proj-braw",
                    &mut b.settings,
                    &[],
                    true,
                    Some((
                        &mut b.exposure_from_metadata,
                        &mut b.color_temp_from_metadata,
                        &mut b.tint_from_metadata,
                    )),
                );
            }
        }
    }
}

pub(super) fn clip_controls(
    ui: &mut egui::Ui,
    salt: &str,
    project: &ProjectCameraRaw,
    clip: Option<&ClipCameraRaw>,
    info: &RawInfo,
    show_actions: bool,
) -> ClipRawAction {
    let mut action = ClipRawAction::default();
    let mut state = clip.cloned().unwrap_or_default();
    let before = state.clone();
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
            egui::ComboBox::from_id_salt((salt, "quality"))
                .selected_text(state.decode_quality.title())
                .show_ui(ui, |ui| {
                    for &q in qualities {
                        ui.selectable_value(&mut state.decode_quality, q, q.title());
                    }
                });
            ui.end_row();

            ui.label("Decode Using");
            let prev_using = state.decode_using;
            egui::ComboBox::from_id_salt((salt, "using"))
                .selected_text(state.decode_using.title(info.format))
                .show_ui(ui, |ui| {
                    for u in ClipDecodeUsing::ALL {
                        ui.selectable_value(&mut state.decode_using, u, u.title(info.format));
                    }
                });
            if state.decode_using == ClipDecodeUsing::Clip && prev_using != ClipDecodeUsing::Clip {
                match &resolved.params {
                    ResolvedRawParams::CinemaDng(s) => {
                        state.cinema_dng.get_or_insert_with(|| s.clone());
                    }
                    ResolvedRawParams::BlackmagicRaw(s) => {
                        state.blackmagic_raw.get_or_insert_with(|| s.clone());
                    }
                }
            }
            ui.end_row();
        });

    ui.add_space(4.0);
    let editable = state.decode_using == ClipDecodeUsing::Clip;
    match resolved.params {
        ResolvedRawParams::CinemaDng(mut shown) => {
            if editable {
                shown = state.cinema_dng.clone().unwrap_or(shown);
            }
            let edited = dng_fields(ui, salt, &mut shown, editable, None);
            if editable && edited {
                state.cinema_dng = Some(shown);
            }
        }
        ResolvedRawParams::BlackmagicRaw(mut shown) => {
            if editable {
                shown = state.blackmagic_raw.clone().unwrap_or(shown);
            }
            let edited = braw_fields(ui, salt, &mut shown, &info.iso_list, editable, None);
            if editable && edited {
                state.blackmagic_raw = Some(shown);
            }
        }
    }

    if state != before {
        action.changed = Some(state);
    }
    action
}

fn dng_fields(
    ui: &mut egui::Ui,
    salt: &str,
    s: &mut CinemaDngSettings,
    editable: bool,
    meta: Option<MetaFlags<'_>>,
) -> bool {
    let before = s.clone();
    let mut meta = meta;
    ui.add_enabled_ui(editable, |ui| {
        egui::Grid::new(ui.scope_id().with((salt, "dng-grid")))
            .num_columns(2)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                ui.label("Color Science");
                egui::ComboBox::from_id_salt((salt, "dng-cs"))
                    .selected_text(s.color_science.title())
                    .show_ui(ui, |ui| {
                        for cs in RawColorScience::DNG_ALL {
                            ui.selectable_value(&mut s.color_science, cs, cs.title());
                        }
                    });
                ui.end_row();

                ui.label("White Balance");
                egui::ComboBox::from_id_salt((salt, "dng-wb"))
                    .selected_text(s.white_balance.title())
                    .show_ui(ui, |ui| {
                        for wb in WhiteBalancePreset::ALL {
                            if ui
                                .selectable_value(&mut s.white_balance, wb, wb.title())
                                .changed()
                                && let Some((k, t)) = wb.kelvin_tint(RawFormat::CinemaDng)
                            {
                                s.color_temp = k;
                                s.tint = t;
                            }
                        }
                    });
                ui.end_row();

                ui.label("Color Space");
                egui::ComboBox::from_id_salt((salt, "dng-space"))
                    .selected_text(s.color_space.title())
                    .show_ui(ui, |ui| {
                        for cs in DngColorSpace::ALL {
                            ui.selectable_value(&mut s.color_space, cs, cs.title());
                        }
                    });
                ui.end_row();

                ui.label("Gamma");
                egui::ComboBox::from_id_salt((salt, "dng-gamma"))
                    .selected_text(s.gamma.title())
                    .show_ui(ui, |ui| {
                        for g in DngGamma::ALL {
                            ui.selectable_value(&mut s.gamma, g, g.title());
                        }
                    });
                ui.end_row();

                ui.label("Exposure");
                ui.horizontal(|ui| {
                    let from_meta = meta.as_ref().is_some_and(|m| *m.0);
                    ui.add_enabled(
                        !from_meta,
                        egui::DragValue::new(&mut s.exposure)
                            .range(EXPOSURE_RANGE)
                            .speed(0.05)
                            .fixed_decimals(2),
                    );
                    if let Some((flag, _, _)) = meta.as_mut() {
                        ui.checkbox(flag, "Use Camera Metadata");
                    }
                });
                ui.end_row();

                ui.label("Color Temp");
                ui.horizontal(|ui| {
                    let from_meta = meta.as_ref().is_some_and(|m| *m.1);
                    if ui
                        .add_enabled(
                            !from_meta,
                            egui::DragValue::new(&mut s.color_temp)
                                .range(KELVIN_RANGE)
                                .speed(25.0)
                                .fixed_decimals(0)
                                .suffix(" K"),
                        )
                        .changed()
                    {
                        s.white_balance = WhiteBalancePreset::Custom;
                    }
                    if let Some((_, flag, _)) = meta.as_mut() {
                        ui.checkbox(flag, "Use Camera Metadata");
                    }
                });
                ui.end_row();

                ui.label("Tint");
                ui.horizontal(|ui| {
                    let from_meta = meta.as_ref().is_some_and(|m| *m.2);
                    if ui
                        .add_enabled(
                            !from_meta,
                            egui::DragValue::new(&mut s.tint)
                                .range(TINT_RANGE)
                                .speed(0.5)
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        s.white_balance = WhiteBalancePreset::Custom;
                    }
                    if let Some((_, _, flag)) = meta.as_mut() {
                        ui.checkbox(flag, "Use Camera Metadata");
                    }
                });
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut s.highlight_recovery, "Highlight Recovery");
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut s.apply_pre_tone_curve, "Apply Pre Tone Curve");
                ui.end_row();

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
    *s != before
}

fn braw_fields(
    ui: &mut egui::Ui,
    salt: &str,
    s: &mut BrawSettings,
    iso_list: &[u32],
    editable: bool,
    meta: Option<MetaFlags<'_>>,
) -> bool {
    let before = s.clone();
    let mut meta = meta;
    ui.add_enabled_ui(editable, |ui| {
        egui::Grid::new(ui.scope_id().with((salt, "braw-grid")))
            .num_columns(2)
            .spacing([12.0, 5.0])
            .show(ui, |ui| {
                ui.label("Color Science");
                egui::ComboBox::from_id_salt((salt, "braw-cs"))
                    .selected_text(s.color_science.title())
                    .show_ui(ui, |ui| {
                        for cs in RawColorScience::BRAW_ALL {
                            ui.selectable_value(&mut s.color_science, cs, cs.title());
                        }
                    });
                ui.end_row();

                ui.label("White Balance");
                egui::ComboBox::from_id_salt((salt, "braw-wb"))
                    .selected_text(s.white_balance.title())
                    .show_ui(ui, |ui| {
                        for wb in WhiteBalancePreset::ALL {
                            if ui
                                .selectable_value(&mut s.white_balance, wb, wb.title())
                                .changed()
                                && let Some((k, t)) = wb.kelvin_tint(RawFormat::BlackmagicRaw)
                            {
                                s.color_temp = k;
                                s.tint = t;
                            }
                        }
                    });
                ui.end_row();

                ui.label("Color Space");
                egui::ComboBox::from_id_salt((salt, "braw-space"))
                    .selected_text(s.color_space.title())
                    .show_ui(ui, |ui| {
                        for cs in BrawColorSpace::ALL {
                            ui.selectable_value(&mut s.color_space, cs, cs.title());
                        }
                    });
                ui.end_row();

                ui.label("Gamma");
                egui::ComboBox::from_id_salt((salt, "braw-gamma"))
                    .selected_text(s.gamma.title())
                    .show_ui(ui, |ui| {
                        for g in BrawGamma::ALL {
                            ui.selectable_value(&mut s.gamma, g, g.title());
                        }
                    });
                ui.end_row();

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

                ui.label("Exposure");
                ui.horizontal(|ui| {
                    let from_meta = meta.as_ref().is_some_and(|m| *m.0);
                    ui.add_enabled(
                        !from_meta,
                        egui::DragValue::new(&mut s.exposure)
                            .range(EXPOSURE_RANGE)
                            .speed(0.05)
                            .fixed_decimals(2),
                    );
                    if let Some((flag, _, _)) = meta.as_mut() {
                        ui.checkbox(flag, "Use Camera Metadata");
                    }
                });
                ui.end_row();

                ui.label("Color Temp");
                ui.horizontal(|ui| {
                    let from_meta = meta.as_ref().is_some_and(|m| *m.1);
                    if ui
                        .add_enabled(
                            !from_meta,
                            egui::DragValue::new(&mut s.color_temp)
                                .range(KELVIN_RANGE)
                                .speed(25.0)
                                .fixed_decimals(0)
                                .suffix(" K"),
                        )
                        .changed()
                    {
                        s.white_balance = WhiteBalancePreset::Custom;
                    }
                    if let Some((_, flag, _)) = meta.as_mut() {
                        ui.checkbox(flag, "Use Camera Metadata");
                    }
                });
                ui.end_row();

                ui.label("Tint");
                ui.horizontal(|ui| {
                    let from_meta = meta.as_ref().is_some_and(|m| *m.2);
                    if ui
                        .add_enabled(
                            !from_meta,
                            egui::DragValue::new(&mut s.tint)
                                .range(TINT_RANGE)
                                .speed(0.5)
                                .fixed_decimals(1),
                        )
                        .changed()
                    {
                        s.white_balance = WhiteBalancePreset::Custom;
                    }
                    if let Some((_, _, flag)) = meta.as_mut() {
                        ui.checkbox(flag, "Use Camera Metadata");
                    }
                });
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut s.highlight_recovery, "Highlight Recovery");
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut s.gamut_compression, "Gamut Compression");
                ui.end_row();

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
                    ui.label("");
                    ui.checkbox(&mut s.use_video_black_level, "Use Video Black Level");
                    ui.end_row();
                }
            });
    });
    *s != before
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
        egui::DragValue::new(value)
            .range(range)
            .speed(speed)
            .fixed_decimals(2),
    );
    ui.end_row();
}
