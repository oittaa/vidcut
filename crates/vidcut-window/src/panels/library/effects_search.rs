use crate::bridge::Picked;
use eframe::egui;
use vidcut_commands::{
    ClipRef, ClipSet, ColorCommand, EditCommand, EditDissolve, GeneratorsAdd, GradeTarget,
    OneOrMany, Page, PictureCommand, PluginsAdd, Request,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    AudioTransition, Clip, ClipId, EffectType, GeneratorKind, PictureTransition, PluginFormat,
    Project, TrackKind,
};
use vidcut_project::plugins::PluginInfo;
use vidcut_project::sound_sets::{NoiseReductionSet, ReverbSet};
use vidcut_project::time::TimeSpec;

use super::effect_browser::GROUPS as EFFECT_GROUPS;
use super::generator_browser::CARDS as GENERATOR_CARDS;
use super::transition_browser::{
    AUDIO_GROUPS as AUDIO_TRANSITION_GROUPS, GROUPS as TRANSITION_GROUPS,
};
use crate::controls::dialog;
use crate::controls::theme;
use crate::panels::library::{
    ADJUSTMENT_KEY, AUDIO_NR_KEY, AUDIO_REVERB_KEY, LibraryAction, LibraryUi, audio_selection,
    audio_transition_key, effect_key, generator_key, pictured_selection, plugin_key,
    transition_key,
};
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;

#[derive(Clone, Debug, PartialEq)]
enum SearchHit {
    Video(String, EffectType),
    Generator(String, GeneratorKind),
    Adjustment(String),
    VideoTransition(String, PictureTransition),
    AudioTransition(String, AudioTransition),
    BuiltInAudio(String, &'static str),
    AudioPlugin(String, PluginFormat, String),
}

impl SearchHit {
    fn label(&self) -> &str {
        match self {
            Self::Video(label, _)
            | Self::Generator(label, _)
            | Self::Adjustment(label)
            | Self::VideoTransition(label, _)
            | Self::AudioTransition(label, _)
            | Self::BuiltInAudio(label, _)
            | Self::AudioPlugin(label, _, _) => label,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Video(_, kind) => effect_key(*kind).to_string(),
            Self::Generator(_, kind) => generator_key(*kind).to_string(),
            Self::Adjustment(_) => ADJUSTMENT_KEY.to_string(),
            Self::VideoTransition(_, kind) => transition_key(kind).to_string(),
            Self::AudioTransition(_, kind) => audio_transition_key(*kind).to_string(),
            Self::BuiltInAudio(_, "reverb") => AUDIO_REVERB_KEY.to_string(),
            Self::BuiltInAudio(_, _) => AUDIO_NR_KEY.to_string(),
            Self::AudioPlugin(_, format, id) => plugin_key(*format, id),
        }
    }
}

#[derive(Default)]
pub(super) struct EffectsSearch {
    open: bool,
    text: String,
    at: usize,
    focus: bool,
    favorites: bool,
}

#[derive(Default)]
struct SearchScope {
    video_effects: bool,
    generators: bool,
    video_transitions: bool,
    audio_transitions: bool,
    audio_nr: bool,
    audio_reverb: bool,
    favorites_only: bool,
}

fn found(
    text: &str,
    scope: &SearchScope,
    plugins: &[PluginInfo],
    favorites: &[String],
) -> Vec<SearchHit> {
    let text = text.trim().to_lowercase();
    let is_fav = |key: &str| favorites.iter().any(|k| k == key);
    let mut hits: Vec<(bool, bool, SearchHit)> = Vec::new();
    let mut push_if = |label: &str, extra: &str, hit: SearchHit| {
        let fav = is_fav(&hit.key());
        if scope.favorites_only && !fav {
            return;
        }
        let name = label.to_lowercase();
        if name.contains(&text) || extra.to_lowercase().contains(&text) {
            hits.push((!name.starts_with(&text), !fav, hit));
        }
    };
    if scope.video_effects {
        for (group, cards) in EFFECT_GROUPS {
            for (label, kind) in cards {
                push_if(label, group, SearchHit::Video((*label).to_string(), *kind));
            }
        }
    }
    if scope.generators {
        push_if(
            Clip::ADJUSTMENT_CLIP,
            "effects adjustment",
            SearchHit::Adjustment(Clip::ADJUSTMENT_CLIP.to_string()),
        );
        for (label, kind) in GENERATOR_CARDS {
            push_if(
                label,
                "generators",
                SearchHit::Generator((*label).to_string(), kind),
            );
        }
    }
    if scope.video_transitions {
        for (group, cards) in TRANSITION_GROUPS {
            for (label, kind) in cards {
                push_if(
                    label,
                    &format!("video transition {group}"),
                    SearchHit::VideoTransition((*label).to_string(), kind.clone()),
                );
            }
        }
    }
    if scope.audio_transitions {
        for (group, cards) in AUDIO_TRANSITION_GROUPS {
            for &(label, kind) in cards {
                push_if(
                    label,
                    &format!("audio transition dissolve fade {group}"),
                    SearchHit::AudioTransition(label.to_string(), kind),
                );
            }
        }
    }
    if scope.audio_nr {
        push_if(
            "Noise Reduction",
            "audio sound effect",
            SearchHit::BuiltInAudio("Noise Reduction".to_string(), "noise_reduction"),
        );
    }
    if scope.audio_reverb {
        push_if(
            "Reverb",
            "audio sound effect",
            SearchHit::BuiltInAudio("Reverb".to_string(), "reverb"),
        );
    }
    for info in plugins {
        let label = format!("{} ({})", info.name, info.format.label());
        let extra = format!("{} {} audio sound", info.category, info.format.label());
        push_if(
            &info.name,
            &extra,
            SearchHit::AudioPlugin(label, info.format, info.id.clone()),
        );
    }
    hits.sort_by_key(|(later, not_fav, _)| (*later, *not_fav));
    hits.into_iter().map(|(_, _, hit)| hit).collect()
}

fn search_allowed(page: Page) -> bool {
    matches!(page, Page::Cut | Page::Edit | Page::Color | Page::Audio)
}

pub(crate) struct SearchEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) sheet_id: &'a SheetId,
    pub(crate) page: Page,
    pub(crate) position: i64,
    pub(crate) selection: Picked<'a, ClipId>,
    pub(crate) color_clip: Option<ClipId>,
    pub(crate) color_target: Option<(GradeOf, u32)>,
    pub(crate) favorites: &'a [String],
    pub(crate) enabled_plugins: &'a [PluginInfo],
    pub(crate) audio_only_edit: bool,
    pub(crate) transition_params: &'a dyn Fn(&PictureTransition) -> Option<EditDissolve>,
    pub(crate) audio_transition_params: &'a dyn Fn(AudioTransition) -> Option<EditDissolve>,
}

