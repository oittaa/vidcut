use crate::bridge;
use std::time::{SystemTime, UNIX_EPOCH};
use vidcut_project::model::SheetId;

use eframe::egui;
use eframe::egui::RichText;
use egui_phosphor::regular::{ARROW_DOWN, ARROW_UP, TRASH};
use vidcut_commands::NodeChange;
use vidcut_project::effect_keys::Keyed;
use vidcut_project::model::{
    Appearance, BorderLevel, CharacterLevelStyling, CharacterStyle, EffectValue, FollowerDelayType,
    FollowerModifier, FollowerOrder, FollowerRange, JoinStyle, Node, RotationOrder, ShadingElement,
    TextModifier, TextPlus, TextScrambleModifier, TextTimerMode, TextTimerModifier,
    TimeCodeModifier,
};

use super::controls::{Act, Inspector, KeyMark, Look, key_acts, label, reset};
use super::effects::{icon, rows};
use super::fields::{FIELD_WIDTH, Key, NAME_WIDTH, Part, TEXT_SIZE_SPEED};
use super::nodes::{Sight, TRANSFORM_ROWS, keyed_row, node_set, node_speed, slot_node};
use crate::controls::number::Number;
use crate::panels::text::subtitles::shown_fonts;

pub(super) fn modifier_set(slot: usize, m: u32, f: impl FnOnce(&mut NodeChange)) -> Act {
    node_set(slot, |c| {
        c.modifier = Some(m);
        f(c);
    })
}

pub(super) fn modifier_element_set(
    slot: usize,
    m: u32,
    e: u8,
    f: impl FnOnce(&mut NodeChange),
) -> Act {
    node_set(slot, |c| {
        c.modifier = Some(m);
        c.element = Some(e);
        f(c);
    })
}

pub(super) fn add_modifier_menu(ui: &mut egui::Ui, slot: usize, t: &TextPlus, acts: &mut Vec<Act>) {
    if t.modifiers.len() >= TextModifier::MAX {
        return;
    }
    type Maker = fn() -> TextModifier;
    let items: [(&str, Maker); 6] = [
        ("Character Level Styling", || {
            TextModifier::CharacterLevelStyling(Box::default())
        }),
        ("Comp Name", || TextModifier::CompName),
        ("Follower", || TextModifier::Follower(Box::default())),
        ("Text Scramble", || {
            TextModifier::TextScramble(TextScrambleModifier::default())
        }),
        ("Text Timer", || {
            TextModifier::TextTimer(TextTimerModifier::default())
        }),
        ("Time Code", || {
            TextModifier::TimeCode(TimeCodeModifier::default())
        }),
    ];
    for (title, make) in items {
        if ui.button(title).clicked() {
            let mut next = t.modifiers.clone();
            next.push(make());
            acts.push(node_set(slot, |c| c.modifiers = Some(next)));
            ui.close();
        }
    }
}

pub(super) fn replace_modifier(
    slot: usize,
    t: &TextPlus,
    idx: usize,
    to: TextModifier,
    acts: &mut Vec<Act>,
) {
    let mut next = t.modifiers.clone();
    if idx < next.len() {
        next[idx] = to;
        acts.push(node_set(slot, |c| c.modifiers = Some(next)));
    }
}

pub(super) fn modifier_section(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, n, t, stored_t): (usize, &Node, &TextPlus, &TextPlus),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    let pick_id = ui.make_persistent_id(("inspector-text-modifier", slot, &n.name));
    let mut picked = ui.data(|d| d.get_temp::<usize>(pick_id)).unwrap_or(0);
    if !stored_t.modifiers.is_empty() && picked >= stored_t.modifiers.len() {
        picked = stored_t.modifiers.len() - 1;
    }
    rows(ui, (slot, "text-modifiers-head"), |ui| {
        label(ui, "Add Modifier", false);
        ui.menu_button("Add", |ui| {
            add_modifier_menu(ui, slot, stored_t, acts);
        });
        ui.end_row();
        for (idx, m) in stored_t.modifiers.iter().enumerate() {
            label(ui, if idx == 0 { "Active" } else { "" }, false);
            ui.horizontal(|ui| {
                let text = format!("{}. {}", idx + 1, m.label());
                if ui.selectable_label(idx == picked, text).clicked() {
                    picked = idx;
                }
                if icon(ui, ARROW_UP, "Move Up", idx > 0) {
                    let mut next = stored_t.modifiers.clone();
                    next.swap(idx - 1, idx);
                    picked = idx - 1;
                    acts.push(node_set(slot, |c| c.modifiers = Some(next)));
                }
                if icon(
                    ui,
                    ARROW_DOWN,
                    "Move Down",
                    idx + 1 < stored_t.modifiers.len(),
                ) {
                    let mut next = stored_t.modifiers.clone();
                    next.swap(idx, idx + 1);
                    picked = idx + 1;
                    acts.push(node_set(slot, |c| c.modifiers = Some(next)));
                }
                if icon(ui, TRASH, "Remove Modifier", true) {
                    let mut next = stored_t.modifiers.clone();
                    next.remove(idx);
                    picked = picked.min(next.len().saturating_sub(1));
                    acts.push(node_set(slot, |c| c.modifiers = Some(next)));
                }
            });
            ui.end_row();
        }
    });
    ui.data_mut(|d| d.insert_temp(pick_id, picked));
    let (Some(active), Some(stored_active)) =
        (t.modifiers.get(picked), stored_t.modifiers.get(picked))
    else {
        return;
    };
    let m_num = (picked + 1) as u32;
    ui.separator();
    match (active, stored_active) {
        (TextModifier::CompName, _) => {
            rows(ui, (slot, "mod-comp-name"), |ui| {
                label(ui, "Source", false);
                ui.label("Composition Name");
                ui.end_row();
            });
        }
        (TextModifier::TimeCode(_), TextModifier::TimeCode(tc)) => {
            time_code_rows(ui, (slot, &n.name, picked), (stored_t, tc), acts);
        }
        (TextModifier::TextTimer(_), TextModifier::TextTimer(tt)) => {
            text_timer_rows(
                ui,
                (slot, &n.name, picked),
                (stored_t, tt),
                sight.frame,
                acts,
            );
        }
        (TextModifier::TextScramble(ts), TextModifier::TextScramble(stored_ts)) => {
            scramble_rows(
                sheet_id,
                ui,
                i,
                (slot, &n.name, picked, m_num),
                (stored_t, ts, stored_ts),
                acts,
            );
        }
        (TextModifier::Follower(f), TextModifier::Follower(stored_f)) => {
            follower_rows(
                sheet_id,
                ui,
                i,
                (slot, &n.name, picked, m_num),
                (stored_t, f, stored_f),
                acts,
            );
        }
        (TextModifier::CharacterLevelStyling(cls), _) => {
            cls_rows(ui, i, (slot, &n.name, picked, m_num), (t, cls), sight, acts);
        }
        _ => {}
    }
}

