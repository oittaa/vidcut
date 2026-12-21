use eframe::egui;
use vidcut_commands::{
    ClipAttribute, ClipPasteAttributes, ClipRef, EditCommand, OneOrMany, PasteKeyTiming, Request,
};
use vidcut_project::model::{ClipId, SheetId};

use crate::controls::dialog;

type A = ClipAttribute;

const CLIP: [A; 2] = [A::ClipColor, A::Flags];

const ZOOM: [A; 2] = [A::ZoomX, A::ZoomY];
const CROP: [A; 5] = [
    A::CropLeft,
    A::CropRight,
    A::CropTop,
    A::CropBottom,
    A::CropSoftness,
];
const FLIP: [A; 2] = [A::FlipVertical, A::FlipHorizontal];
const VIDEO: [A; 21] = [
    A::CompositeMode,
    A::Opacity,
    A::Position,
    A::Rotation,
    A::Anchor,
    A::Pitch,
    A::Yaw,
    A::ZoomX,
    A::ZoomY,
    A::CropLeft,
    A::CropRight,
    A::CropTop,
    A::CropBottom,
    A::CropSoftness,
    A::FlipVertical,
    A::FlipHorizontal,
    A::Distortion,
    A::RetimeProcess,
    A::VideoEffects,
    A::Grade,
    A::Composition,
];
const AUDIO: [A; 3] = [A::Volume, A::AudioEffects, A::Equalizer];
const AUDIO_REMOVED: [A; 5] = [
    A::Volume,
    A::AudioEffects,
    A::Equalizer,
    A::VoiceIsolation,
    A::DialogueLeveler,
];

#[derive(Debug, Clone, Default)]
pub(super) struct AttributesDialog {
    clips: Vec<ClipId>,
    paste: bool,
    picked: Vec<A>,
    timing: PasteKeyTiming,
    ripple: bool,
    hide: bool,
}

#[derive(Debug, Clone)]
pub(super) struct PasteChoice {
    copy: u64,
    picked: Vec<A>,
    timing: PasteKeyTiming,
    ripple: bool,
    hide: bool,
}

fn paste_request(
    clips: &[ClipId],
    picked: &[A],
    timing: PasteKeyTiming,
    ripple: bool,
) -> ClipPasteAttributes {
    ClipPasteAttributes {
        keyframes: timing,
        ripple: ripple && picked.contains(&A::Speed),
        ..ClipPasteAttributes::new(
            OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
            picked.to_vec(),
        )
    }
}

fn instant_paste(
    last: Option<&PasteChoice>,
    copy: u64,
    clips: &[ClipId],
) -> Option<ClipPasteAttributes> {
    let l = last.filter(|l| l.copy == copy && l.hide && !l.picked.is_empty())?;
    (!clips.is_empty()).then(|| paste_request(clips, &l.picked, l.timing, l.ripple))
}

fn title(a: A) -> &'static str {
    match a {
        A::ClipColor => "Clip Color",
        A::Flags => "Flags",
        A::CompositeMode => "Composite Mode",
        A::Opacity => "Opacity",
        A::Position => "Position",
        A::Rotation => "Rotation Angle",
        A::Anchor => "Anchor Point",
        A::Pitch => "Pitch",
        A::Yaw => "Yaw",
        A::ZoomX => "Scale X",
        A::ZoomY => "Scale Y",
        A::CropLeft => "Left",
        A::CropRight => "Right",
        A::CropTop => "Top",
        A::CropBottom => "Bottom",
        A::CropSoftness => "Softness",
        A::FlipVertical => "Vertical",
        A::FlipHorizontal => "Horizontal",
        A::Distortion => "Lens Correction",
        A::RetimeProcess => "Retime Process",
        A::VideoEffects => "Effects",
        A::Grade => "Color Correction",
        A::Composition => "Effects Page",
        A::Volume => "Volume",
        A::AudioEffects => "Effects",
        A::Equalizer => "Equalizer",
        A::Speed => "Speed",
        A::VoiceIsolation => "Voice Isolation",
        A::DialogueLeveler => "Dialogue Leveler",
    }
}