fn effects_search_clips(env: &SearchEnv<'_>) -> Vec<ClipId> {
    let under = || {
        let p = env.project?;
        lookup::gallery::color_clip(p, env.sheet_id, env.position)
    };
    match env.page {
        Page::Color => env.color_clip.into_iter().collect(),
        Page::Cut | Page::Edit if env.selection.is_empty() => under().into_iter().collect(),
        Page::Cut | Page::Edit => env.project.map_or_else(Vec::new, |p| {
            pictured_selection(p, env.sheet_id, env.selection.iter())
        }),
        Page::Audio | Page::Effects | Page::Export => Vec::new(),
    }
}

fn audio_search_clips(env: &SearchEnv<'_>) -> Vec<ClipId> {
    let Some(p) = env.project else {
        return Vec::new();
    };
    let selected = audio_selection(p, env.sheet_id, env.selection.iter());
    if !selected.is_empty() {
        return selected;
    }
    if !env.selection.is_empty() {
        return Vec::new();
    }
    p.tracks(env.sheet_id)
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && !t.locked)
        .filter_map(|t| t.clips.under(env.position))
        .find(|c| c.audio.is_some())
        .map(|c| vec![c.id])
        .unwrap_or_default()
}

fn reverb_clips(env: &SearchEnv<'_>, audio_clips: &[ClipId]) -> Vec<ClipId> {
    let Some(p) = env.project else {
        return Vec::new();
    };
    audio_clips
        .iter()
        .copied()
        .filter(|&id| {
            p.find_clip(env.sheet_id, id).is_some_and(|(ti, _)| {
                p.tracks(env.sheet_id).at(ti).format.channels()
                    <= vidcut_project::reverb::MOST_CHANNELS
            })
        })
        .collect()
}

fn audio_dissolve_params(
    position: i64,
    audio_clips: &[ClipId],
    kind: AudioTransition,
) -> EditDissolve {
    EditDissolve {
        at: Some(TimeSpec::Frames(position)),
        clips: audio_clips.iter().copied().map(ClipRef::Id).collect(),
        picture: false,
        sound: true,
        audio_transition: Some(kind),
        ..EditDissolve::default()
    }
}