fn mod_check(
    ui: &mut egui::Ui,
    title: &str,
    now: bool,
    usual: bool,
    mut on_change: impl FnMut(bool),
) {
    label(ui, title, now != usual);
    let mut v = now;
    if ui.checkbox(&mut v, "").changed() {
        on_change(v);
    }
    if reset(ui, now != usual) {
        on_change(usual);
    }
    ui.end_row();
}

fn time_code_rows(
    ui: &mut egui::Ui,
    (slot, name, idx): (usize, &str, usize),
    (t, tc): (&TextPlus, &TimeCodeModifier),
    acts: &mut Vec<Act>,
) {
    let mut put = |next: TimeCodeModifier| {
        if next != *tc {
            replace_modifier(slot, t, idx, TextModifier::TimeCode(next), acts);
        }
    };
    rows(ui, (slot, &format!("mod-time-code-{idx}")), |ui| {
        mod_check(ui, "Hours", tc.hrs, true, |v| {
            let mut n = tc.clone();
            n.hrs = v;
            put(n);
        });
        mod_check(ui, "Minutes", tc.mins, true, |v| {
            let mut n = tc.clone();
            n.mins = v;
            put(n);
        });
        mod_check(ui, "Seconds", tc.secs, true, |v| {
            let mut n = tc.clone();
            n.secs = v;
            put(n);
        });
        mod_check(ui, "Frames", tc.frms, true, |v| {
            let mut n = tc.clone();
            n.frms = v;
            put(n);
        });
        mod_check(ui, "Fields", tc.flds, false, |v| {
            let mut n = tc.clone();
            n.flds = v;
            put(n);
        });
        mod_check(ui, "Drop Frame", tc.drop_frame, false, |v| {
            let mut n = tc.clone();
            n.drop_frame = v;
            put(n);
        });
        let off = tc.offset();
        label(ui, "Start Offset", off != 0.0);
        let off_id = ui.make_persistent_id(("tc-off", slot, name, idx));
        let mut val = ui.data(|d| d.get_temp::<f64>(off_id)).unwrap_or(off);
        let (lo, hi) = TimeCodeModifier::START_OFFSETS;
        let r = ui.add_sized(
            [FIELD_WIDTH, 18.0],
            Number::new(&mut val).speed(1.0).range(lo..=hi),
        );
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(off_id, val));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ui.data_mut(|d| d.remove::<f64>(off_id));
            let mut n = tc.clone();
            n.start_offset = Some(val);
            put(n);
        }
        if reset(ui, off != 0.0) {
            ui.data_mut(|d| d.remove::<f64>(off_id));
            let mut n = tc.clone();
            n.start_offset = None;
            put(n);
        }
        ui.end_row();
        let fps = tc.rate();
        label(ui, "Frames Per Second", fps != TimeCodeModifier::FPS_USUAL);
        let fps_id = ui.make_persistent_id(("tc-fps", slot, name, idx));
        let mut fv = ui.data(|d| d.get_temp::<f64>(fps_id)).unwrap_or(fps);
        let (lo, hi) = TimeCodeModifier::FPS_RANGE;
        let r = ui.add_sized(
            [FIELD_WIDTH, 18.0],
            Number::new(&mut fv).speed(0.1).range(lo..=hi),
        );
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(fps_id, fv));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ui.data_mut(|d| d.remove::<f64>(fps_id));
            let mut n = tc.clone();
            n.fps = Some(fv);
            put(n);
        }
        if reset(ui, fps != TimeCodeModifier::FPS_USUAL) {
            ui.data_mut(|d| d.remove::<f64>(fps_id));
            let mut n = tc.clone();
            n.fps = None;
            put(n);
        }
        ui.end_row();
        let pad = tc.pad();
        label(ui, "Pad Digits", pad != TimeCodeModifier::PAD_USUAL);
        let mut pv = pad;
        let (lo, hi) = TimeCodeModifier::PAD_RANGE;
        let r = ui.add_sized(
            [FIELD_WIDTH, 18.0],
            Number::new(&mut pv).speed(0.2).range(lo..=hi),
        );
        if r.changed() {
            let mut n = tc.clone();
            n.pad_digits = Some(pv);
            put(n);
        }
        if reset(ui, pad != TimeCodeModifier::PAD_USUAL) {
            let mut n = tc.clone();
            n.pad_digits = None;
            put(n);
        }
        ui.end_row();
    });
}