fn set(picked: &mut Vec<A>, items: &[A], on: bool) {
    picked.retain(|a| !items.contains(a));
    if on {
        picked.extend_from_slice(items);
    }
}

fn group(ui: &mut egui::Ui, label: &str, items: &[A], picked: &mut Vec<A>) {
    let n = items.iter().filter(|a| picked.contains(a)).count();
    let mut all = n == items.len();
    let partly = n > 0 && n < items.len();
    let box_ = egui::Checkbox::new(&mut all, label).indeterminate(partly);
    if ui.add(box_).changed() {
        set(picked, items, all);
    }
}

fn item(ui: &mut egui::Ui, a: A, picked: &mut Vec<A>) {
    let mut on = picked.contains(&a);
    if ui.checkbox(&mut on, title(a)).changed() {
        set(picked, &[a], on);
    }
}

fn indented(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.indent(ui.next_auto_id(), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui)
    });
}

fn video(ui: &mut egui::Ui, picked: &mut Vec<A>) {
    group(ui, "All Video Attributes", &VIDEO, picked);
    indented(ui, |ui| {
        for a in &VIDEO[..7] {
            item(ui, *a, picked);
        }
        for (label, items) in [("Zoom", &ZOOM[..]), ("Crop", &CROP), ("Flip", &FLIP)] {
            group(ui, label, items, picked);
            indented(ui, |ui| items.iter().for_each(|a| item(ui, *a, picked)));
        }
        for a in &VIDEO[16..] {
            item(ui, *a, picked);
        }
    });
}

fn audio(ui: &mut egui::Ui, items: &[A], picked: &mut Vec<A>) {
    group(ui, "All Audio Attributes", items, picked);
    indented(ui, |ui| items.iter().for_each(|a| item(ui, *a, picked)));
}