impl LibraryUi {
    pub(crate) fn open_effects_search(&mut self, page: Page) {
        if !search_allowed(page) {
            return;
        }
        let s = &mut self.effects_search;
        s.open = true;
        s.focus = true;
        s.at = 0;
    }

    pub(crate) fn effects_search_window(
        &mut self,
        ctx: &egui::Context,
        env: &SearchEnv<'_>,
    ) -> Vec<LibraryAction> {
        let mut out = Vec::new();
        if !self.effects_search.open {
            return out;
        }
        let page = env.page;
        if !search_allowed(page) {
            self.effects_search.open = false;
            return out;
        }
        let color_target = env.color_target.clone();
        let clips = effects_search_clips(env);
        let audio_clips = if page == Page::Color {
            Vec::new()
        } else {
            audio_search_clips(env)
        };
        let reverb_clips = reverb_clips(env, &audio_clips);
        let plugins: &[PluginInfo] = if audio_clips.is_empty() {
            &[]
        } else {
            env.enabled_plugins
        };
        let has_video_track = env.project.is_some_and(|p| {
            p.tracks(env.sheet_id)
                .iter()
                .any(|t| t.kind == TrackKind::Video && t.has_clips())
        });
        let has_audio_track = env.project.is_some_and(|p| {
            p.tracks(env.sheet_id)
                .iter()
                .any(|t| t.kind == TrackKind::Audio && t.has_clips())
        });
        let audio_only_edit = env.audio_only_edit;
        let has_selection = !env.selection.is_empty();
        let scope = match page {
            Page::Color => SearchScope {
                video_effects: color_target.is_some(),
                favorites_only: self.effects_search.favorites,
                ..SearchScope::default()
            },
            Page::Audio => SearchScope {
                audio_transitions: !audio_clips.is_empty() || has_audio_track,
                audio_nr: !audio_clips.is_empty(),
                audio_reverb: !reverb_clips.is_empty(),
                favorites_only: self.effects_search.favorites,
                ..SearchScope::default()
            },
            Page::Cut | Page::Edit => SearchScope {
                video_effects: !clips.is_empty(),
                generators: true,
                video_transitions: !audio_only_edit
                    && if has_selection {
                        !clips.is_empty()
                    } else {
                        has_video_track
                    },
                audio_transitions: if has_selection {
                    !audio_clips.is_empty()
                } else {
                    has_audio_track
                },
                audio_nr: !audio_clips.is_empty(),
                audio_reverb: !reverb_clips.is_empty(),
                favorites_only: self.effects_search.favorites,
            },
            Page::Effects | Page::Export => SearchScope::default(),
        };
        let favorites = env.favorites;
        let s = &mut self.effects_search;
        let mut open = true;
        let mut add: Option<SearchHit> = None;
        let mut toggle_fav: Option<String> = None;
        let mut changed = false;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let (up, down, enter) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
            )
        });
        let mut scope = scope;
        dialog::window(ctx, "Effects Search", &mut open, |ui| {
            dialog::form(ui, "effects-search-form", |ui| {
                dialog::row(ui, "Find", |ui| {
                    ui.horizontal(|ui| {
                        if dialog::search_line(ui, &mut s.text, &mut s.focus, 220.0) {
                            s.at = 0;
                            changed = true;
                        }
                        if ui.toggle_value(&mut s.favorites, "Favorites").clicked() {
                            s.at = 0;
                            changed = true;
                            scope.favorites_only = s.favorites;
                        }
                    });
                });
            });
            let mut found = found(&s.text, &scope, plugins, favorites);
            if page == Page::Color {
                found.retain(|hit| !matches!(hit, SearchHit::Video(_, EffectType::Keyer)));
            }
            let last = found.len().saturating_sub(1);
            if s.at > last {
                s.at = last;
            }
            if down {
                s.at = (s.at + 1).min(last);
            }
            if up {
                s.at = s.at.saturating_sub(1);
            }
            let room = ui.spacing();
            let text = ui.text_style_height(&egui::TextStyle::Body);
            let row = room.interact_size.y.max(text + 2.0 * room.button_padding.y);
            let rows = 10.0;
            let height = rows * row + (rows - 1.0) * room.item_spacing.y;
            egui::ScrollArea::vertical()
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if found.is_empty() {
                        ui.label("No Results Found");
                    }
                    for (k, hit) in found.iter().enumerate() {
                        let key = hit.key();
                        let is_fav = favorites.iter().any(|f| f == &key);
                        ui.horizontal(|ui| {
                            let star_color = if is_fav {
                                egui::Color32::from_rgb(240, 190, 50)
                            } else {
                                theme::colors().text_dim
                            };
                            let star =
                                egui::RichText::new(egui_phosphor::regular::STAR).color(star_color);
                            if ui
                                .add(egui::Button::new(star).frame(false))
                                .on_hover_text(if is_fav {
                                    "Remove Favorite"
                                } else {
                                    "Add Favorite"
                                })
                                .clicked()
                            {
                                toggle_fav = Some(key);
                            }
                            let row = ui.selectable_label(k == s.at, hit.label());
                            if k == s.at && (up || down || changed) {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                s.at = k;
                                add = Some(hit.clone());
                            }
                        });
                    }
                });
            let picked = found.get(s.at).cloned();
            dialog::footer(ui, |ui| {
                let ready = picked.is_some();
                if (dialog::main_button(ui, "Add", ready) || enter) && add.is_none() {
                    add = picked;
                }
                cancel |= ui.button("Cancel").clicked();
            });
        });
        if let Some(key) = toggle_fav {
            out.push(LibraryAction::ToggleFavorite(key));
        }
        if add.is_some() || cancel || !open {
            self.effects_search.open = false;
        }
        let gap = page == Page::Edit;
        let at = env.position;
        match add {
            Some(SearchHit::Video(_, kind)) => {
                if let Some((of, n)) = color_target {
                    let target = match of {
                        GradeOf::Timeline => GradeTarget {
                            timeline: true,
                            ..GradeTarget::default()
                        },
                        GradeOf::Clip(clip, layer) => GradeTarget {
                            clip: Some(ClipRef::Id(clip)),
                            layer: (layer > 1).then_some(layer),
                            ..GradeTarget::default()
                        },
                        GradeOf::Group(clip, group) => GradeTarget {
                            clip: Some(ClipRef::Id(clip)),
                            group: Some(group),
                            ..GradeTarget::default()
                        },
                    };
                    out.push(LibraryAction::Send(Box::new(Request::Color(
                        ColorCommand::GradeEffectAdd {
                            target,
                            node: Some(n),
                            kind,
                        },
                    ))));
                } else if !clips.is_empty() {
                    let clips = OneOrMany::Many(clips.into_iter().map(ClipRef::Id).collect());
                    out.push(LibraryAction::Send(Box::new(Request::Picture(
                        PictureCommand::EffectsAdd { clips, kind },
                    ))));
                }
            }
            Some(SearchHit::Generator(_, kind)) => {
                out.push(LibraryAction::Send(Box::new(Request::Picture(
                    PictureCommand::GeneratorsAdd(GeneratorsAdd {
                        at: Some(TimeSpec::Frames(at)),
                        gap,
                        ..GeneratorsAdd::new(kind)
                    }),
                ))));
            }
            Some(SearchHit::Adjustment(_)) => {
                out.push(LibraryAction::Send(Box::new(Request::Edit(
                    EditCommand::AdjustmentAdd {
                        at: Some(TimeSpec::Frames(at)),
                        duration: None,
                        track: None,
                        gap,
                    },
                ))));
            }
            Some(SearchHit::VideoTransition(_, kind)) => {
                let p = (env.transition_params)(&kind).unwrap_or_else(|| EditDissolve {
                    at: Some(TimeSpec::Frames(at)),
                    transition: kind,
                    sound: false,
                    ..EditDissolve::default()
                });
                out.push(LibraryAction::SendAsking(Box::new(Request::Edit(
                    EditCommand::EditDissolve(p),
                ))));
            }
            Some(SearchHit::AudioTransition(_, kind)) => {
                let p = (env.audio_transition_params)(kind)
                    .unwrap_or_else(|| audio_dissolve_params(at, &audio_clips, kind));
                out.push(LibraryAction::SendAsking(Box::new(Request::Edit(
                    EditCommand::EditDissolve(p),
                ))));
            }
            Some(SearchHit::BuiltInAudio(_, "reverb")) if !reverb_clips.is_empty() => {
                let mut set = ClipSet::new(OneOrMany::Many(
                    reverb_clips.into_iter().map(ClipRef::Id).collect(),
                ));
                set.reverb = Some(Some(ReverbSet {
                    on: Some(true),
                    ..ReverbSet::default()
                }));
                out.push(LibraryAction::Send(Box::new(Request::Edit(
                    EditCommand::ClipSet(set),
                ))));
            }
            Some(SearchHit::BuiltInAudio(_, field)) if !audio_clips.is_empty() => {
                if field == "noise_reduction" {
                    let mut set = ClipSet::new(OneOrMany::Many(
                        audio_clips.into_iter().map(ClipRef::Id).collect(),
                    ));
                    set.noise_reduction = Some(Some(NoiseReductionSet {
                        on: Some(true),
                        ..NoiseReductionSet::default()
                    }));
                    out.push(LibraryAction::Send(Box::new(Request::Edit(
                        EditCommand::ClipSet(set),
                    ))));
                }
            }
            Some(SearchHit::AudioPlugin(_, format, id)) if !audio_clips.is_empty() => {
                let clips = OneOrMany::Many(audio_clips.into_iter().map(ClipRef::Id).collect());
                out.push(LibraryAction::Send(Box::new(Request::Picture(
                    PictureCommand::PluginsAdd(PluginsAdd {
                        format: Some(format),
                        ..PluginsAdd::new(clips, id)
                    }),
                ))));
            }
            _ => {}
        }
        out
    }
}