fn text_timer_rows(
    ui: &mut egui::Ui,
    (slot, name, idx): (usize, &str, usize),
    (t, tt): (&TextPlus, &TextTimerModifier),
    frame: i64,
    acts: &mut Vec<Act>,
) {
    let mut put = |next: TextTimerModifier| {
        if next != *tt {
            replace_modifier(slot, t, idx, TextModifier::TextTimer(next), acts);
        }
    };
    rows(ui, (slot, &format!("mod-text-timer-{idx}")), |ui| {
        let mode = tt.timer_mode();
        label(ui, "Mode", mode != TextTimerMode::default());
        egui::ComboBox::from_id_salt(("tt-mode", slot, name, idx))
            .selected_text(mode.label())
            .show_ui(ui, |ui| {
                for m in TextTimerMode::ALL {
                    if ui.selectable_label(m == mode, m.label()).clicked() && m != mode {
                        let mut n = tt.clone();
                        n.mode = Some(m);
                        if m == TextTimerMode::Clock && n.clock_epoch.is_none() {
                            n.clock_epoch = Some(
                                SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .map_or(0, |d| d.as_secs() as i64),
                            );
                        }
                        put(n);
                    }
                }
            });
        if reset(ui, mode != TextTimerMode::default()) {
            let mut n = tt.clone();
            n.mode = None;
            n.clock_epoch = None;
            put(n);
        }
        ui.end_row();
        if mode == TextTimerMode::Clock {
            mod_check(ui, "Day", tt.day, false, |v| {
                let mut n = tt.clone();
                n.day = v;
                put(n);
            });
            mod_check(ui, "Days", tt.days, false, |v| {
                let mut n = tt.clone();
                n.days = v;
                put(n);
            });
            mod_check(ui, "Month", tt.month, false, |v| {
                let mut n = tt.clone();
                n.month = v;
                put(n);
            });
            mod_check(ui, "Year", tt.year, false, |v| {
                let mut n = tt.clone();
                n.year = v;
                put(n);
            });
            mod_check(ui, "24h", tt.hour_24, true, |v| {
                let mut n = tt.clone();
                n.hour_24 = v;
                put(n);
            });
        }
        mod_check(ui, "Hours", tt.hrs, true, |v| {
            let mut n = tt.clone();
            n.hrs = v;
            put(n);
        });
        mod_check(ui, "Minutes", tt.mins, true, |v| {
            let mut n = tt.clone();
            n.mins = v;
            put(n);
        });
        mod_check(ui, "Seconds", tt.secs, true, |v| {
            let mut n = tt.clone();
            n.secs = v;
            put(n);
        });
        if mode != TextTimerMode::Clock {
            let mut h = tt.hrs_start();
            label(ui, "Start Hours", h != 0);
            if ui
                .add_sized([FIELD_WIDTH, 18.0], Number::new(&mut h).range(0..=23))
                .changed()
            {
                let mut n = tt.clone();
                n.start_hrs = Some(h);
                put(n);
            }
            if reset(ui, tt.hrs_start() != 0) {
                let mut n = tt.clone();
                n.start_hrs = None;
                put(n);
            }
            ui.end_row();
            let mut m = tt.mins_start();
            label(
                ui,
                "Start Minutes",
                m != TextTimerModifier::START_MINS_USUAL,
            );
            if ui
                .add_sized([FIELD_WIDTH, 18.0], Number::new(&mut m).range(0..=59))
                .changed()
            {
                let mut n = tt.clone();
                n.start_mins = Some(m);
                put(n);
            }
            if reset(ui, tt.mins_start() != TextTimerModifier::START_MINS_USUAL) {
                let mut n = tt.clone();
                n.start_mins = None;
                put(n);
            }
            ui.end_row();
            let mut s = tt.secs_start();
            label(ui, "Start Seconds", s != 0);
            if ui
                .add_sized([FIELD_WIDTH, 18.0], Number::new(&mut s).range(0..=59))
                .changed()
            {
                let mut n = tt.clone();
                n.start_secs = Some(s);
                put(n);
            }
            if reset(ui, tt.secs_start() != 0) {
                let mut n = tt.clone();
                n.start_secs = None;
                put(n);
            }
            ui.end_row();
            label(ui, "Timer", tt.anchor_frame() != 0);
            ui.horizontal(|ui| {
                if ui.button("Start").clicked() {
                    let mut n = tt.clone();
                    n.start_frame = Some(frame);
                    put(n);
                }
                if ui.button("Reset").clicked() {
                    let mut n = tt.clone();
                    n.start_frame = None;
                    put(n);
                }
            });
            ui.end_row();
        }
    });
}