fn clips_text(
    project: Option<&vidcut_project::Project>,
    sheet_id: &SheetId,
    clips: &[ClipId],
) -> String {
    let Some(p) = project else {
        return String::new();
    };
    let shown = clips.iter().filter_map(|&id| p.clip(sheet_id, id));
    let (video, audio) = shown.fold((0, 0), |(v, a), c| {
        (v + usize::from(c.video), a + usize::from(c.audio.is_some()))
    });
    format!("{video} Video and {audio} Audio Clips")
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_paste_attributes(
        &mut self,
        copied: Option<&crate::bridge::CopiedClip>,
        clips: Vec<ClipId>,
    ) -> Option<Request> {
        let copied = copied?;
        let last = self.paste_last.clone();
        if let Some(params) = instant_paste(last.as_ref(), copied.copy, &clips) {
            return Some(Request::Edit(EditCommand::ClipPasteAttributes(params)));
        }
        let d = match last.filter(|l| l.copy == copied.copy) {
            Some(l) => AttributesDialog {
                clips,
                paste: true,
                picked: l.picked,
                timing: l.timing,
                ripple: l.ripple,
                hide: l.hide,
            },
            None => AttributesDialog {
                clips,
                paste: true,
                picked: copied.picked.clone(),
                timing: PasteKeyTiming::Maintain,
                ripple: false,
                hide: false,
            },
        };
        self.attributes = Some(d);
        None
    }

    pub(crate) fn attributes_window(
        &mut self,
        project: Option<&vidcut_project::Project>,
        copied: Option<&crate::bridge::CopiedClip>,
        sheet_id: &SheetId,
        ctx: &egui::Context,
    ) -> Option<Request> {
        let mut d = self.attributes.take()?;
        let from = copied.map(|c| (c.name.clone(), c.copy));
        if d.paste && from.is_none() {
            return None;
        }
        let to = clips_text(project, sheet_id, &d.clips);
        let name = if d.paste {
            "Paste Attributes"
        } else {
            "Remove Attributes"
        };
        let (mut open, mut done, mut apply) = (true, false, false);
        dialog::window_of(ctx, name, &mut open, 520.0, |ui| {
            if d.paste {
                dialog::form(ui, "attributes-form", |ui| {
                    dialog::row(ui, "From", |ui| {
                        ui.label(from.as_ref().map_or("", |f| f.0.as_str()))
                    });
                    dialog::row(ui, "To", |ui| ui.label(to.as_str()));
                    dialog::row(ui, "Keyframes", |ui| {
                        dialog::switch(ui, |ui| {
                            ui.selectable_value(
                                &mut d.timing,
                                PasteKeyTiming::Maintain,
                                "Maintain Timing",
                            );
                            ui.selectable_value(
                                &mut d.timing,
                                PasteKeyTiming::Stretch,
                                "Stretch to Fit",
                            );
                            ui.selectable_value(&mut d.timing, PasteKeyTiming::None, "None");
                        })
                    });
                });
            }
            ui.columns(2, |cols| {
                video(&mut cols[0], &mut d.picked);
                let ui = &mut cols[1];
                group(ui, "Clip Attributes", &CLIP, &mut d.picked);
                indented(ui, |ui| {
                    for a in CLIP {
                        item(ui, a, &mut d.picked);
                    }
                });
                ui.add_space(8.0);
                let sound: &[A] = if d.paste { &AUDIO } else { &AUDIO_REMOVED };
                audio(ui, sound, &mut d.picked);
                ui.add_space(8.0);
                item(ui, A::Speed, &mut d.picked);
                indented(ui, |ui| {
                    let speed = d.picked.contains(&A::Speed);
                    ui.add_enabled(speed, egui::Checkbox::new(&mut d.ripple, "Ripple Timeline"));
                });
            });
            dialog::footer(ui, |ui| {
                apply = dialog::main_button(ui, "Apply", !d.picked.is_empty());
                done = ui.button("Cancel").clicked();
                if d.paste {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.checkbox(&mut d.hide, "Don't show until next copy");
                    });
                }
            });
        });
        if apply {
            match d.paste {
                true => {
                    self.paste_last = from.map(|(_, copy)| PasteChoice {
                        copy,
                        picked: d.picked.clone(),
                        timing: d.timing,
                        ripple: d.ripple,
                        hide: d.hide,
                    });
                    return Some(Request::Edit(EditCommand::ClipPasteAttributes(
                        paste_request(&d.clips, &d.picked, d.timing, d.ripple),
                    )));
                }
                false => {
                    let ripple = d.ripple && d.picked.contains(&A::Speed);
                    let clips = d.clips.iter().copied().map(ClipRef::Id).collect();
                    return Some(Request::Edit(EditCommand::ClipRemoveAttributes {
                        clips: OneOrMany::Many(clips),
                        attributes: d.picked.clone(),
                        ripple,
                    }));
                }
            }
        }
        if open && !done {
            self.attributes = Some(d);
        }
        None
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_remove_attributes(&mut self, clips: Vec<ClipId>) {
        self.attributes = Some(AttributesDialog {
            clips,
            timing: PasteKeyTiming::Maintain,
            ..AttributesDialog::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dont_show_until_next_copy_skips_dialog_only_for_same_copy() {
        let choice = PasteChoice {
            copy: 3,
            picked: vec![A::Flags, A::Speed],
            timing: PasteKeyTiming::Stretch,
            ripple: true,
            hide: true,
        };
        let mut ids = vidcut_project::model::NextIds::first();
        let _ = ids.alloc_clip();
        let clips = vec![ids.alloc_clip()];
        assert_eq!(
            instant_paste(Some(&choice), 3, &clips),
            Some(ClipPasteAttributes {
                keyframes: PasteKeyTiming::Stretch,
                ripple: true,
                ..ClipPasteAttributes::new(
                    OneOrMany::Many(vec![ClipRef::Id(clips[0])]),
                    vec![A::Flags, A::Speed],
                )
            })
        );
        assert_eq!(instant_paste(Some(&choice), 4, &clips), None);
        assert_eq!(instant_paste(Some(&choice), 3, &[]), None);
        let shown_again = PasteChoice {
            hide: false,
            ..choice
        };
        assert_eq!(instant_paste(Some(&shown_again), 3, &clips), None);
        assert!(!paste_request(&clips, &[A::Flags], PasteKeyTiming::Maintain, true).ripple);
    }
}