impl crate::panels::library::LibraryUi {
    pub(crate) fn close_effects_search(&mut self) {
        self.effects_search.open = false;
    }

    pub(crate) fn effects_search_open(&self) -> bool {
        self.effects_search.open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_search_covers_generators_adjustment_transitions_and_audio_fx() {
        let scope = SearchScope {
            video_effects: true,
            generators: true,
            video_transitions: true,
            audio_transitions: true,
            audio_nr: true,
            audio_reverb: true,
            favorites_only: false,
        };
        let all = found("", &scope, &[], &[]);
        assert!(all.iter().any(|h| matches!(h, SearchHit::Adjustment(_))));
        assert!(
            all.iter()
                .any(|h| matches!(h, SearchHit::Generator(_, GeneratorKind::SolidColor)))
        );
        assert!(all.iter().any(|h| matches!(
            h,
            SearchHit::VideoTransition(_, PictureTransition::Dissolve)
        )));
        assert!(all.iter().any(|h| matches!(
            h,
            SearchHit::AudioTransition(_, kind)
                if *kind == AudioTransition::cross_fade(vidcut_project::model::FadeGain::Plus3Db)
        )));
        assert!(all.iter().any(|h| matches!(
            h,
            SearchHit::AudioTransition(_, kind)
                if *kind == AudioTransition::cross_fade(vidcut_project::model::FadeGain::ZeroDb)
        )));
        assert!(all.iter().any(|h| matches!(
            h,
            SearchHit::AudioTransition(_, kind)
                if *kind == AudioTransition::cross_fade(vidcut_project::model::FadeGain::Minus3Db)
        )));
        assert!(
            all.iter()
                .any(|h| matches!(h, SearchHit::BuiltInAudio(_, "noise_reduction")))
        );
        assert!(
            all.iter()
                .any(|h| matches!(h, SearchHit::BuiltInAudio(_, "reverb")))
        );
    }

    #[test]
    fn effects_search_filters_and_prioritizes_favorites() {
        let scope = SearchScope {
            video_effects: true,
            generators: true,
            video_transitions: true,
            audio_transitions: true,
            audio_nr: false,
            audio_reverb: false,
            favorites_only: false,
        };
        let favs = vec![
            "effect:vignette".to_string(),
            "generator:window".to_string(),
            "audio_transition:cross_fade_0db".to_string(),
        ];
        let all = found("", &scope, &[], &favs);
        assert_eq!(all[0].key(), "effect:vignette");
        assert_eq!(all[1].key(), "generator:window");
        assert_eq!(all[2].key(), "audio_transition:cross_fade_0db");

        let only_fav = SearchScope {
            favorites_only: true,
            ..scope
        };
        let filtered = found("", &only_fav, &[], &favs);
        let keys: Vec<String> = filtered.iter().map(SearchHit::key).collect();
        assert_eq!(
            keys,
            vec![
                "effect:vignette",
                "generator:window",
                "audio_transition:cross_fade_0db"
            ]
        );
    }

    #[test]
    fn effects_search_color_scope_shows_only_video_effects() {
        let scope = SearchScope {
            video_effects: true,
            ..SearchScope::default()
        };
        let hits = found("", &scope, &[], &[]);
        assert!(!hits.is_empty());
        assert!(hits.iter().all(|h| matches!(h, SearchHit::Video(_, _))));
    }

    #[test]
    fn effects_search_excludes_export_and_effects_pages() {
        assert!(search_allowed(Page::Cut));
        assert!(search_allowed(Page::Edit));
        assert!(search_allowed(Page::Color));
        assert!(search_allowed(Page::Audio));
        assert!(!search_allowed(Page::Export));
        assert!(!search_allowed(Page::Effects));
    }
}