fn scramble_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, name, idx, m_num): (usize, &str, usize, u32),
    (stored_t, ts, stored_ts): (&TextPlus, &TextScrambleModifier, &TextScrambleModifier),
    acts: &mut Vec<Act>,
) {
    rows(ui, (slot, &format!("mod-scramble-{idx}")), |ui| {
        let look = Look {
            speed: Some(node_speed(EffectValue::Randomness)),
            ..Look::default()
        };
        keyed_row(
            sheet_id,
            ui,
            i,
            (slot, ts, Some(Part::Modifier(m_num))),
            (EffectValue::Randomness, "Randomness", [0.0, 0.0]),
            look,
            acts,
        );
        let mut put = |next: TextScrambleModifier| {
            if next != *stored_ts {
                replace_modifier(slot, stored_t, idx, TextModifier::TextScramble(next), acts);
            }
        };
        mod_check(
            ui,
            "Animate on Time",
            stored_ts.animate_on_time,
            true,
            |v| {
                let mut n = stored_ts.clone();
                n.animate_on_time = v;
                put(n);
            },
        );
        mod_check(
            ui,
            "Animate on Randomness",
            stored_ts.animate_on_randomness,
            true,
            |v| {
                let mut n = stored_ts.clone();
                n.animate_on_randomness = v;
                put(n);
            },
        );
        mod_check(ui, "Keep Spaces", stored_ts.keep_spaces, true, |v| {
            let mut n = stored_ts.clone();
            n.keep_spaces = v;
            put(n);
        });
        let now = stored_ts.pool();
        let set = stored_ts.substitute_chars.is_some();
        label(ui, "Substitute Chars", set);
        let sub_id = ui.make_persistent_id(("ts-sub", slot, name, idx));
        let typed = ui.data_mut(|d| d.get_temp::<String>(sub_id));
        let mut text = typed.unwrap_or_else(|| now.to_string());
        let field = ui.add(egui::TextEdit::singleline(&mut text).desired_width(NAME_WIDTH));
        if field.has_focus() {
            ui.data_mut(|d| d.insert_temp(sub_id, text.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(sub_id));
        }
        if field.lost_focus() && text != now {
            let mut n = stored_ts.clone();
            n.substitute_chars = Some(text);
            put(n);
        }
        if reset(ui, set) {
            let mut n = stored_ts.clone();
            n.substitute_chars = None;
            put(n);
        }
        ui.end_row();
    });
}

fn follower_usual(v: EffectValue) -> [f64; 2] {
    use EffectValue as V;
    match v {
        V::Size => [TextPlus::SIZE, 0.0],
        V::Tracking
        | V::LineSpacing
        | V::WordSpacing
        | V::CharacterSizeX
        | V::CharacterSizeY
        | V::WordSizeX
        | V::WordSizeY
        | V::LineSizeX
        | V::LineSizeY => [1.0, 0.0],
        _ => [0.0, 0.0],
    }
}

fn follower_rows(
    sheet_id: &SheetId,
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, name, idx, m_num): (usize, &str, usize, u32),
    (stored_t, f, stored_f): (&TextPlus, &FollowerModifier, &FollowerModifier),
    acts: &mut Vec<Act>,
) {
    let tab_id = ui.make_persistent_id(("fl-tab", slot, name, idx));
    let mut tab = ui.data(|d| d.get_temp::<u8>(tab_id)).unwrap_or(0);
    ui.horizontal(|ui| {
        for (k, title) in [(0, "Timing"), (1, "Text"), (2, "Transform"), (3, "Shading")] {
            if ui.selectable_label(tab == k, title).clicked() {
                tab = k;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(tab_id, tab));
    match tab {
        0 => follower_timing_rows(ui, (slot, name, idx), (stored_t, stored_f), acts),
        1 => rows(ui, (slot, &format!("fl-text-{idx}")), |ui| {
            use EffectValue as V;
            for (v, title) in [
                (V::Size, "Size"),
                (V::Tracking, "Tracking"),
                (V::LineSpacing, "Line Spacing"),
                (V::VerticalAnchor, "V Anchor"),
                (V::HorizontalAnchor, "H Anchor"),
            ] {
                let speed = if v == V::Size {
                    TEXT_SIZE_SPEED
                } else {
                    node_speed(v)
                };
                keyed_row(
                    sheet_id,
                    ui,
                    i,
                    (slot, f, Some(Part::Modifier(m_num))),
                    (v, title, follower_usual(v)),
                    Look {
                        speed: Some(speed),
                        ..Look::default()
                    },
                    acts,
                );
            }
        }),
        2 => {
            let lvl_id = ui.make_persistent_id(("fl-lvl", slot, name, idx));
            let mut lvl = ui.data(|d| d.get_temp::<u8>(lvl_id)).unwrap_or(0);
            rows(ui, (slot, &format!("fl-xform-{idx}")), |ui| {
                use EffectValue as V;
                label(ui, "Level", false);
                ui.horizontal(|ui| {
                    for (k, title) in [(0, "Characters"), (1, "Words"), (2, "Lines")] {
                        if ui.selectable_label(lvl == k, title).clicked() {
                            lvl = k;
                        }
                    }
                });
                ui.end_row();
                if lvl == 0 {
                    for (v, title) in [
                        (V::CharacterOffset, "Offset"),
                        (V::CharacterOffsetZ, "Offset Z"),
                    ] {
                        keyed_row(
                            sheet_id,
                            ui,
                            i,
                            (slot, f, Some(Part::Modifier(m_num))),
                            (v, title, [0.0, 0.0]),
                            Look {
                                speed: Some(node_speed(v)),
                                ..Look::default()
                            },
                            acts,
                        );
                    }
                }
                let list = match lvl {
                    1 => [
                        V::WordSpacing,
                        V::WordPivot,
                        V::WordPivotZ,
                        V::WordXRotation,
                        V::WordYRotation,
                        V::WordAngle,
                        V::WordShearX,
                        V::WordShearY,
                        V::WordSizeX,
                        V::WordSizeY,
                    ],
                    2 => [
                        V::LineSpacing,
                        V::LinePivot,
                        V::LinePivotZ,
                        V::LineXRotation,
                        V::LineYRotation,
                        V::LineAngle,
                        V::LineShearX,
                        V::LineShearY,
                        V::LineSizeX,
                        V::LineSizeY,
                    ],
                    _ => [
                        V::Tracking,
                        V::CharacterPivot,
                        V::CharacterPivotZ,
                        V::CharacterXRotation,
                        V::CharacterYRotation,
                        V::CharacterAngle,
                        V::CharacterShearX,
                        V::CharacterShearY,
                        V::CharacterSizeX,
                        V::CharacterSizeY,
                    ],
                };
                for (v, title) in list.into_iter().zip(TRANSFORM_ROWS) {
                    keyed_row(
                        sheet_id,
                        ui,
                        i,
                        (slot, f, Some(Part::Modifier(m_num))),
                        (v, title, follower_usual(v)),
                        Look {
                            speed: Some(node_speed(v)),
                            ..Look::default()
                        },
                        acts,
                    );
                }
            });
            ui.data_mut(|d| d.insert_temp(lvl_id, lvl));
        }
        _ => {
            let el_id = ui.make_persistent_id(("fl-el", slot, name, idx));
            let mut el = ui.data(|d| d.get_temp::<u8>(el_id)).unwrap_or(1);
            rows(ui, (slot, &format!("fl-shading-{idx}")), |ui| {
                use EffectValue as V;
                label(ui, "Element", false);
                ui.horizontal(|ui| {
                    for e in 1..=ShadingElement::ELEMENTS {
                        if ui.selectable_label(el == e, e.to_string()).clicked() {
                            el = e;
                        }
                    }
                });
                ui.end_row();
                let s = f.element(el);
                let usual = ShadingElement::new(el);
                let part = Some(Part::ModifierElement(m_num, el));
                let [ur, ug, ub] = usual.ink();
                for (v, title, base) in [
                    (V::Opacity, "Opacity", [1.0, 0.0]),
                    (V::ColorRed, "Red", [ur, 0.0]),
                    (V::ColorGreen, "Green", [ug, 0.0]),
                    (V::ColorBlue, "Blue", [ub, 0.0]),
                    (V::Thickness, "Thickness", [ShadingElement::THICKNESS, 0.0]),
                    (V::SoftnessX, "Softness X", [usual.usual_soft(), 0.0]),
                    (V::SoftnessY, "Softness Y", [usual.usual_soft(), 0.0]),
                    (V::SoftnessGlow, "Glow", [0.0, 0.0]),
                    (V::SoftnessBlend, "Blend", [1.0, 0.0]),
                    (V::ShadingOffset, "Offset", usual.usual_shift()),
                    (V::ShadingOffsetZ, "Offset Z", [0.0, 0.0]),
                    (V::Priority, "Priority", [usual.usual_rank(), 0.0]),
                ] {
                    keyed_row(
                        sheet_id,
                        ui,
                        i,
                        (slot, &s, part),
                        (v, title, base),
                        Look {
                            speed: Some(node_speed(v)),
                            ..Look::default()
                        },
                        acts,
                    );
                }
            });
            ui.data_mut(|d| d.insert_temp(el_id, el));
        }
    }
}

fn follower_timing_rows(
    ui: &mut egui::Ui,
    (slot, name, idx): (usize, &str, usize),
    (t, f): (&TextPlus, &FollowerModifier),
    acts: &mut Vec<Act>,
) {
    let mut put = |next: FollowerModifier| {
        if next != *f {
            replace_modifier(slot, t, idx, TextModifier::Follower(Box::new(next)), acts);
        }
    };
    rows(ui, (slot, &format!("fl-timing-{idx}")), |ui| {
        let range = f.range_mode();
        label(ui, "Range", range != FollowerRange::default());
        egui::ComboBox::from_id_salt(("fl-range", slot, name, idx))
            .selected_text(range.label())
            .show_ui(ui, |ui| {
                for r in FollowerRange::ALL {
                    if ui.selectable_label(r == range, r.label()).clicked() && r != range {
                        let mut n = f.clone();
                        n.range = Some(r);
                        put(n);
                    }
                }
            });
        if reset(ui, range != FollowerRange::default()) {
            let mut n = f.clone();
            n.range = None;
            put(n);
        }
        ui.end_row();
        if range == FollowerRange::Range {
            let mut first = f.first_char();
            label(
                ui,
                "First Character",
                first != FollowerModifier::FIRST_USUAL,
            );
            if ui
                .add_sized(
                    [FIELD_WIDTH, 18.0],
                    Number::new(&mut first).range(0..=FollowerModifier::INDEX_MAX),
                )
                .changed()
            {
                let mut n = f.clone();
                n.first_character = Some(first);
                put(n);
            }
            if reset(ui, f.first_char() != FollowerModifier::FIRST_USUAL) {
                let mut n = f.clone();
                n.first_character = None;
                put(n);
            }
            ui.end_row();
            let mut last = f.last_char();
            label(ui, "Last Character", last != FollowerModifier::LAST_USUAL);
            if ui
                .add_sized(
                    [FIELD_WIDTH, 18.0],
                    Number::new(&mut last).range(0..=FollowerModifier::INDEX_MAX),
                )
                .changed()
            {
                let mut n = f.clone();
                n.last_character = Some(last);
                put(n);
            }
            if reset(ui, f.last_char() != FollowerModifier::LAST_USUAL) {
                let mut n = f.clone();
                n.last_character = None;
                put(n);
            }
            ui.end_row();
        }
        let order = f.order_mode();
        label(ui, "Order", order != FollowerOrder::default());
        egui::ComboBox::from_id_salt(("fl-order", slot, name, idx))
            .selected_text(order.label())
            .show_ui(ui, |ui| {
                for o in FollowerOrder::ALL {
                    if ui.selectable_label(o == order, o.label()).clicked() && o != order {
                        let mut n = f.clone();
                        n.order = Some(o);
                        put(n);
                    }
                }
            });
        if reset(ui, order != FollowerOrder::default()) {
            let mut n = f.clone();
            n.order = None;
            put(n);
        }
        ui.end_row();
        let dtype = f.delay_mode();
        label(ui, "Delay Type", dtype != FollowerDelayType::default());
        egui::ComboBox::from_id_salt(("fl-dtype", slot, name, idx))
            .selected_text(dtype.label())
            .show_ui(ui, |ui| {
                for d in FollowerDelayType::ALL {
                    if ui.selectable_label(d == dtype, d.label()).clicked() && d != dtype {
                        let mut n = f.clone();
                        n.delay_type = Some(d);
                        put(n);
                    }
                }
            });
        if reset(ui, dtype != FollowerDelayType::default()) {
            let mut n = f.clone();
            n.delay_type = None;
            put(n);
        }
        ui.end_row();
        let delay = f.delay_frames();
        label(ui, "Delay", delay != 0.0);
        let d_id = ui.make_persistent_id(("fl-delay", slot, name, idx));
        let mut dv = ui.data(|d| d.get_temp::<f64>(d_id)).unwrap_or(delay);
        let (lo, hi) = TextPlus::VALUES;
        let r = ui.add_sized(
            [FIELD_WIDTH, 18.0],
            Number::new(&mut dv).speed(0.1).range(lo..=hi),
        );
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(d_id, dv));
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ui.data_mut(|d| d.remove::<f64>(d_id));
            let mut n = f.clone();
            n.delay = Some(dv);
            put(n);
        }
        if reset(ui, delay != 0.0) {
            ui.data_mut(|d| d.remove::<f64>(d_id));
            let mut n = f.clone();
            n.delay = None;
            put(n);
        }
        ui.end_row();
    });
}

fn cls_sample(styles: &[CharacterStyle], at: usize) -> Option<&CharacterStyle> {
    styles.iter().find(|s| s.start <= at && at < s.end)
}

fn cls_rows(
    ui: &mut egui::Ui,
    i: &Inspector,
    (slot, name, idx, m_num): (usize, &str, usize, u32),
    (t, cls): (&TextPlus, &CharacterLevelStyling),
    sight: &Sight,
    acts: &mut Vec<Act>,
) {
    let total = t.display_text().chars().count();
    let range_id = ui.make_persistent_id(("cls-range", slot, name, idx));
    let mut range = sight
        .text_selection
        .or_else(|| ui.data(|d| d.get_temp::<(usize, usize)>(range_id)))
        .unwrap_or((0, total.max(1)));
    range.0 = range.0.min(total.saturating_sub(1));
    range.1 = range.1.clamp(range.0 + 1, total.max(1));
    rows(ui, (slot, &format!("cls-head-{idx}")), |ui| {
        label(ui, "Characters", false);
        ui.horizontal(|ui| {
            let mut a = range.0;
            let mut b = range.1;
            let max_i = total.max(1);
            ui.add_sized(
                [46.0, 18.0],
                Number::new(&mut a).range(0..=max_i.saturating_sub(1)),
            );
            ui.label("to");
            ui.add_sized([46.0, 18.0], Number::new(&mut b).range(1..=max_i));
            range = (a, b.max(a + 1));
        });
        if let Some(k) = slot_node(slot)
            && let Some(keys) =
                i.part_mark(slot, Some(Part::Modifier(m_num)), EffectValue::Gradient)
        {
            let key = Key::Part(k, Part::Modifier(m_num), EffectValue::Gradient, 0);
            key_acts(ui, key, &keys, acts);
        }
        ui.end_row();
        label(ui, "Clear Styling", false);
        ui.horizontal(|ui| {
            if ui.button("Clear Selected").clicked() {
                acts.push(modifier_set(slot, m_num, |c| {
                    c.char_range = Some([range.0, range.1]);
                    c.clear_char_styling = Some(true);
                }));
            }
            if ui.button("Clear All").clicked() {
                acts.push(modifier_set(slot, m_num, |c| {
                    c.clear_char_styling = Some(true);
                }));
            }
        });
        ui.end_row();
    });
    ui.data_mut(|d| d.insert_temp(range_id, range));
    let cls_set = |f: fn(&mut NodeChange)| {
        modifier_set(slot, m_num, |c| {
            c.char_range = Some([range.0, range.1]);
            f(c);
        })
    };
    let cls_with = |f: Box<dyn FnOnce(&mut NodeChange)>| {
        modifier_set(slot, m_num, |c| {
            c.char_range = Some([range.0, range.1]);
            f(c);
        })
    };
    let _ = &cls_set;
    let tab_id = ui.make_persistent_id(("cls-tab", slot, name, idx));
    let mut tab = ui.data(|d| d.get_temp::<u8>(tab_id)).unwrap_or(0);
    ui.horizontal(|ui| {
        for (k, title) in [(0, "Text"), (1, "Transform"), (2, "Shading")] {
            if ui.selectable_label(tab == k, title).clicked() {
                tab = k;
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(tab_id, tab));
    let sample = cls_sample(&cls.styles, range.0);
    match tab {
        0 => rows(ui, (slot, &format!("cls-text-{idx}")), |ui| {
            let font_ovr = sample.and_then(|s| s.font.as_deref());
            let shown_font = font_ovr
                .map(str::to_string)
                .or_else(|| t.font.clone())
                .or_else(|| bridge::ask().usual_font(&shown_fonts(ui.ctx())))
                .unwrap_or_default();
            label(ui, "Font", font_ovr.is_some());
            if let Some(fam) =
                super::nodes::font_combo(ui, ("cls-font", slot, name, idx), &shown_font, font_ovr)
            {
                acts.push(cls_with(Box::new(move |c| c.font = Some(fam))));
            }
            if reset(ui, font_ovr.is_some()) {
                acts.push(cls_set(|c| c.font = Some(String::new())));
            }
            ui.end_row();
            let style_ovr = sample.and_then(|s| s.style.as_deref());
            let shown_style = style_ovr.unwrap_or_else(|| t.face());
            label(ui, "Style", style_ovr.is_some());
            egui::ComboBox::from_id_salt(("cls-style", slot, name, idx))
                .selected_text(shown_style)
                .show_ui(ui, |ui| {
                    for st in bridge::ask()
                        .font_styles(&shown_fonts(ui.ctx()), font_ovr.or(t.font.as_deref()))
                    {
                        if ui.selectable_label(st == shown_style, &st).clicked() {
                            acts.push(cls_with(Box::new(move |c| c.style = Some(st))));
                        }
                    }
                });
            if reset(ui, style_ovr.is_some()) {
                acts.push(cls_set(|c| c.style = Some(String::new())));
            }
            ui.end_row();
            let sh1 = sample.and_then(|s| s.shading.iter().find(|x| x.element == 1));
            let col_ovr = sh1.and_then(|x| x.color);
            let mut rgb = col_ovr
                .unwrap_or_else(|| t.element(1).ink())
                .map(|v| v as f32);
            label(ui, "Color", col_ovr.is_some());
            if ui.color_edit_button_rgb(&mut rgb).changed() {
                acts.push(cls_with(Box::new(move |c| {
                    c.element = Some(1);
                    c.values.color = Some(rgb.map(f64::from).to_vec());
                })));
            }
            ui.end_row();
            let sz_ovr = sample.and_then(|s| s.size);
            cls_num_row(
                ui,
                ("cls-size", slot, name, idx),
                "Size",
                (sz_ovr.unwrap_or_else(|| t.scale()), sz_ovr.is_some()),
                ((0.0, 1e6), TEXT_SIZE_SPEED),
                |v| acts.push(cls_with(Box::new(move |c| c.values.size = Some(v)))),
            );
            let tr_ovr = sample.and_then(|s| s.tracking);
            cls_num_row(
                ui,
                ("cls-track", slot, name, idx),
                "Tracking",
                (tr_ovr.unwrap_or_else(|| t.track()), tr_ovr.is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.tracking = Some(v)))),
            );
            let ul = sample.and_then(|s| s.underline).unwrap_or(false);
            label(ui, "Underline", ul);
            let mut u = ul;
            if ui.checkbox(&mut u, "").changed() {
                acts.push(cls_with(Box::new(move |c| c.underline = Some(u))));
            }
            ui.end_row();
            let so = sample.and_then(|s| s.strikeout).unwrap_or(false);
            label(ui, "Strikeout", so);
            let mut s = so;
            if ui.checkbox(&mut s, "").changed() {
                acts.push(cls_with(Box::new(move |c| c.strikeout = Some(s))));
            }
            ui.end_row();
        }),
        1 => rows(ui, (slot, &format!("cls-xform-{idx}")), |ui| {
            let off = sample.and_then(|s| s.offset).unwrap_or([0.0, 0.0]);
            cls_pair_row(
                ui,
                ("cls-off", slot, name, idx),
                "Offset",
                (off, sample.and_then(|s| s.offset).is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.character_offset = Some(v)))),
            );
            let oz = sample.and_then(|s| s.offset_z);
            cls_num_row(
                ui,
                ("cls-oz", slot, name, idx),
                "Offset Z",
                (oz.unwrap_or(0.0), oz.is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.character_offset_z = Some(v)))),
            );
            let tr = sample.map(|s| &s.transform);
            let base = &t.character;
            let ord = tr
                .and_then(|x| x.rotation_order)
                .unwrap_or_else(|| base.order());
            label(ui, "Rotation", tr.and_then(|x| x.rotation_order).is_some());
            egui::ComboBox::from_id_salt(("cls-rot-ord", slot, name, idx))
                .selected_text(ord.label())
                .show_ui(ui, |ui| {
                    for o in RotationOrder::ALL {
                        if ui.selectable_label(o == ord, o.label()).clicked() {
                            acts.push(cls_with(Box::new(move |c| {
                                c.character_rotation_order = Some(o)
                            })));
                        }
                    }
                });
            ui.end_row();
            let ax = tr.and_then(|x| x.x_rotation);
            cls_num_row(
                ui,
                ("cls-rx", slot, name, idx),
                "Angle X",
                (ax.or(base.x_rotation).unwrap_or(0.0), ax.is_some()),
                (TextPlus::VALUES, 0.5),
                |v| {
                    acts.push(cls_with(Box::new(move |c| {
                        c.character_x_rotation = Some(v)
                    })))
                },
            );
            let ay = tr.and_then(|x| x.y_rotation);
            cls_num_row(
                ui,
                ("cls-ry", slot, name, idx),
                "Angle Y",
                (ay.or(base.y_rotation).unwrap_or(0.0), ay.is_some()),
                (TextPlus::VALUES, 0.5),
                |v| {
                    acts.push(cls_with(Box::new(move |c| {
                        c.character_y_rotation = Some(v)
                    })))
                },
            );
            let az = tr.and_then(|x| x.angle);
            cls_num_row(
                ui,
                ("cls-rz", slot, name, idx),
                "Angle Z",
                (az.or(base.angle).unwrap_or(0.0), az.is_some()),
                (TextPlus::VALUES, 0.5),
                |v| acts.push(cls_with(Box::new(move |c| c.character_angle = Some(v)))),
            );
            let sx = tr.and_then(|x| x.shear_x);
            cls_num_row(
                ui,
                ("cls-shx", slot, name, idx),
                "Shear X",
                (sx.or(base.shear_x).unwrap_or(0.0), sx.is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.character_shear_x = Some(v)))),
            );
            let sy = tr.and_then(|x| x.shear_y);
            cls_num_row(
                ui,
                ("cls-shy", slot, name, idx),
                "Shear Y",
                (sy.or(base.shear_y).unwrap_or(0.0), sy.is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.character_shear_y = Some(v)))),
            );
            let zx = tr.and_then(|x| x.size_x);
            cls_num_row(
                ui,
                ("cls-szx", slot, name, idx),
                "Size X",
                (zx.or(base.size_x).unwrap_or(1.0), zx.is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.character_size_x = Some(v)))),
            );
            let zy = tr.and_then(|x| x.size_y);
            cls_num_row(
                ui,
                ("cls-szy", slot, name, idx),
                "Size Y",
                (zy.or(base.size_y).unwrap_or(1.0), zy.is_some()),
                (TextPlus::VALUES, 0.005),
                |v| acts.push(cls_with(Box::new(move |c| c.character_size_y = Some(v)))),
            );
        }),
        _ => {
            let el_id = ui.make_persistent_id(("cls-el", slot, name, idx));
            let mut el = ui.data(|d| d.get_temp::<u8>(el_id)).unwrap_or(1);
            rows(ui, (slot, &format!("cls-shading-{idx}")), |ui| {
                label(ui, "Element", false);
                ui.horizontal(|ui| {
                    for e in 1..=ShadingElement::ELEMENTS {
                        let txt = RichText::new(e.to_string());
                        if ui.selectable_label(el == e, txt).clicked() {
                            el = e;
                        }
                    }
                });
                ui.end_row();
                let base = t.element(el);
                let sh = sample.and_then(|s| s.shading.iter().find(|x| x.element == el));
                let el_with = |f: Box<dyn FnOnce(&mut NodeChange)>| {
                    modifier_element_set(slot, m_num, el, |c| {
                        c.char_range = Some([range.0, range.1]);
                        f(c);
                    })
                };
                let en = sh.and_then(|s| s.enabled).unwrap_or_else(|| base.on());
                label(ui, "Enabled", sh.and_then(|s| s.enabled).is_some());
                let mut eb = en;
                if ui.checkbox(&mut eb, "").changed() {
                    acts.push(el_with(Box::new(move |c| c.enabled = Some(eb))));
                }
                ui.end_row();
                let look = sh.and_then(|s| s.appearance).unwrap_or_else(|| base.look());
                label(ui, "Appearance", sh.and_then(|s| s.appearance).is_some());
                egui::ComboBox::from_id_salt(("cls-app", slot, name, idx, el))
                    .selected_text(look.label())
                    .show_ui(ui, |ui| {
                        for a in Appearance::ALL {
                            if ui.selectable_label(a == look, a.label()).clicked() {
                                acts.push(el_with(Box::new(move |c| c.appearance = Some(a))));
                            }
                        }
                    });
                ui.end_row();
                let col_ovr = sh.and_then(|s| s.color);
                let mut rgb = col_ovr.unwrap_or_else(|| base.ink()).map(|v| v as f32);
                label(ui, "Color", col_ovr.is_some());
                if ui.color_edit_button_rgb(&mut rgb).changed() {
                    acts.push(el_with(Box::new(move |c| {
                        c.values.color = Some(rgb.map(f64::from).to_vec())
                    })));
                }
                ui.end_row();
                let op = sh.and_then(|s| s.opacity);
                cls_num_row(
                    ui,
                    ("cls-op", slot, name, idx, el),
                    "Opacity",
                    (op.unwrap_or_else(|| base.alpha()), op.is_some()),
                    ((0.0, 1.0), 0.005),
                    |v| acts.push(el_with(Box::new(move |c| c.values.opacity = Some(v)))),
                );
                if matches!(look, Appearance::TextOutline | Appearance::BorderOutline) {
                    let th = sh.and_then(|s| s.thickness);
                    cls_num_row(
                        ui,
                        ("cls-th", slot, name, idx, el),
                        "Thickness",
                        (th.unwrap_or_else(|| base.width()), th.is_some()),
                        ((0.0, 1e6), 0.0005),
                        |v| acts.push(el_with(Box::new(move |c| c.thickness = Some(v)))),
                    );
                    let out = sh.and_then(|s| s.outside_only).unwrap_or(base.outside_only);
                    label(
                        ui,
                        "Outside Only",
                        sh.and_then(|s| s.outside_only).is_some(),
                    );
                    let mut ob = out;
                    if ui.checkbox(&mut ob, "").changed() {
                        acts.push(el_with(Box::new(move |c| c.outside_only = Some(ob))));
                    }
                    ui.end_row();
                    let jn = sh.and_then(|s| s.join_style).unwrap_or_else(|| base.join());
                    label(ui, "Join Style", sh.and_then(|s| s.join_style).is_some());
                    egui::ComboBox::from_id_salt(("cls-join", slot, name, idx, el))
                        .selected_text(jn.label())
                        .show_ui(ui, |ui| {
                            for j in JoinStyle::ALL {
                                if ui.selectable_label(j == jn, j.label()).clicked() {
                                    acts.push(el_with(Box::new(move |c| c.join_style = Some(j))));
                                }
                            }
                        });
                    ui.end_row();
                }
                if matches!(look, Appearance::BorderFill | Appearance::BorderOutline) {
                    let lv = sh
                        .and_then(|s| s.border_level)
                        .unwrap_or_else(|| base.reach());
                    label(ui, "Level", sh.and_then(|s| s.border_level).is_some());
                    egui::ComboBox::from_id_salt(("cls-blvl", slot, name, idx, el))
                        .selected_text(lv.label())
                        .show_ui(ui, |ui| {
                            for l in BorderLevel::ALL {
                                if ui.selectable_label(l == lv, l.label()).clicked() {
                                    acts.push(el_with(Box::new(move |c| c.border_level = Some(l))));
                                }
                            }
                        });
                    ui.end_row();
                    let eh = sh.and_then(|s| s.extend_horizontal);
                    cls_num_row(
                        ui,
                        ("cls-eh", slot, name, idx, el),
                        "Extend Horizontal",
                        (eh.unwrap_or_else(|| base.extents()[0]), eh.is_some()),
                        (TextPlus::VALUES, 0.005),
                        |v| acts.push(el_with(Box::new(move |c| c.extend_horizontal = Some(v)))),
                    );
                    let ev = sh.and_then(|s| s.extend_vertical);
                    cls_num_row(
                        ui,
                        ("cls-ev", slot, name, idx, el),
                        "Extend Vertical",
                        (ev.unwrap_or_else(|| base.extents()[1]), ev.is_some()),
                        (TextPlus::VALUES, 0.005),
                        |v| acts.push(el_with(Box::new(move |c| c.extend_vertical = Some(v)))),
                    );
                    let rd = sh.and_then(|s| s.round);
                    cls_num_row(
                        ui,
                        ("cls-rd", slot, name, idx, el),
                        "Round",
                        (rd.unwrap_or_else(|| base.rounding()), rd.is_some()),
                        ((0.0, 1e6), 0.005),
                        |v| acts.push(el_with(Box::new(move |c| c.round = Some(v)))),
                    );
                }
                let sx = sh.and_then(|s| s.softness_x);
                cls_num_row(
                    ui,
                    ("cls-sx", slot, name, idx, el),
                    "Softness X",
                    (sx.unwrap_or_else(|| base.soft()[0]), sx.is_some()),
                    ((0.0, 1e6), 0.05),
                    |v| acts.push(el_with(Box::new(move |c| c.softness_x = Some(v)))),
                );
                let sy = sh.and_then(|s| s.softness_y);
                cls_num_row(
                    ui,
                    ("cls-sy", slot, name, idx, el),
                    "Softness Y",
                    (sy.unwrap_or_else(|| base.soft()[1]), sy.is_some()),
                    ((0.0, 1e6), 0.05),
                    |v| acts.push(el_with(Box::new(move |c| c.softness_y = Some(v)))),
                );
                let off = sh.and_then(|s| s.offset);
                cls_pair_row(
                    ui,
                    ("cls-soff", slot, name, idx, el),
                    "Offset",
                    (off.unwrap_or_else(|| base.shift()), off.is_some()),
                    (TextPlus::VALUES, 0.005),
                    |v| acts.push(el_with(Box::new(move |c| c.shading_offset = Some(v)))),
                );
                let oz = sh.and_then(|s| s.offset_z);
                cls_num_row(
                    ui,
                    ("cls-soz", slot, name, idx, el),
                    "Offset Z",
                    (oz.unwrap_or_else(|| base.lift()), oz.is_some()),
                    (TextPlus::VALUES, 0.005),
                    |v| acts.push(el_with(Box::new(move |c| c.shading_offset_z = Some(v)))),
                );
                let pr = sh.and_then(|s| s.priority);
                cls_num_row(
                    ui,
                    ("cls-pr", slot, name, idx, el),
                    "Priority",
                    (pr.unwrap_or_else(|| base.rank()), pr.is_some()),
                    (TextPlus::VALUES, 0.05),
                    |v| acts.push(el_with(Box::new(move |c| c.priority = Some(v)))),
                );
            });
            ui.data_mut(|d| d.insert_temp(el_id, el));
        }
    }
}

fn cls_num_row(
    ui: &mut egui::Ui,
    salt: impl egui::AsIdSalt,
    title: &str,
    (now, set): (f64, bool),
    ((lo, hi), speed): ((f64, f64), f64),
    mut on_commit: impl FnMut(f64),
) {
    label(ui, title, set);
    let id = ui.make_persistent_id(salt);
    let mut val = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(now);
    let r = ui.add_sized(
        [FIELD_WIDTH, 18.0],
        Number::new(&mut val)
            .speed(speed)
            .range(lo..=hi)
            .fixed_decimals(3),
    );
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, val));
    }
    if r.drag_stopped() || (r.changed() && !r.dragged()) {
        ui.data_mut(|d| d.remove::<f64>(id));
        if val != now {
            on_commit(val);
        }
    }
    ui.end_row();
}

fn cls_pair_row(
    ui: &mut egui::Ui,
    salt: impl egui::AsIdSalt,
    title: &str,
    (now, set): ([f64; 2], bool),
    ((lo, hi), speed): ((f64, f64), f64),
    mut on_commit: impl FnMut([f64; 2]),
) {
    label(ui, title, set);
    let id = ui.make_persistent_id(salt);
    let mut val = ui.data(|d| d.get_temp::<[f64; 2]>(id)).unwrap_or(now);
    let mut dragged = false;
    let mut commit = false;
    ui.horizontal(|ui| {
        for v in &mut val {
            let r = ui.add_sized(
                [FIELD_WIDTH, 18.0],
                Number::new(v).speed(speed).range(lo..=hi).fixed_decimals(3),
            );
            if r.dragged() {
                dragged = true;
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                commit = true;
            }
        }
    });
    if dragged {
        ui.data_mut(|d| d.insert_temp(id, val));
    }
    if commit {
        ui.data_mut(|d| d.remove::<[f64; 2]>(id));
        if val != now {
            on_commit(val);
        }
    }
    ui.end_row();
}

pub(super) fn modifier_marks(
    marks: &mut Vec<(usize, Option<Part>, EffectValue, KeyMark)>,
    slot: usize,
    t: &TextPlus,
    at: i64,
) {
    for (idx, m) in t.modifiers.iter().enumerate() {
        let num = (idx + 1) as u32;
        match m {
            TextModifier::TextScramble(ts) => {
                let mark = super::controls::frame_mark(ts.keys_of(EffectValue::Randomness), at);
                marks.push((
                    slot,
                    Some(Part::Modifier(num)),
                    EffectValue::Randomness,
                    mark,
                ));
            }
            TextModifier::Follower(f) => {
                for v in f.values() {
                    let mark = super::controls::frame_mark(f.keys_of(v), at);
                    marks.push((slot, Some(Part::Modifier(num)), v, mark));
                }
                for s in (1..=ShadingElement::ELEMENTS).map(|e| f.element(e)) {
                    for v in s.values() {
                        let mark = super::controls::frame_mark(s.keys_of(v), at);
                        let part = Some(Part::ModifierElement(num, s.element));
                        marks.push((slot, part, v, mark));
                    }
                }
            }
            TextModifier::CharacterLevelStyling(cls) => {
                let mark = KeyMark {
                    on: cls.style_keys.iter().any(|k| k.frame == at),
                    prev: cls.style_keys.iter().any(|k| k.frame < at),
                    next: cls.style_keys.iter().any(|k| k.frame > at),
                };
                marks.push((slot, Some(Part::Modifier(num)), EffectValue::Gradient, mark));
            }
            _ => {}
        }
    }
}
