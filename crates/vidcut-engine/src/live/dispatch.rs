use crate::env::{AvEnv, Handed};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use vidcut_base::{Error, Result};
use vidcut_commands::{
    Answer, ClipRef, ColorAnswer, ColorCommand, EditCommand, Envelope, ExportCommand,
    GradeCopyAnswer, GuiPanel, MediaCommand, OneOrMany, PictureCommand, PoolMode, ProjectCommand,
    RegisterScope, Request, Response, ScreenshotTarget, SoundCommand, SubtitlesCommand,
    TimelineCommand, ViewerMode, WindowCommand,
};
use vidcut_core::editor::{
    compound_context, media_context, moved_to, resolve_bus_or_track, resolve_track,
    resolve_track_or_vca, resolve_track_there,
};
use vidcut_project::grade::GradeLevel;
use vidcut_project::model::{
    AngleChoice, AngleStep, ApplyKeys, ClipId, Copied, Format, Marks, TrackClip,
};
use vidcut_project::time::{Keyword, TimeSpec};
use vidcut_system::dirs;
use vidcut_system::threads::Work;

use super::clipboard::Held;
use super::helpers::*;
use super::player;
use super::*;
use vidcut_project::lookup;

fn resolve_track_ref(
    p: Option<&vidcut_project::Project>,
    sheet_id: &SheetId,
    track: &vidcut_commands::TrackOrBusRef,
) -> Result<vidcut_project::model::TrackId> {
    use vidcut_project::model::BusOrTrack;
    let p = p.ok_or_else(|| Error::invalid("Open a project first"))?;
    match track {
        vidcut_commands::TrackOrBusRef::Id(BusOrTrack::Track(id)) => p
            .tracks(sheet_id)
            .by_id(*id)
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no track {id}"))),
        vidcut_commands::TrackOrBusRef::Slot(slot) => p
            .tracks(sheet_id)
            .by_slot(*slot)
            .map(|t| t.id)
            .ok_or_else(|| Error::not_found(format!("no track {slot}"))),
        vidcut_commands::TrackOrBusRef::Id(BusOrTrack::Bus(id)) => {
            Err(Error::not_found(format!("no track {id}")))
        }
        vidcut_commands::TrackOrBusRef::Name(name) => {
            Err(Error::not_found(format!("no track {name}")))
        }
    }
}

fn resolve_bus_or_track_ref(
    p: Option<&vidcut_project::Project>,
    sheet_id: &SheetId,
    track: &vidcut_commands::TrackOrBusRef,
) -> Result<vidcut_project::model::BusOrTrack> {
    let p = p.ok_or_else(|| Error::invalid("Open a project first"))?;
    resolve_bus_or_track(p, sheet_id, track)
}

fn resolve_track_or_vca_ref(
    p: Option<&vidcut_project::Project>,
    sheet_id: &SheetId,
    strip: &vidcut_commands::TrackOrVcaRef,
) -> Result<vidcut_project::model::TrackOrVca> {
    let p = p.ok_or_else(|| Error::invalid("Open a project first"))?;
    resolve_track_or_vca(p, sheet_id, strip)
}

pub(super) fn inspector_track_target(
    p: Option<&vidcut_project::Project>,
    sheet_id: &SheetId,
    track: Option<vidcut_commands::TrackOrBusRef>,
) -> Result<Option<vidcut_project::model::TrackId>> {
    match track {
        None => Ok(None),
        Some(vidcut_commands::TrackOrBusRef::Name(s)) if s.is_empty() => Ok(None),
        Some(t) => resolve_track_ref(p, sheet_id, &t).map(Some),
    }
}

fn set_layout_prefs(locked: Option<bool>, active: Option<String>) -> Result<()> {
    crate::preferences::set_layout(locked, active)
}

impl Live {
    pub(super) fn dispatch(&mut self, envelope: Envelope, job: &Job) -> Step {
        let sheet_id = &self.sheet();
        let request = envelope.request.clone();
        let loads = matches!(
            request,
            Request::Window(WindowCommand::PlayerSeek { .. } | WindowCommand::PlayerStep { .. })
                | Request::Project(ProjectCommand::ProjectOpen(_))
        );
        if request.is_live() && !loads && self.timeline_due {
            self.refresh_timeline(None);
        }
        match request {
            Request::Window(WindowCommand::ViewerGuides(patch)) => {
                match crate::preferences::set_guides(&patch, envelope.dry_run) {
                    Ok(a) => {
                        if !envelope.dry_run {
                            self.guides = a.guides;
                        }
                        Step::Now(Ok(Response {
                            result: vidcut_commands::Answer::Window(
                                vidcut_commands::WindowAnswer::ViewerGuides(a),
                            ),
                            ..Response::default()
                        }))
                    }
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::Window(WindowCommand::ViewerScopes(patch)) => {
                match crate::preferences::set_scopes(&patch, envelope.dry_run) {
                    Ok(a) => {
                        if !envelope.dry_run {
                            self.scopes = a.scopes;
                        }
                        Step::Now(Ok(Response {
                            result: vidcut_commands::Answer::Window(
                                vidcut_commands::WindowAnswer::ViewerScopes(a),
                            ),
                            ..Response::default()
                        }))
                    }
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::Picture(PictureCommand::EffectsFavorites {
                add,
                remove,
                toggle,
            }) => {
                match crate::preferences::set_favorite_effects(
                    add.as_deref(),
                    remove.as_deref(),
                    toggle.as_deref(),
                    envelope.dry_run,
                ) {
                    Ok(favorites) => {
                        if !envelope.dry_run {
                            self.favorite_effects = Arc::new(favorites.clone());
                        }
                        Step::Now(Ok(Response {
                            result: vidcut_commands::Answer::Picture(
                                vidcut_commands::PictureAnswer::EffectsFavorites(
                                    vidcut_commands::EffectsFavoritesAnswer { favorites },
                                ),
                            ),
                            ..Response::default()
                        }))
                    }
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::Project(ProjectCommand::CacheClear { projects }) => {
                Step::Now(self.cache_clear(&projects.to_vec(), envelope.dry_run))
            }
            Request::Project(ProjectCommand::RegistersList { scope }) => {
                self.refresh_registers();
                let store = (self.project.as_ref()).map(OpenProject::store_between_saves);
                Step::Now(
                    crate::registers::list(store, scope, &self.registers_dir).map(|a| Response {
                        result: vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::RegistersList(a),
                        ),
                        ..Response::default()
                    }),
                )
            }
            Request::Project(ProjectCommand::RegistersClear { slot, scope }) => {
                let store = (self.project.as_ref()).map(OpenProject::store_between_saves);
                let (reply, updated) = match crate::registers::clear(
                    store,
                    &self.registers_dir,
                    slot,
                    scope,
                    envelope.dry_run,
                ) {
                    Ok(res) => res,
                    Err(e) => return Step::Now(Err(e)),
                };
                if let Some(list) = updated {
                    let regs = Arc::make_mut(&mut self.registers);
                    match scope {
                        RegisterScope::Project => regs.project = list,
                        RegisterScope::Global => regs.global = list,
                    }
                    self.dirty = true;
                }
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::RegistersClear(reply),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }))
            }
            r if r.is_projectless() => Step::Task(
                Work::Interactive,
                Box::new(move |_| crate::session::run(None, envelope)),
            ),
            Request::Project(ProjectCommand::ProjectOpen(vidcut_commands::ProjectOpen {
                path,
                create,
                force,
                save_as,
                fps,
                width,
                height,
                drop_frame,
            })) => {
                let format = crate::session::size(width, height).map(|size| Format {
                    fps,
                    size,
                    drop_frame,
                    ..Format::default()
                });
                if vidcut_project::lookup::timelines::is_timeline_file(&path) {
                    let target = save_as.unwrap_or_else(|| path.with_extension("vidcut"));
                    let format = match format {
                        Ok(format) => format,
                        Err(e) => return Step::Now(Err(e)),
                    };
                    if envelope.dry_run {
                        return Step::Task(
                            Work::Interactive,
                            Box::new(move |_| {
                                let (project, path, warnings) = crate::session::create_from_otio(
                                    &target, &path, &format, true,
                                )?;
                                Ok(Response {
                                    result: vidcut_commands::Answer::Project(
                                        vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                            vidcut_commands::ProjectOpenAnswer::Created(Box::new(
                                                vidcut_commands::ProjectCreateAnswer {
                                                    project: path,
                                                    settings: project.settings,
                                                    warnings,
                                                },
                                            )),
                                        )),
                                    ),
                                    ..Response::default()
                                })
                            }),
                        );
                    }
                    return Step::Make(Box::new(move || {
                        crate::session::create_from_otio(&target, &path, &format, false)
                            .map(|(_, path, warnings)| (path, warnings))
                    }));
                }
                if save_as.is_some() {
                    return Step::Now(Err(Error::usage(
                        "save_as is for opening an OpenTimelineIO file",
                    )));
                }
                Step::Now(
                    format
                        .and_then(|format| to_make(&path, create, force, &format))
                        .and_then(|new| self.open_project(&path, new))
                        .map(|()| {
                            let (state, track_names) = self.state_answer();
                            Response {
                                rev: self.project.as_ref().map_or(0, |p| p.project().rev),
                                result: vidcut_commands::Answer::Project(
                                    vidcut_commands::ProjectAnswer::ProjectOpen(Box::new(
                                        vidcut_commands::ProjectOpenAnswer::State(Box::new(state)),
                                    )),
                                ),
                                track_names,
                                ..Response::default()
                            }
                        }),
                )
            }
            Request::Window(WindowCommand::ViewerSet(vidcut_commands::ViewerSet {
                mut mode,
                display,
                reset_timer1,
                paste,
                angle,
                alone,
                multicam,
                tracks,
                multicam_grid,
                multicam_page,
            })) => {
                self.follow_page();
                if let Some(t) = tracks {
                    self.angle_tracks = t;
                }
                if let Some(on) = multicam {
                    self.multicam = on;
                    mode = mode.or(on.then_some(ViewerMode::Timeline));
                }
                if let Some(g) = multicam_grid {
                    let angles = self.grid_angles();
                    let first = (self.shown_page() - 1) as usize * self.multicam_grid.cells(angles);
                    self.multicam_grid = g;
                    self.multicam_page = (first / g.cells(angles)) as u32 + 1;
                }
                if let Some(c) = multicam_page {
                    let (shown, pages) = (self.shown_page(), self.grid_pages());
                    self.multicam_page = match c {
                        AngleChoice::Number(n) => n.clamp(1, pages),
                        AngleChoice::Step(AngleStep::Next) => (shown + 1).min(pages),
                        AngleChoice::Step(AngleStep::Previous) => (shown - 1).max(1),
                    };
                }
                let grid = multicam_grid.is_some() || multicam_page.is_some();
                let rest = mode.is_some()
                    || display.is_some()
                    || reset_timer1
                    || paste.is_some()
                    || angle.is_some()
                    || alone.is_some();
                match rest || (multicam.is_none() && tracks.is_none() && !grid) {
                    true => self.viewer_set(mode, display, reset_timer1, paste, angle, alone),
                    false => {
                        self.dirty = true;
                        Step::Now(Ok(
                            self.state_response_as(vidcut_commands::WindowAnswer::ViewerSet)
                        ))
                    }
                }
            }
            Request::Window(WindowCommand::ViewerMarksSet(vidcut_commands::ViewerMarksSet {
                mark_in,
                out,
                duration,
                ripple,
                slip,
                alone,
            })) => {
                let marks = (mark_in.as_ref(), out.as_ref(), duration.as_ref());
                Step::Now(match self.open_timeline_clip().cloned() {
                    Some(t) => self.trim_timeline_clip(&t, marks, (ripple, slip, alone)),
                    None if ripple || slip || alone => Err(Error::usage(
                        "ripple, slip and alone go with a timeline clip in the viewer",
                    )),
                    None => self.viewer_marks_set(marks.0, marks.1, marks.2),
                })
            }
            Request::Window(WindowCommand::ViewerMarksClear {})
                if self.open_timeline_clip().is_some() =>
            {
                Step::Now(Err(Error::invalid(
                    "a timeline clip keeps its In and Out: set new ones to trim it",
                )))
            }
            Request::Window(WindowCommand::ViewerMarksClear {})
                if self.open_compound().is_some() =>
            {
                let compound = self.open_compound().map(vidcut_commands::TimelineRef::Id);
                let clear = Request::Media(MediaCommand::MediaMarksClear {
                    media: None,
                    compound,
                    timeline: None,
                    part: None,
                });
                Step::Now(
                    self.edit(Envelope::new(clear), Origin::Session)
                        .map(|mut r| {
                            r.result = vidcut_commands::Answer::Window(
                                vidcut_commands::WindowAnswer::ViewerMarksClear(None),
                            );
                            r
                        }),
                )
            }
            Request::Window(WindowCommand::ViewerMarksClear {})
                if self.open_source_timeline().is_some() =>
            {
                let timeline = self
                    .open_source_timeline()
                    .map(vidcut_commands::TimelineRef::Id);
                let clear = Request::Media(MediaCommand::MediaMarksClear {
                    media: None,
                    compound: None,
                    timeline,
                    part: None,
                });
                Step::Now(
                    self.edit(Envelope::new(clear), Origin::Session)
                        .map(|mut r| {
                            r.result = vidcut_commands::Answer::Window(
                                vidcut_commands::WindowAnswer::ViewerMarksClear(None),
                            );
                            r
                        }),
                )
            }
            Request::Window(WindowCommand::ViewerMarksClear {}) => {
                *self.viewer_marks_mut() = Marks::default();
                self.sync_loop();
                self.dirty = true;
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::ViewerMarksClear(Some(
                            vidcut_commands::MediaMarksAnswer::from(&Marks::default()),
                        )),
                    ),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::ViewerLoad(vidcut_commands::ViewerLoad {
                media,
                clip,
                compound,
                timeline,
                generator,
                settings,
                at,
            })) => match self.viewer_load(
                media,
                clip.as_ref(),
                compound.as_ref(),
                timeline.as_ref(),
                (generator, &settings),
                at.as_ref(),
            ) {
                Ok(motion) => self
                    .end_multicam()
                    .shown_as(motion, vidcut_commands::WindowAnswer::ViewerLoad),
                Err(e) => Step::Now(Err(e)),
            },
            Request::Window(WindowCommand::ViewerMatchFrame {
                clip,
                viewer,
                inner,
            }) => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let opens = clip.is_some() || inner || self.viewer == ViewerMode::Timeline;
                match self.match_frame(clip.as_ref(), inner) {
                    Ok(motion) if opens => self
                        .end_multicam()
                        .shown_as(motion, vidcut_commands::WindowAnswer::ViewerMatchFrame),
                    Ok(motion) => {
                        self.shown_as(motion, vidcut_commands::WindowAnswer::ViewerMatchFrame)
                    }
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::Window(WindowCommand::ViewerSwap {}) => match self.swap_timeline_source() {
                Ok(motion) => self
                    .end_multicam()
                    .shown_as(motion, vidcut_commands::WindowAnswer::ViewerSwap),
                Err(e) => Step::Now(Err(e)),
            },
            Request::Window(WindowCommand::ViewerFrame { mode }) => {
                self.viewer_frame = mode;
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::ViewerFrame)
                ))
            }
            Request::Window(WindowCommand::PlayerPlay {
                speed,
                viewer,
                smooth,
            }) => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let omitted = speed.is_none();
                let speed = speed.unwrap_or(1.0);
                if !speed.is_finite() || speed == 0.0 || speed.abs() > MAX_SPEED {
                    return Step::Now(Err(Error::usage(format!(
                        "speed must be non-zero, within ±{MAX_SPEED}"
                    ))));
                }
                if omitted && self.fast_review {
                    self.play_reviewed();
                } else {
                    self.review_speed = None;
                    self.play_with(speed, smooth);
                }
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerPlay)
                ))
            }
            Request::Window(WindowCommand::PlayerPause { viewer }) => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                self.review_speed = None;
                self.player.pause();
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerPause)
                ))
            }
            Request::Window(WindowCommand::PlayerToggle { viewer }) => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                if self.player.playing() {
                    self.review_speed = None;
                    self.player.pause();
                } else if self.fast_review {
                    self.play_reviewed();
                } else {
                    self.review_speed = None;
                    self.play(1.0);
                }
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerToggle)
                ))
            }
            Request::Window(WindowCommand::PlayerSeek { at, viewer, .. }) => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let id = PlayerId::of(self.viewer);
                let target = match self.viewer_context() {
                    Ok(c) => c.resolve_from(&at, self.player.position(id)),
                    Err(e) => return Step::Now(Err(e)),
                };
                match target {
                    Ok(frame) => {
                        let motion = self.seek(id, frame, true);
                        self.shown_as(motion, vidcut_commands::WindowAnswer::PlayerSeek)
                    }
                    Err(e) => Step::Now(Err(e.into())),
                }
            }
            Request::Window(WindowCommand::PlayerStep(vidcut_commands::PlayerStep {
                frames,
                viewer,
            })) => {
                if let Err(e) = self.use_viewer(viewer) {
                    return Step::Now(Err(e));
                }
                let id = PlayerId::of(self.viewer);
                if id == PlayerId::Timeline && self.timeline_due {
                    self.refresh_timeline(None);
                }
                let motion = self.player.step(frames);
                self.shown_as(Some(motion), vidcut_commands::WindowAnswer::PlayerStep)
            }
            Request::Window(WindowCommand::PlayerState {}) => Step::Now(Ok(
                self.state_response_as(vidcut_commands::WindowAnswer::PlayerState)
            )),
            Request::Sound(SoundCommand::MixerPreview { strip, volume_db }) => {
                use vidcut_commands::StripRef;
                use vidcut_project::model::Strip;
                let heard = match &strip {
                    StripRef::Id(Strip::Bus(id)) => self.player.preview_bus(*id, volume_db),
                    StripRef::Id(Strip::Vca(id)) => self.preview_vca(*id, volume_db),
                    StripRef::Id(Strip::Track(id)) => {
                        match self
                            .project
                            .as_ref()
                            .and_then(|o| o.project().tracks(sheet_id).by_id(*id))
                            .map(|t| t.id)
                        {
                            Some(id) => self.player.preview_fader(id, volume_db),
                            None => self.player.timeline_playing().then_some(false),
                        }
                    }
                    StripRef::Slot(slot) => {
                        match self
                            .project
                            .as_ref()
                            .and_then(|o| o.project().tracks(sheet_id).by_slot(*slot))
                            .map(|t| t.id)
                        {
                            Some(id) => self.player.preview_fader(id, volume_db),
                            None => self.player.timeline_playing().then_some(false),
                        }
                    }
                    StripRef::Name(_) => self.player.timeline_playing().then_some(false),
                };
                match heard {
                    None => Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Sound(
                            vidcut_commands::SoundAnswer::MixerPreview(
                                vidcut_commands::MixerPreviewAnswer { live: false },
                            ),
                        ),
                        ..Response::default()
                    })),
                    Some(true) => Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Sound(
                            vidcut_commands::SoundAnswer::MixerPreview(
                                vidcut_commands::MixerPreviewAnswer { live: true },
                            ),
                        ),
                        ..Response::default()
                    })),
                    Some(false) => match &strip {
                        StripRef::Id(Strip::Bus(id)) => Step::Now(Err(Error::not_found(format!(
                            "the timeline has no bus {id}"
                        )))),
                        StripRef::Id(Strip::Vca(id)) => {
                            Step::Now(Err(Error::not_found(format!("the timeline has no {id}"))))
                        }
                        StripRef::Id(Strip::Track(id)) => {
                            let label = self
                                .project
                                .as_ref()
                                .and_then(|o| o.project().tracks(sheet_id).place_of(*id))
                                .unwrap_or_else(|| id.to_string());
                            Step::Now(Err(Error::media(format!(
                                "{label} has no sound in the timeline's mix"
                            ))))
                        }
                        StripRef::Slot(slot) => Step::Now(Err(Error::media(format!(
                            "{slot} has no sound in the timeline's mix"
                        )))),
                        StripRef::Name(name) => Step::Now(Err(Error::media(format!(
                            "{name} has no sound in the timeline's mix"
                        )))),
                    },
                }
            }
            Request::Sound(SoundCommand::LoudnessGet {}) => Step::Now(Ok(
                self.loudness_response(vidcut_commands::SoundAnswer::LoudnessGet)
            )),
            Request::Sound(SoundCommand::LoudnessSet { running, absolute }) => {
                if let Some(on) = running {
                    let mut meter = self
                        .player
                        .loudness()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if on {
                        meter.start();
                    } else {
                        meter.pause();
                    }
                }
                if let Some(a) = absolute {
                    self.loudness_absolute = a;
                }
                Step::Now(Ok(
                    self.loudness_response(vidcut_commands::SoundAnswer::LoudnessSet)
                ))
            }
            Request::Sound(SoundCommand::LoudnessReset {}) => {
                (self.player.loudness().lock())
                    .unwrap_or_else(|e| e.into_inner())
                    .reset();
                Step::Now(Ok(
                    self.loudness_response(vidcut_commands::SoundAnswer::LoudnessReset)
                ))
            }
            Request::Window(WindowCommand::PlayerAudioScrubbing { on }) => {
                self.audio_scrubbing = on.unwrap_or(!self.audio_scrubbing);
                self.player.set_scrubbing(self.audio_scrubbing);
                Step::Now(Ok(self.state_response_as(
                    vidcut_commands::WindowAnswer::PlayerAudioScrubbing,
                )))
            }
            Request::Window(WindowCommand::PlayerPostRoll { on }) => {
                let next = on.unwrap_or(!self.playback_post_roll);
                if next != self.playback_post_roll {
                    self.playback_post_roll = next;
                    self.schedule_timeline();
                }
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerPostRoll)
                ))
            }
            Request::Window(WindowCommand::PlayerLoop { on }) => {
                self.looping = on.unwrap_or(!self.looping);
                self.sync_loop();
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerLoop)
                ))
            }
            Request::Window(WindowCommand::PlayerBounds {
                from,
                to,
                looping,
                ping_pong,
            }) => {
                let wrap = match (looping, ping_pong) {
                    (false, _) => player::Wrap::Stop,
                    (true, false) => player::Wrap::Loop,
                    (true, true) => player::Wrap::PingPong,
                };
                let bounds = match (from, to) {
                    (Some(a), Some(b)) if b > a => Some(((a, b), wrap)),
                    (None, None) => None,
                    _ => {
                        return Step::Now(Err(Error::usage(
                            "player.bounds needs both from and to, with to after from",
                        )));
                    }
                };
                self.player.set_bounds(bounds);
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerBounds)
                ))
            }
            Request::Window(WindowCommand::PlayerFastReview { on }) => {
                self.fast_review = on.unwrap_or(!self.fast_review);
                let id = PlayerId::of(self.viewer);
                let snap = self.player.snap(id);
                if self.fast_review {
                    if snap.playing && (snap.speed - 1.0).abs() < 0.001 {
                        self.play_reviewed();
                    }
                } else if self.review_speed.take().is_some() && snap.playing {
                    self.play(1.0);
                }
                Step::Now(Ok(self.state_response_as(
                    vidcut_commands::WindowAnswer::PlayerFastReview,
                )))
            }
            Request::Window(WindowCommand::PlayerStats { show }) => {
                self.stats = show.unwrap_or(!self.stats);
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerStats)
                ))
            }
            Request::Project(ProjectCommand::CacheStatus {}) => match &self.project {
                Some(open) => {
                    let status = self
                        .render
                        .status(open.project(), sheet_id, envelope.dry_run);
                    Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::CacheStatus(Box::new(status)),
                        ),
                        dry_run: envelope.dry_run,
                        ..Response::default()
                    }))
                }
                None => Step::Now(Err(no_project())),
            },
            Request::Project(ProjectCommand::CacheRender {}) => match &self.project {
                Some(open) => {
                    let status = match envelope.dry_run {
                        true => self.render.status(open.project(), sheet_id, true),
                        false => {
                            let at = self.player.position(TIMELINE);
                            self.render.render_now(open.project(), sheet_id, at)
                        }
                    };
                    Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Project(
                            vidcut_commands::ProjectAnswer::CacheRender(Box::new(status)),
                        ),
                        dry_run: envelope.dry_run,
                        ..Response::default()
                    }))
                }
                None => Step::Now(Err(no_project())),
            },
            Request::Project(ProjectCommand::CacheDelete { what, clips }) => {
                Step::Now(self.cache_delete(what, clips, envelope.dry_run))
            }
            Request::Window(WindowCommand::PlayerMute { mute }) => {
                let mute = mute.unwrap_or(!self.player.muted());
                self.player.set_muted(mute);
                Step::Now(Ok(
                    self.state_response_as(vidcut_commands::WindowAnswer::PlayerMute)
                ))
            }
            Request::Media(MediaCommand::PoolSet(vidcut_commands::PoolSet {
                bin,
                sort,
                descending,
                view,
                search,
            })) => {
                let cards = |mode: PoolMode| mode == PoolMode::Metadata;
                let tape = bin.is_some()
                    || sort.is_some()
                    || descending.is_some()
                    || view.is_some_and(|v| cards(v) != cards(self.pool.view));
                if let Some(b) = bin {
                    let known = b.is_empty()
                        || self
                            .project
                            .as_ref()
                            .is_some_and(|o| o.project().bins.contains(&b));
                    if !known {
                        return Step::Now(Err(Error::not_found(format!("no bin {b:?}"))));
                    }
                    self.pool.bin = b;
                }
                if let Some(s) = sort {
                    self.pool.sort = s;
                }
                if let Some(d) = descending {
                    self.pool.descending = d;
                }
                if let Some(v) = view {
                    self.pool.view = v;
                }
                if let Some(s) = search {
                    self.pool.search = s;
                }
                if tape {
                    self.refresh_source();
                }
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::PoolSet(
                        vidcut_commands::PoolViewAnswer {
                            bin: self.pool.bin.clone(),
                            sort: self.pool.sort,
                            descending: self.pool.descending,
                            view: self.pool.view,
                            search: self.pool.search.clone(),
                        },
                    )),
                    ..Response::default()
                }))
            }
            Request::Timeline(TimelineCommand::SelectionGet {}) => {
                let state = self.renderer.gui_state();
                let tracks = track_places(self.project.as_ref(), sheet_id);
                let (sel, track_names) = selection_answer(&self.selection, state.as_ref(), &tracks);
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Timeline(
                        vidcut_commands::TimelineAnswer::SelectionGet(Box::new(sel)),
                    ),
                    track_names,
                    ..Response::default()
                }))
            }
            Request::Timeline(TimelineCommand::SelectionSet(vidcut_commands::SelectionSet {
                clips,
                cues,
                media,
                thumbnails,
                stills,
                edit,
                track,
                side,
                add,
                clear,
                ranges,
            })) => {
                let mut changes = Vec::new();
                if clear {
                    changes.push(GuiChange::Deselect);
                }
                match (edit, track) {
                    (Some(at), track) => {
                        let open = match self.project.as_ref() {
                            Some(o) => o,
                            None => return Step::Now(Err(no_project())),
                        };
                        let p = open.project();
                        let track_id = match track {
                            Some(name) => match resolve_track_there(p, sheet_id, &name) {
                                Ok(id) => id,
                                Err(e) => return Step::Now(Err(e)),
                            },
                            None => match p
                                .tracks(sheet_id)
                                .id_of_slot(vidcut_project::model::TrackSlot::MAIN)
                            {
                                Some(id) => id,
                                None => {
                                    return Step::Now(Err(Error::not_found("there is no V1")));
                                }
                            },
                        };
                        let near = match p
                            .time_context(sheet_id, Some(self.player.position(TIMELINE)))
                            .resolve(&at)
                        {
                            Ok(f) => f,
                            Err(e) => return Step::Now(Err(e.into())),
                        };
                        changes.push(GuiChange::SelectEdit {
                            near,
                            track: track_id,
                            side: side.unwrap_or_default(),
                            add,
                        });
                    }
                    (None, Some(_)) => {
                        return Step::Now(Err(Error::usage(
                            "track goes with edit: it names the track of the edit to select",
                        )));
                    }
                    (None, None) if add => {
                        return Step::Now(Err(Error::usage(
                            "add goes with edit: it names the edit to add or take out",
                        )));
                    }
                    (None, None) => changes.extend(side.map(GuiChange::EditSide)),
                }
                let clips = match clips {
                    None if clear => Some(OneOrMany::Many(Vec::new())),
                    c => c,
                };
                let cues = match cues {
                    None if clear => Some(OneOrMany::Many(Vec::new())),
                    c => c,
                };
                let ranges = match ranges {
                    None if clear => Some(Vec::new()),
                    r => r,
                };
                if let Err(e) = self.set_selection(clips, cues, media, (thumbnails, stills), ranges)
                {
                    return Step::Now(Err(e));
                }
                let tracks = track_places(self.project.as_ref(), sheet_id);
                if changes.is_empty() {
                    let state = self.renderer.gui_state();
                    let (sel, track_names) =
                        selection_answer(&self.selection, state.as_ref(), &tracks);
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Timeline(
                            vidcut_commands::TimelineAnswer::SelectionSet(Box::new(sel)),
                        ),
                        track_names,
                        ..Response::default()
                    }));
                }
                let selection = self.selection.clone();
                self.gui_change_typed(changes, move |s| {
                    let (sel, names) = selection_answer(&selection, Some(&s), &tracks);
                    (
                        vidcut_commands::Answer::Timeline(
                            vidcut_commands::TimelineAnswer::SelectionSet(Box::new(sel)),
                        ),
                        names,
                    )
                })
            }
            Request::Window(WindowCommand::GuiScreenshot { out, target }) => match target {
                ScreenshotTarget::Viewer => {
                    if self.settled() {
                        let id = self.capture_viewer();
                        Step::Wait(Until::Capture {
                            id,
                            out,
                            player: Some(PlayerId::of(self.viewer)),
                        })
                    } else {
                        Step::Wait(Until::Settled { out })
                    }
                }
                ScreenshotTarget::Window => {
                    let id = self.next_capture;
                    self.next_capture += 1;
                    let tx = self.tx.clone();
                    self.renderer.capture_window(Box::new(move |result| {
                        let _ = tx.send(Msg::Captured { id, result });
                    }));
                    Step::Wait(Until::Capture {
                        id,
                        out,
                        player: None,
                    })
                }
            },
            Request::Window(WindowCommand::GuiLog { since, limit }) => {
                let kept = vidcut_log::commands_after(since.unwrap_or(0));
                let limit = limit.unwrap_or(100).max(1);
                let skip = kept.len().saturating_sub(limit);
                let entries: Vec<vidcut_commands::GuiLogEntry> = kept[skip..]
                    .iter()
                    .map(|k| {
                        let c = &k.command;
                        let time = k.time.duration_since(SystemTime::UNIX_EPOCH);
                        vidcut_commands::GuiLogEntry {
                            seq: k.seq,
                            time: time.map_or(0.0, |d| d.as_secs_f64()),
                            origin: c.origin.to_string(),
                            method: c.name.to_string(),
                            summary: c.summary.clone(),
                            ok: c.error.is_none(),
                            rev: c.rev,
                            changed: c.changed,
                            nanos: u64::try_from(c.took.as_nanos()).unwrap_or(u64::MAX),
                            error: c.error.clone(),
                        }
                    })
                    .collect();
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(vidcut_commands::WindowAnswer::GuiLog(
                        entries,
                    )),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::GuiWindow(vidcut_commands::GuiWindow {
                size,
                position,
                minimized,
                maximized,
                fullscreen,
            })) => {
                if let Some([w, h]) = size
                    && !(w >= 320.0 && h >= 240.0 && w <= 16384.0 && h <= 16384.0)
                {
                    return Step::Now(Err(Error::usage(
                        "size must be within 320x240..16384x16384",
                    )));
                }
                if let Some([x, y]) = position
                    && !(x.abs() <= 65536.0 && y.abs() <= 65536.0)
                {
                    return Step::Now(Err(Error::usage("position must be within -65536..65536")));
                }
                self.renderer.window(WindowChange {
                    size,
                    position,
                    minimized,
                    maximized,
                    fullscreen,
                });
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::GuiWindow,
                    ),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::GuiQuit {}) => {
                self.renderer.quit();
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(vidcut_commands::WindowAnswer::GuiQuit),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::Inspector,
                track,
                ..
            })) => match inspector_track_target(
                self.project.as_ref().map(|o| o.project()),
                sheet_id,
                track,
            ) {
                Ok(target) => self.gui_state_change(
                    vec![GuiChange::InspectTrack(target)],
                    vidcut_commands::WindowAnswer::GuiShow,
                ),
                Err(e) => Step::Now(Err(e)),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::Equalizer,
                track,
                ..
            })) => match track {
                Some(t) => match resolve_track_ref(
                    self.project.as_ref().map(|o| o.project()),
                    sheet_id,
                    &t,
                ) {
                    Ok(id) => self.gui_state_change(
                        vec![GuiChange::Equalizer(id)],
                        vidcut_commands::WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                },
                None => Step::Now(Err(Error::usage("give the track of the equalizer"))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::Dynamics,
                track,
                ..
            })) => match track {
                Some(t) => match resolve_bus_or_track_ref(
                    self.project.as_ref().map(|o| o.project()),
                    sheet_id,
                    &t,
                ) {
                    Ok(id) => self.gui_state_change(
                        vec![GuiChange::Dynamics(id)],
                        vidcut_commands::WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                },
                None => Step::Now(Err(Error::usage(
                    "give the track or the bus of the dynamics",
                ))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::PathSettings,
                track,
                ..
            })) => match track {
                Some(t) => match resolve_track_ref(
                    self.project.as_ref().map(|o| o.project()),
                    sheet_id,
                    &t,
                ) {
                    Ok(id) => self.gui_state_change(
                        vec![GuiChange::PathSettings(id)],
                        vidcut_commands::WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                },
                None => Step::Now(Err(Error::usage("give the track of Path Settings"))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::BusSends,
                track,
                ..
            })) => match track {
                Some(t) => match self.project.as_ref().map(|o| o.project()) {
                    Some(p) if !p.compound_path.is_empty() => {
                        Step::Now(Err(Error::invalid("Close the compound clip first")))
                    }
                    p => match resolve_bus_or_track_ref(p, sheet_id, &t) {
                        Ok(id) => self.gui_state_change(
                            vec![GuiChange::BusSends(id)],
                            vidcut_commands::WindowAnswer::GuiShow,
                        ),
                        Err(e) => Step::Now(Err(e)),
                    },
                },
                None => Step::Now(Err(Error::usage("give the track or bus of Bus Sends"))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::Pan,
                track,
                ..
            })) => match track {
                Some(t) => match resolve_bus_or_track_ref(
                    self.project.as_ref().map(|o| o.project()),
                    sheet_id,
                    &t,
                ) {
                    Ok(id) => self.gui_state_change(
                        vec![GuiChange::Pan(id)],
                        vidcut_commands::WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                },
                None => Step::Now(Err(Error::usage("give the track or the bus of the pan"))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::DialogueLeveler,
                track,
                ..
            })) => match track {
                Some(t) => match resolve_track_ref(
                    self.project.as_ref().map(|o| o.project()),
                    sheet_id,
                    &t,
                ) {
                    Ok(id) => self.gui_state_change(
                        vec![GuiChange::Leveler(id)],
                        vidcut_commands::WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                },
                None => Step::Now(Err(Error::usage("give the track of the Dialogue Leveler"))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::Insert,
                track,
                insert,
                native,
                ..
            })) => match (track, insert) {
                (Some(t), Some(n)) => {
                    match resolve_bus_or_track_ref(
                        self.project.as_ref().map(|o| o.project()),
                        sheet_id,
                        &t,
                    ) {
                        Ok(id) => self.gui_state_change(
                            vec![GuiChange::Insert(id, n, native)],
                            vidcut_commands::WindowAnswer::GuiShow,
                        ),
                        Err(e) => Step::Now(Err(e)),
                    }
                }
                _ => Step::Now(Err(Error::usage(
                    "give the track or bus and the number of the insert",
                ))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow {
                panel: GuiPanel::Plugin,
                clip,
                plugin,
                native,
                ..
            })) => match (clip, plugin) {
                (Some(c), Some(n)) => match self.clip_of(&c) {
                    Ok(id) => self.gui_state_change(
                        vec![GuiChange::Plugin(id, n, native)],
                        vidcut_commands::WindowAnswer::GuiShow,
                    ),
                    Err(e) => Step::Now(Err(e)),
                },
                _ => Step::Now(Err(Error::usage(
                    "give the clip and the number of the audio plugin",
                ))),
            },
            Request::Window(WindowCommand::GuiShow(vidcut_commands::GuiShow { panel, .. })) => self
                .gui_state_change(
                    vec![GuiChange::Show(panel)],
                    vidcut_commands::WindowAnswer::GuiShow,
                ),
            Request::Window(WindowCommand::GuiClose { panel }) => self.gui_state_change(
                vec![GuiChange::Close(panel)],
                vidcut_commands::WindowAnswer::GuiClose,
            ),
            Request::Window(WindowCommand::GuiViewerOverlay { on }) => self.gui_state_change(
                vec![GuiChange::ViewerOverlay(on)],
                vidcut_commands::WindowAnswer::GuiViewerOverlay,
            ),
            Request::Window(WindowCommand::GuiAutomation { tracks, pencil }) => {
                let resolved: Result<std::collections::BTreeMap<_, _>> = tracks
                    .into_iter()
                    .map(|(k, v)| {
                        Ok((
                            resolve_track_or_vca_ref(
                                self.project.as_ref().map(|o| o.project()),
                                sheet_id,
                                &k,
                            )?,
                            v,
                        ))
                    })
                    .collect();
                match resolved {
                    Ok(tracks) => self.gui_state_change(
                        vec![GuiChange::Automation(tracks, pencil)],
                        vidcut_commands::WindowAnswer::GuiAutomation,
                    ),
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::Window(WindowCommand::GuiMixer { vca }) => self.gui_state_change(
                vec![GuiChange::MixerVca(vca)],
                vidcut_commands::WindowAnswer::GuiMixer,
            ),
            Request::Window(WindowCommand::GuiElasticView { clip }) => {
                let clip = match clip.map(|c| self.clip_of(&c)).transpose() {
                    Ok(clip) => clip,
                    Err(e) => return Step::Now(Err(e)),
                };
                self.gui_state_change(
                    vec![GuiChange::ElasticView(clip)],
                    vidcut_commands::WindowAnswer::GuiElasticView,
                )
            }
            Request::Window(WindowCommand::GuiPage(vidcut_commands::GuiPage {
                tracker_height,
                tracker_zoom,
                ..
            })) if [tracker_height, tracker_zoom]
                .into_iter()
                .flatten()
                .any(|v| !(1.0..=TRACKER_SCALE_MOST).contains(&v)) =>
            {
                Step::Now(Err(Error::usage(format!(
                    "`tracker_height` and `tracker_zoom` are from 1 to {TRACKER_SCALE_MOST}"
                ))))
            }
            Request::Window(WindowCommand::GuiPage(vidcut_commands::GuiPage {
                page,
                grade,
                layer,
                palette,
                primaries,
                curve,
                curve_mode,
                curve_splines,
                curve_histogram,
                curve_expanded,
                soft_clip,
                window,
                tracker_finds,
                tracker_frame,
                tracker_height,
                tracker_zoom,
                mask_settings,
                mask_overlay,
                show_strokes,
                jobs,
                job_details,
                clips,
                clip_label,
                edit_job,
                show_all_projects,
                review_before_upload,
                approve_review,
                refresh_queue,
                reveal_job,
                group,
            })) => {
                let mut changes: Vec<GuiChange> = (grade.map(GuiChange::Grade).into_iter())
                    .chain(layer.map(GuiChange::Layer))
                    .chain(palette.map(GuiChange::Palette))
                    .chain(primaries.map(GuiChange::Primaries))
                    .chain(curve.map(GuiChange::Curve))
                    .chain(curve_mode.map(GuiChange::CurveMode))
                    .chain(curve_splines.map(GuiChange::CurveSplines))
                    .chain(curve_histogram.map(GuiChange::CurveHistogram))
                    .chain(curve_expanded.map(GuiChange::CurveExpanded))
                    .chain(soft_clip.map(GuiChange::SoftClip))
                    .chain(window.map(GuiChange::Window))
                    .chain(tracker_finds.map(GuiChange::TrackerFinds))
                    .chain(tracker_frame.map(GuiChange::TrackerFrame))
                    .chain(tracker_height.map(GuiChange::TrackerHeight))
                    .chain(tracker_zoom.map(GuiChange::TrackerZoom))
                    .chain(mask_settings.map(GuiChange::MaskSettings))
                    .chain(mask_overlay.map(GuiChange::MaskOverlay))
                    .chain(show_strokes.map(GuiChange::ShowStrokes))
                    .chain(jobs.map(GuiChange::QueueJobs))
                    .chain(job_details.map(GuiChange::JobDetails))
                    .chain(show_all_projects.map(GuiChange::ShowAllProjects))
                    .chain(review_before_upload.map(GuiChange::ReviewBeforeUpload))
                    .chain(
                        refresh_queue
                            .filter(|&on| on)
                            .map(|_| GuiChange::RefreshQueue),
                    )
                    .chain(clips.map(GuiChange::Clips))
                    .chain(clip_label.map(GuiChange::ClipLabel))
                    .chain(group.map(GuiChange::ColorGroup))
                    .collect();
                changes.push(GuiChange::Page(page));
                if let Some(job) = edit_job {
                    changes.push(GuiChange::EditJob(job));
                }
                if let Some(job) = approve_review {
                    changes.push(GuiChange::ApproveReview(job));
                }
                if let Some(job) = reveal_job {
                    changes.push(GuiChange::RevealJob(job));
                }
                self.gui_state_change(changes, vidcut_commands::WindowAnswer::GuiPage)
            }
            Request::Window(WindowCommand::GuiNodes(vidcut_commands::GuiNodes {
                nodes,
                active,
                element,
                path,
                path_tool,
            })) => {
                let elements = 1..=vidcut_project::model::ShadingElement::ELEMENTS;
                if element.is_some_and(|e| !elements.contains(&e)) {
                    return Step::Now(Err(Error::usage(
                        "a text's shading elements are 1 to 8".to_string(),
                    )));
                }
                let changes = std::iter::once(GuiChange::Nodes(nodes, active.unwrap_or(true)))
                    .chain(element.map(GuiChange::Element))
                    .chain(path.map(GuiChange::Path))
                    .chain(path_tool.map(GuiChange::PathTool))
                    .collect();
                self.gui_state_change(changes, vidcut_commands::WindowAnswer::GuiNodes)
            }
            Request::Window(WindowCommand::GuiGradeNodes { nodes, current }) => self
                .gui_state_change(
                    vec![GuiChange::GradeNodes(nodes, current)],
                    vidcut_commands::WindowAnswer::GuiGradeNodes,
                ),
            Request::Window(WindowCommand::GuiNodeView { zoom, list, wide }) => {
                let change = GuiChange::NodeView { zoom, list, wide };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiNodeView)
            }
            Request::Window(WindowCommand::GuiViewers { left, right, shown }) => {
                let change = GuiChange::Viewers { left, right, shown };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiViewers)
            }
            Request::Window(WindowCommand::GuiGallery(vidcut_commands::GuiGallery {
                album,
                albums,
                memories,
                album_sort,
                album_sort_order,
                preview_memory,
            })) => {
                let change = GuiChange::Gallery {
                    album,
                    albums,
                    memories,
                    album_sort,
                    album_sort_order,
                    preview_memory,
                };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiGallery)
            }
            Request::Window(WindowCommand::GuiWipe(vidcut_commands::GuiWipe {
                on,
                still,
                style,
                invert,
                position,
                angle,
                box_rect,
            })) => {
                if position.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
                    return Step::Now(Err(Error::usage("position must be from 0 to 1")));
                }
                if angle.is_some_and(|v| !v.is_finite() || !(-180.0..=180.0).contains(&v)) {
                    return Step::Now(Err(Error::usage("angle must be from -180 to 180")));
                }
                if box_rect
                    .is_some_and(|r| !r.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
                {
                    return Step::Now(Err(Error::usage("box_rect values must be from 0 to 1")));
                }
                let change = GuiChange::Wipe {
                    on,
                    still,
                    style,
                    invert,
                    position,
                    angle,
                    box_rect,
                };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiWipe)
            }
            Request::Window(WindowCommand::GuiSplitScreen { on, mode, outline }) => {
                let change = GuiChange::SplitScreen { on, mode, outline };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiSplitScreen)
            }
            Request::Window(WindowCommand::GuiPageTime { at, fast, speed }) => {
                if speed.is_some_and(|s| !s.is_finite() || s.abs() > MAX_SPEED) {
                    return Step::Now(Err(Error::usage(format!(
                        "speed must be within -{MAX_SPEED}..{MAX_SPEED}"
                    ))));
                }
                let time = PageTime { at, fast, speed };
                self.gui_state_change(
                    vec![GuiChange::PageTime(time)],
                    vidcut_commands::WindowAnswer::GuiPageTime,
                )
            }
            Request::Window(WindowCommand::GuiKeyframes(vidcut_commands::GuiKeyframes {
                tab_filter,
                tray_filter,
                params,
                ruler,
                legacy_speed_mode,
                reset,
            })) => {
                let change = GuiChange::Keyframes {
                    tab_filter,
                    tray_filter,
                    params,
                    ruler,
                    legacy_speed_mode,
                    reset,
                };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiKeyframes)
            }
            Request::Window(WindowCommand::GuiState {}) => {
                self.gui_state_change(Vec::new(), vidcut_commands::WindowAnswer::GuiState)
            }
            Request::Window(WindowCommand::GuiOnly {
                video_only,
                audio_only,
            }) => match edit_only(self.video_only, self.audio_only, video_only, audio_only) {
                Ok((video, audio)) => {
                    self.video_only = video;
                    self.audio_only = audio;
                    self.edit_only_rev = self.edit_only_rev.saturating_add(1);
                    Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiOnly(
                                vidcut_commands::GuiOnlyAnswer {
                                    video_only: video,
                                    audio_only: audio,
                                },
                            ),
                        ),
                        ..Response::default()
                    }))
                }
                Err(message) => Step::Now(Err(Error::usage(message))),
            },
            Request::Window(WindowCommand::GuiSourceTracks { off, rows }) => {
                let mut next = self.source_controls.clone();
                if let Some(off) = off {
                    next.off = off;
                }
                if let Some(rows) = rows {
                    next.rows = rows;
                }
                match next.checked() {
                    Ok(()) => {
                        self.source_controls = next.clone();
                        self.source_controls_rev = self.source_controls_rev.saturating_add(1);
                        Step::Now(Ok(Response {
                            result: vidcut_commands::Answer::Window(
                                vidcut_commands::WindowAnswer::GuiSourceTracks(next),
                            ),
                            ..Response::default()
                        }))
                    }
                    Err(message) => Step::Now(Err(Error::usage(message))),
                }
            }
            Request::Window(WindowCommand::GuiTarget { track }) => {
                let Some(id) = self
                    .project
                    .as_ref()
                    .and_then(|o| resolve_track_there(o.project(), sheet_id, &track).ok())
                else {
                    return Step::Now(Err(Error::not_found(format!("there is no {track}"))));
                };
                self.gui_state_change(
                    vec![GuiChange::Target(id)],
                    vidcut_commands::WindowAnswer::GuiTarget,
                )
            }
            Request::Window(WindowCommand::GuiTimeline {
                options,
                track_heights,
            }) => {
                let heights: Result<std::collections::BTreeMap<_, _>> = track_heights
                    .into_iter()
                    .map(|(name, h)| {
                        let p = self
                            .project
                            .as_ref()
                            .map(|o| o.project())
                            .ok_or_else(|| Error::not_found(format!("no track {name}")))?;
                        Ok((resolve_track(p, sheet_id, &name)?, h))
                    })
                    .collect();
                match heights {
                    Ok(heights) => self.gui_state_change(
                        vec![GuiChange::Timeline(options, heights)],
                        vidcut_commands::WindowAnswer::GuiTimeline,
                    ),
                    Err(e) => Step::Now(Err(e)),
                }
            }
            Request::Window(WindowCommand::GuiStackedTimelines(
                vidcut_commands::GuiStackedTimelines {
                    action,
                    pane,
                    tab,
                    timeline,
                    to_pane,
                    to_tab,
                    source,
                },
            )) => self.gui_state_change(
                vec![GuiChange::StackedTimelines(StackedTimelinesChange {
                    action,
                    pane,
                    tab,
                    timeline,
                    to_pane,
                    to_tab,
                    source,
                })],
                vidcut_commands::WindowAnswer::GuiStackedTimelines,
            ),
            Request::Window(WindowCommand::GuiAudioZoom { seconds }) => self.gui_state_change(
                vec![GuiChange::AudioZoom(seconds)],
                vidcut_commands::WindowAnswer::GuiAudioZoom,
            ),
            Request::Window(WindowCommand::GuiOfflineRef {
                compare,
                position,
                invert,
            }) => {
                if position.is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) {
                    return Step::Now(Err(Error::usage("position must be from 0 to 1")));
                }
                let change = GuiChange::OfflineRef {
                    compare,
                    position,
                    invert,
                };
                self.gui_state_change(vec![change], vidcut_commands::WindowAnswer::GuiOfflineRef)
            }
            Request::Window(WindowCommand::GuiWorkspace {
                dual_screen,
                full_screen_timeline,
                primary_display,
            }) => {
                let screens = Screens {
                    dual: dual_screen,
                    timeline: full_screen_timeline,
                    display: primary_display,
                };
                self.gui_state_change(
                    vec![GuiChange::Workspace(screens)],
                    vidcut_commands::WindowAnswer::GuiWorkspace,
                )
            }
            Request::Window(WindowCommand::GuiLayoutLock { locked }) => {
                let (cur_locked, cur_active, cur_modified) = match self.renderer.gui_state() {
                    Some(s) => (s.layout_locked, s.active_layout, s.layout_modified),
                    None => (self.layout_locked, self.active_layout.clone(), false),
                };
                if envelope.dry_run {
                    let next = locked.unwrap_or(!cur_locked);
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutLock(
                                vidcut_commands::GuiLayoutLockAnswer {
                                    locked: next,
                                    active: cur_active,
                                    modified: cur_modified,
                                },
                            ),
                        ),
                        dry_run: true,
                        ..Response::default()
                    }));
                }
                let renderer = Arc::clone(&self.renderer);
                let tx = self.tx.clone();
                self.run_layout_task(move || {
                    let s = crate::live::viewer::gui_roundtrip(
                        &*renderer,
                        vec![GuiChange::LayoutLock(locked)],
                    )?;
                    set_layout_prefs(Some(s.layout_locked), None)?;
                    let _ = tx.send(Msg::LayoutUpdated {
                        locked: Some(s.layout_locked),
                        active: None,
                    });
                    Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutLock(
                                vidcut_commands::GuiLayoutLockAnswer {
                                    locked: s.layout_locked,
                                    active: s.active_layout,
                                    modified: s.layout_modified,
                                },
                            ),
                        ),
                        ..Response::default()
                    })
                })
            }
            Request::Window(WindowCommand::GuiLayoutList {}) => {
                let layouts = vidcut_settings::layouts::list();
                let (locked, active, modified) = match self.renderer.gui_state() {
                    Some(s) => (s.layout_locked, s.active_layout, s.layout_modified),
                    None => (self.layout_locked, self.active_layout.clone(), false),
                };
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::GuiLayoutList(
                            vidcut_commands::GuiLayoutListAnswer {
                                locked,
                                active,
                                modified,
                                layouts,
                            },
                        ),
                    ),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::GuiLayoutSave { name, overwrite }) => {
                let name = match vidcut_settings::looks::checked_name("layout", &name) {
                    Ok(n) => n,
                    Err(e) => return Step::Now(Err(e)),
                };
                if envelope.dry_run {
                    if !overwrite && vidcut_settings::layouts::find_existing(&name).is_some() {
                        return Step::Now(Err(Error::conflict(format!(
                            "layout {name:?} already exists"
                        ))));
                    }
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutSave(
                                vidcut_commands::GuiLayoutSaveAnswer {
                                    active: name.clone(),
                                    name,
                                    layouts: vidcut_settings::layouts::list(),
                                },
                            ),
                        ),
                        dry_run: true,
                        ..Response::default()
                    }));
                }
                let renderer = Arc::clone(&self.renderer);
                let tx = self.tx.clone();
                self.run_layout_task(move || {
                    if !overwrite && vidcut_settings::layouts::find_existing(&name).is_some() {
                        return Err(Error::conflict(format!("layout {name:?} already exists")));
                    }
                    let snap = crate::live::viewer::gui_roundtrip(&*renderer, Vec::new())?;
                    vidcut_settings::layouts::save(&name, &snap.layout_snapshot, overwrite)?;
                    let s = crate::live::viewer::gui_roundtrip(
                        &*renderer,
                        vec![GuiChange::LayoutSaved {
                            name: name.clone(),
                            preset: Box::new(snap.layout_snapshot),
                        }],
                    )?;
                    set_layout_prefs(None, Some(name.clone()))?;
                    let _ = tx.send(Msg::LayoutUpdated {
                        locked: None,
                        active: Some(s.active_layout.clone()),
                    });
                    Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutSave(
                                vidcut_commands::GuiLayoutSaveAnswer {
                                    name,
                                    active: s.active_layout,
                                    layouts: vidcut_settings::layouts::list(),
                                },
                            ),
                        ),
                        ..Response::default()
                    })
                })
            }
            Request::Window(WindowCommand::GuiLayoutLoad { name }) => {
                let name = match vidcut_settings::looks::checked_name("layout", &name) {
                    Ok(n) => n,
                    Err(e) => return Step::Now(Err(e)),
                };
                let cur_locked = self
                    .renderer
                    .gui_state()
                    .map_or(self.layout_locked, |s| s.layout_locked);
                if envelope.dry_run {
                    let preset = match vidcut_settings::layouts::load(&name) {
                        Ok(p) => p,
                        Err(e) => return Step::Now(Err(e)),
                    };
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutLoad(
                                vidcut_commands::GuiLayoutLoadAnswer {
                                    active: name.clone(),
                                    name,
                                    locked: cur_locked,
                                    page: preset.page,
                                },
                            ),
                        ),
                        dry_run: true,
                        ..Response::default()
                    }));
                }
                let renderer = Arc::clone(&self.renderer);
                let tx = self.tx.clone();
                self.run_layout_task(move || {
                    let preset = vidcut_settings::layouts::load(&name)?;
                    let s = crate::live::viewer::gui_roundtrip(
                        &*renderer,
                        vec![GuiChange::LayoutLoad {
                            name: name.clone(),
                            preset: Box::new(preset),
                        }],
                    )?;
                    set_layout_prefs(None, Some(name.clone()))?;
                    let _ = tx.send(Msg::LayoutUpdated {
                        locked: None,
                        active: Some(s.active_layout.clone()),
                    });
                    Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutLoad(
                                vidcut_commands::GuiLayoutLoadAnswer {
                                    name,
                                    locked: s.layout_locked,
                                    active: s.active_layout,
                                    page: s.page,
                                },
                            ),
                        ),
                        ..Response::default()
                    })
                })
            }
            Request::Window(WindowCommand::GuiLayoutDelete { name }) => {
                let name = match vidcut_settings::looks::checked_name("layout", &name) {
                    Ok(n) => n,
                    Err(e) => return Step::Now(Err(e)),
                };
                if envelope.dry_run {
                    if vidcut_settings::layouts::find_existing(&name).is_none() {
                        return Step::Now(Err(Error::not_found(format!(
                            "no saved layout {name:?}"
                        ))));
                    }
                    let cur_active = self
                        .renderer
                        .gui_state()
                        .map_or_else(|| self.active_layout.clone(), |s| s.active_layout);
                    let was_active = cur_active.to_lowercase() == name.to_lowercase();
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutDelete(
                                vidcut_commands::GuiLayoutDeleteAnswer {
                                    deleted: name,
                                    active: if was_active {
                                        String::new()
                                    } else {
                                        cur_active
                                    },
                                    layouts: vidcut_settings::layouts::list(),
                                },
                            ),
                        ),
                        dry_run: true,
                        ..Response::default()
                    }));
                }
                let renderer = Arc::clone(&self.renderer);
                let tx = self.tx.clone();
                self.run_layout_task(move || {
                    if vidcut_settings::layouts::find_existing(&name).is_none() {
                        return Err(Error::not_found(format!("no saved layout {name:?}")));
                    }
                    let snap = crate::live::viewer::gui_roundtrip(&*renderer, Vec::new())?;
                    let was_active = snap.active_layout.to_lowercase() == name.to_lowercase();
                    vidcut_settings::layouts::delete(&name)?;
                    let s = crate::live::viewer::gui_roundtrip(
                        &*renderer,
                        vec![GuiChange::LayoutDeleted(name.clone())],
                    )?;
                    if was_active {
                        set_layout_prefs(None, Some(String::new()))?;
                    }
                    let _ = tx.send(Msg::LayoutUpdated {
                        locked: None,
                        active: Some(s.active_layout.clone()),
                    });
                    Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutDelete(
                                vidcut_commands::GuiLayoutDeleteAnswer {
                                    deleted: name,
                                    active: s.active_layout,
                                    layouts: vidcut_settings::layouts::list(),
                                },
                            ),
                        ),
                        ..Response::default()
                    })
                })
            }
            Request::Window(WindowCommand::GuiLayoutReset {}) => {
                let cur_locked = self
                    .renderer
                    .gui_state()
                    .map_or(self.layout_locked, |s| s.layout_locked);
                if envelope.dry_run {
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutReset(
                                vidcut_commands::GuiLayoutResetAnswer {
                                    reset: true,
                                    locked: cur_locked,
                                    active: String::new(),
                                },
                            ),
                        ),
                        dry_run: true,
                        ..Response::default()
                    }));
                }
                let renderer = Arc::clone(&self.renderer);
                let tx = self.tx.clone();
                self.run_layout_task(move || {
                    let s = crate::live::viewer::gui_roundtrip(
                        &*renderer,
                        vec![GuiChange::LayoutReset],
                    )?;
                    set_layout_prefs(None, Some(String::new()))?;
                    let _ = tx.send(Msg::LayoutUpdated {
                        locked: None,
                        active: Some(s.active_layout.clone()),
                    });
                    Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiLayoutReset(
                                vidcut_commands::GuiLayoutResetAnswer {
                                    reset: true,
                                    locked: s.layout_locked,
                                    active: s.active_layout,
                                },
                            ),
                        ),
                        ..Response::default()
                    })
                })
            }
            Request::Window(WindowCommand::GuiInspectorPin { clip, pinned }) => {
                let p = self.project.as_ref().map(|o| o.project());
                let cur = self
                    .renderer
                    .gui_state()
                    .and_then(|s| s.pinned_clip)
                    .filter(|&id| p.is_some_and(|p| p.clip(sheet_id, id).is_some()));
                let playhead = Some(self.player.position(TIMELINE));
                let target: Option<ClipId> = match pinned {
                    Some(false) => None,
                    Some(true) => {
                        let Some(p) = p else {
                            return Step::Now(Err(no_project()));
                        };
                        match clip {
                            Some(cref) => {
                                let id = match vidcut_core::editor::resolve_clip(
                                    p, sheet_id, &cref, playhead,
                                ) {
                                    Ok(id) => id,
                                    Err(e) => return Step::Now(Err(e)),
                                };
                                Some(id)
                            }
                            None => match self
                                .selection
                                .clips
                                .iter()
                                .find(|&&id| p.clip(sheet_id, id).is_some_and(|c| c.video))
                                .or(self.selection.clips.first())
                                .copied()
                            {
                                Some(id) => Some(id),
                                None => {
                                    return Step::Now(Err(Error::usage("no clip selected to pin")));
                                }
                            },
                        }
                    }
                    None => match clip {
                        Some(cref) => {
                            let Some(p) = p else {
                                return Step::Now(Err(no_project()));
                            };
                            let id = match vidcut_core::editor::resolve_clip(
                                p, sheet_id, &cref, playhead,
                            ) {
                                Ok(id) => id,
                                Err(e) => return Step::Now(Err(e)),
                            };
                            if cur == Some(id) { None } else { Some(id) }
                        }
                        None => {
                            if cur.is_some() {
                                None
                            } else {
                                let Some(p) = p else {
                                    return Step::Now(Err(no_project()));
                                };
                                let Some(id) = self
                                    .selection
                                    .clips
                                    .iter()
                                    .find(|&&id| p.clip(sheet_id, id).is_some_and(|c| c.video))
                                    .or(self.selection.clips.first())
                                    .copied()
                                else {
                                    return Step::Now(Err(Error::usage("no clip selected to pin")));
                                };
                                Some(id)
                            }
                        }
                    },
                };
                if envelope.dry_run {
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiInspectorPin(
                                vidcut_commands::GuiInspectorPinAnswer {
                                    pinned: target.is_some(),
                                    clip: target,
                                },
                            ),
                        ),
                        dry_run: true,
                        ..Response::default()
                    }));
                }
                self.gui_change_typed(vec![GuiChange::InspectorPin(target)], |s| {
                    (
                        vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiInspectorPin(
                                vidcut_commands::GuiInspectorPinAnswer {
                                    pinned: s.pinned_clip.is_some(),
                                    clip: s.pinned_clip,
                                },
                            ),
                        ),
                        vidcut_commands::TrackNames::default(),
                    )
                })
            }
            Request::Project(ProjectCommand::RegistersSave(vidcut_commands::RegistersSave {
                slot,
                scope,
                clip,
                name,
                attributes,
                keyframes,
                ripple,
            })) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let playhead = Some(self.player.position(TIMELINE));
                let clip_id = match clip {
                    Some(cref) => {
                        match vidcut_core::editor::resolve_clip(
                            open.project(),
                            sheet_id,
                            &cref,
                            playhead,
                        ) {
                            Ok(id) => id,
                            Err(e) => return Step::Now(Err(e)),
                        }
                    }
                    None => match self
                        .selection
                        .clips
                        .iter()
                        .find(|&&id| open.project().clip(sheet_id, id).is_some_and(|c| c.video))
                        .or(self.selection.clips.first())
                        .copied()
                    {
                        Some(id) => id,
                        None => {
                            return Step::Now(Err(Error::usage("no clip selected to save")));
                        }
                    },
                };
                let (reply, updated) = match crate::registers::save(
                    Some(open.store_between_saves()),
                    open.project(),
                    sheet_id,
                    &self.registers_dir,
                    slot,
                    scope,
                    clip_id,
                    name,
                    attributes,
                    keyframes.unwrap_or_default(),
                    ripple.unwrap_or(false),
                    envelope.dry_run,
                ) {
                    Ok(res) => res,
                    Err(e) => return Step::Now(Err(e)),
                };
                if let Some(list) = updated {
                    let regs = Arc::make_mut(&mut self.registers);
                    match scope {
                        RegisterScope::Project => regs.project = list,
                        RegisterScope::Global => regs.global = list,
                    }
                    self.dirty = true;
                }
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::RegistersSave(reply),
                    ),
                    dry_run: envelope.dry_run,
                    ..Response::default()
                }))
            }
            Request::Project(ProjectCommand::RegistersPaste(vidcut_commands::RegistersPaste {
                slot,
                scope,
                clips,
                attributes,
                keyframes,
                ripple,
            })) => {
                let store = (self.project.as_ref()).map(OpenProject::store_between_saves);
                let (next, meta) = match crate::registers::paste_envelope(
                    store,
                    &self.registers_dir,
                    (envelope.if_rev, envelope.dry_run, envelope.client),
                    slot,
                    scope,
                    clips,
                    attributes.as_deref(),
                    keyframes,
                    ripple,
                ) {
                    Ok(res) => res,
                    Err(e) => return Step::Now(Err(e)),
                };
                let res = self.edit(next, job.origin).map(|mut r| {
                    r.result = vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::RegistersPaste(meta),
                    );
                    r
                });
                Step::Now(res)
            }
            Request::Window(WindowCommand::GuiTrimEditor(vidcut_commands::GuiTrimEditor {
                at,
                track,
                by,
                side,
                transition,
                close,
            })) => {
                if close {
                    self.renderer.trim_editor(TrimEditor::Close);
                    return Step::Now(Ok(Response {
                        result: vidcut_commands::Answer::Window(
                            vidcut_commands::WindowAnswer::GuiTrimEditor,
                        ),
                        ..Response::default()
                    }));
                }
                let open = match self.project.as_ref() {
                    Some(o) => o,
                    None => return Step::Now(Err(no_project())),
                };
                let p = open.project();
                let (track_id, track_name) = match track {
                    Some(r) => match resolve_track_there(p, sheet_id, &r) {
                        Ok(id) => (
                            id,
                            p.tracks(sheet_id)
                                .place_of(id)
                                .unwrap_or_else(|| r.to_string()),
                        ),
                        Err(_) => {
                            return Step::Now(Err(Error::usage(format!("there is no {r}"))));
                        }
                    },
                    None => match p
                        .tracks(sheet_id)
                        .id_of_slot(vidcut_project::model::TrackSlot::MAIN)
                    {
                        Some(id) => (id, vidcut_project::model::MAIN.to_string()),
                        None => return Step::Now(Err(Error::usage("there is no V1"))),
                    },
                };
                if p.tracks(sheet_id)
                    .by_id(track_id)
                    .is_none_or(|t| t.clips.is_empty())
                {
                    return Step::Now(Err(Error::usage(format!("{track_name} has no clips"))));
                }
                let at = match at {
                    Some(t) => match p
                        .time_context(sheet_id, Some(self.player.position(TIMELINE)))
                        .resolve(&t)
                    {
                        Ok(f) => Some(f),
                        Err(e) => return Step::Now(Err(e.into())),
                    },
                    None => None,
                };
                self.renderer.trim_editor(TrimEditor::Open {
                    at,
                    track: track_id,
                    by,
                    side,
                    transition,
                });
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::GuiTrimEditor,
                    ),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::GuiDynamicTrim(vidcut_commands::GuiDynamicTrim {
                on,
                side,
                mode,
                run,
                step,
            })) => {
                if let Some(r) = run
                    && !(-MAX_SPEED..=MAX_SPEED).contains(&r)
                {
                    return Step::Now(Err(Error::usage(format!(
                        "Dynamic Trim runs at up to {MAX_SPEED} times normal speed, either way"
                    ))));
                }
                self.renderer.dynamic_trim(DynamicTrim {
                    on,
                    side,
                    mode,
                    run,
                    step,
                });
                Step::Now(Ok(Response {
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::GuiDynamicTrim,
                    ),
                    ..Response::default()
                }))
            }
            Request::Window(WindowCommand::GuiEditTool { tool }) => self.gui_state_change(
                vec![GuiChange::EditTool(tool)],
                vidcut_commands::WindowAnswer::GuiEditTool,
            ),
            Request::Export(ExportCommand::JobsList {}) => Step::Now(Ok(Response {
                result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::JobsList(
                    self.jobs.iter().map(JobInfo::report).collect(),
                )),
                ..Response::default()
            })),
            Request::Export(ExportCommand::JobsGet { job }) => {
                Step::Now(self.job_report(&job).map(|r| Response {
                    result: vidcut_commands::Answer::Export(
                        vidcut_commands::ExportAnswer::JobsGet(Box::new(r)),
                    ),
                    ..Response::default()
                }))
            }
            Request::Export(ExportCommand::JobsCancel { job }) => {
                if let Some(c) = self.job_controls.get(&job) {
                    c.cancel();
                }
                if self.gates.remove(&job).is_some() {
                    self.turns.ended(&job);
                }
                Step::Now(self.job_report(&job).map(|r| Response {
                    result: vidcut_commands::Answer::Export(
                        vidcut_commands::ExportAnswer::JobsCancel(Box::new(r)),
                    ),
                    ..Response::default()
                }))
            }
            Request::Export(ExportCommand::JobsPause { job }) => {
                let res = self.pause_job(&job);
                Step::Now(res.map(|r| Response {
                    result: vidcut_commands::Answer::Export(
                        vidcut_commands::ExportAnswer::JobsPause(Box::new(r)),
                    ),
                    ..Response::default()
                }))
            }
            Request::Export(ExportCommand::JobsResume { job }) => {
                let res = self.resume_job(&job);
                Step::Now(res.map(|r| Response {
                    result: vidcut_commands::Answer::Export(
                        vidcut_commands::ExportAnswer::JobsResume(Box::new(r)),
                    ),
                    ..Response::default()
                }))
            }
            Request::Export(ExportCommand::JobsRewind { job, to }) => {
                let res = self.rewind_job(&job, &to);
                Step::Now(res.map(|r| Response {
                    result: vidcut_commands::Answer::Export(
                        vidcut_commands::ExportAnswer::JobsRewind(Box::new(r)),
                    ),
                    ..Response::default()
                }))
            }
            Request::Export(ExportCommand::JobsWait { job, .. }) => match self.job_report(&job) {
                Ok(_) => Step::Wait(Until::Job { id: job }),
                Err(e) => Step::Now(Err(e)),
            },
            Request::Export(
                ExportCommand::ExportStart(_)
                | ExportCommand::ExportPlan(_)
                | ExportCommand::RenderList { all_projects: true },
            )
            | Request::Window(
                WindowCommand::FrameRender { .. } | WindowCommand::FrameScope { .. },
            )
            | Request::Media(MediaCommand::StoryboardRender { .. })
            | Request::Timeline(TimelineCommand::MarkersExport { .. })
            | Request::Media(
                MediaCommand::AnalyzeSilence { .. }
                | MediaCommand::AnalyzeScenes { .. }
                | MediaCommand::AnalyzeBlack { .. }
                | MediaCommand::AnalyzeLoudness { .. }
                | MediaCommand::AnalyzeDucking { .. }
                | MediaCommand::AnalyzeWords(vidcut_commands::AnalyzeWords {
                    media: Some(_), ..
                })
                | MediaCommand::AnalyzeWords(vidcut_commands::AnalyzeWords {
                    clips: Some(_), ..
                }),
            ) => self.project_task(envelope, job),
            Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                duck: Some(Some(_)),
                ..
            })) if !envelope.dry_run => {
                self.duck_failed.clear();
                match self.duck_measure(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Media(MediaCommand::MediaSet(vidcut_commands::MediaSet {
                media,
                upscale,
                upscaler,
                download: true,
                ..
            })) if !envelope.dry_run
                && !self
                    .ai_missing(&media.to_vec(), upscale, upscaler)
                    .is_empty() =>
            {
                let wanted = self.ai_missing(&media.to_vec(), upscale, upscaler);
                let fetch = move || {
                    for u in wanted {
                        vidcut_ai::upscale::get_ready(&dirs::models(), u, true).map_err(|e| {
                            crate::export::av_error(
                                &e,
                                vidcut_base::ErrorCode::Media,
                                String::new(),
                            )
                        })?;
                    }
                    Ok(())
                };
                Step::Measure(plain(fetch), Box::new(envelope), None)
            }
            _ if fetches(&envelope.request)
                && !envelope.dry_run
                && self.models_missing(&envelope.request) != Default::default() =>
            {
                let (retimes, upscalers) = self.models_missing(&envelope.request);
                let fetch = move || {
                    let dir = dirs::models();
                    let failed = |e: vidcut_media::Error| {
                        crate::export::av_error(&e, vidcut_base::ErrorCode::Media, String::new())
                    };
                    for r in retimes {
                        vidcut_ai::interpolate::get_ready(&dir, r, true).map_err(failed)?;
                    }
                    for u in upscalers {
                        vidcut_ai::upscale::get_ready(&dir, u, true).map_err(failed)?;
                    }
                    Ok(())
                };
                Step::Measure(plain(fetch), Box::new(envelope), None)
            }
            Request::Project(ProjectCommand::Apply { commands, .. })
                if !envelope.dry_run
                    && commands.iter().any(uses_transcript_loop)
                    && commands
                        .iter()
                        .any(|c| runs_long(c) && !uses_transcript_loop(c)) =>
            {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let playhead = Some(self.player.position(TIMELINE));
                let copy = envelope.clone();
                let measure = move || {
                    let env = AvEnv::for_project(&path);
                    let handed = if crate::env::has_otioz_import(&copy.request) {
                        let mut check = copy.clone();
                        check.request.check_and_normalize()?;
                        check.check_rev(project.rev)?;
                        crate::env::unpacked_handed(crate::env::unpack_otioz_tracked(
                            &env,
                            &check.request,
                        )?)
                    } else {
                        Vec::new()
                    };
                    let settings = env.settings_for(&copy.request);
                    let editor = vidcut_core::Editor::new(project, Default::default());
                    crate::env::prepare_sync(&editor, &copy, &settings, &env, playhead)
                        .map(|()| handed)
                };
                Step::Measure(Box::new(measure), Box::new(envelope), playhead)
            }
            Request::Project(ProjectCommand::Apply { commands, .. })
                if !envelope.dry_run && commands.iter().any(runs_long) =>
            {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let playhead = Some(self.player.position(TIMELINE));
                let copy = envelope.clone();
                let measure = move || {
                    let env = AvEnv::for_project(&path);
                    let handed = if crate::env::has_otioz_import(&copy.request) {
                        let mut check = copy.clone();
                        check.request.check_and_normalize()?;
                        check.check_rev(project.rev)?;
                        crate::env::unpacked_handed(crate::env::unpack_otioz_tracked(
                            &env,
                            &check.request,
                        )?)
                    } else {
                        Vec::new()
                    };
                    let settings = env.settings_for(&copy.request);
                    crate::env::prepare_sync(
                        &vidcut_core::Editor::new(project, Default::default()),
                        &copy,
                        &settings,
                        &env,
                        playhead,
                    )
                    .map(|()| handed)
                };
                Step::Measure(Box::new(measure), Box::new(envelope), playhead)
            }
            _ if crate::env::has_otioz_import(&envelope.request) && !envelope.dry_run => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let mut check = envelope.clone();
                if let Err(e) = check
                    .request
                    .check_and_normalize()
                    .and_then(|()| check.check_rev(open.project().rev))
                {
                    return Step::Now(Err(e));
                }
                let path = open.store.path().to_path_buf();
                let unpack_bundle = move || {
                    crate::env::unpack_otioz_tracked(&AvEnv::for_project(&path), &check.request)
                        .map(crate::env::unpacked_handed)
                };
                Step::Measure(Box::new(unpack_bundle), Box::new(envelope), None)
            }
            Request::Project(ProjectCommand::Apply { commands, .. })
                if commands.iter().any(uses_transcript_loop) =>
            {
                let Some(tag) = self.open_tag() else {
                    return Step::Now(Err(no_project()));
                };
                let playhead = self.player.position(TIMELINE);
                let inflight = InFlight {
                    job: None,
                    envelope,
                    now_ms: vidcut_system::time::now_ms(),
                    project: Some(tag),
                    playhead: Some(playhead),
                    known: vidcut_core::editor::KnownValues::default(),
                    fetched_steps: std::collections::HashSet::new(),
                    encode_id: None,
                    handed: None,
                    heard_only: false,
                };
                match self.calc_outcome(inflight) {
                    CalcStep::Done(_, res) => Step::Now(*res),
                    CalcStep::Need(need, next) => Step::Need(need, next),
                }
            }
            Request::Edit(EditCommand::ClipSet(vidcut_commands::ClipSet {
                voice_isolation,
                voice_isolation_on,
                download: true,
                ..
            }))
            | Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
                voice_isolation,
                voice_isolation_on,
                download: true,
                ..
            })) if lookup::isolation_runs(voice_isolation_on, voice_isolation)
                && !envelope.dry_run
                && !vidcut_ai::isolate::needed(&dirs::models()).is_empty() =>
            {
                let fetch = || {
                    vidcut_ai::isolate::get_ready(&dirs::models(), true).map_err(|e| {
                        crate::export::av_error(&e, vidcut_base::ErrorCode::Media, String::new())
                    })
                };
                Step::Measure(plain(fetch), Box::new(envelope), None)
            }
            Request::Edit(EditCommand::ClipNormalize { .. }) => {
                match self.loudness_measure(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Picture(PictureCommand::MotionFind { .. }) if !envelope.dry_run => {
                let p = self.project.as_ref().map(|o| o.project());
                let playhead = Some(self.player.position(TIMELINE));
                let found = p.and_then(|p| {
                    vidcut_core::editor::find_subject(p, sheet_id, &envelope.request, playhead)
                });
                let title = format!("Find {}", found.unwrap_or_default().many());
                match self.measuring(&envelope) {
                    Some(measure) => Step::Encode(measure, Box::new(envelope), title, "find"),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Picture(PictureCommand::MotionTrack { .. }) if !envelope.dry_run => match self
                .measuring(&envelope)
            {
                Some(measure) => Step::Encode(measure, Box::new(envelope), "Track".into(), "track"),
                None => Step::Now(self.edit(envelope, job.origin)),
            },
            Request::Color(ColorCommand::GradeMaskTrack { .. }) if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Track Mask".into();
                        Step::Encode(measure, Box::new(envelope), title, "mask_track")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Color(ColorCommand::GradeMaskRetrack { .. }) if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = MASKS_FIRST.into();
                        Step::Encode(measure, Box::new(envelope), title, "mask_retrack")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Color(ColorCommand::GradeWindowTrackRun { .. }) if !envelope.dry_run => {
                let envelope = self.tracker_bound(envelope);
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Track Window".into();
                        Step::Encode(measure, Box::new(envelope), title, "window_track")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Picture(PictureCommand::PictureStabilize { .. }) if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Stabilize".into();
                        Step::Encode(measure, Box::new(envelope), title, "stabilize")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Picture(PictureCommand::PictureAnalyzeLens { .. }) if !envelope.dry_run => {
                let mut envelope = envelope;
                let playhead = self.player.position(TIMELINE);
                if let Request::Picture(PictureCommand::PictureAnalyzeLens { at, .. }) =
                    &mut envelope.request
                {
                    match at {
                        None => *at = Some(TimeSpec::Frames(playhead)),
                        Some(spec)
                            if matches!(
                                spec,
                                TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                            ) =>
                        {
                            if let Some(open) = &self.project
                                && let Ok(f) = open
                                    .project()
                                    .time_context(sheet_id, Some(playhead))
                                    .resolve_from(spec, playhead)
                            {
                                *spec = TimeSpec::Frames(f);
                            }
                        }
                        Some(_) => {}
                    }
                }
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Lens Correction".into();
                        Step::Encode(measure, Box::new(envelope), title, "lens")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Color(ColorCommand::GalleryGrab { .. }) if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let playhead = Some(self.player.position(TIMELINE));
                        Step::Measure(measure, Box::new(envelope), playhead)
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Picture(PictureCommand::PictureReframe { .. }) if !envelope.dry_run => {
                match self.measuring(&envelope) {
                    Some(measure) => {
                        let title = "Smart Reframe".into();
                        Step::Encode(measure, Box::new(envelope), title, "reframe")
                    }
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Edit(
                EditCommand::EditRippleDeleteSilence { .. }
                | EditCommand::EditDetectSceneCuts { .. },
            )
            | Request::Color(
                ColorCommand::GradeAutoColor { .. } | ColorCommand::GradeQualifierPick { .. },
            )
            | Request::Edit(EditCommand::EditCloseUp { .. })
            | Request::Color(
                ColorCommand::GradeMaskClick { .. }
                | ColorCommand::GradeMaskSet { .. }
                | ColorCommand::GradeMaskClear { .. }
                | ColorCommand::GradeMaskTrack { .. }
                | ColorCommand::GradeMaskRetrack { .. }
                | ColorCommand::GradeWindowTrackRun { .. },
            )
            | Request::Picture(
                PictureCommand::MotionFind { .. }
                | PictureCommand::MotionTrack { .. }
                | PictureCommand::PictureStabilize { .. }
                | PictureCommand::PictureAnalyzeLens { .. }
                | PictureCommand::PictureReframe { .. },
            )
            | Request::Edit(EditCommand::EditRippleDeleteWords { quiet: true, .. }) => {
                match self.measuring(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Media(MediaCommand::ProxyGenerate { .. }) if !envelope.dry_run => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let title = proxies_title(&project, &envelope.request);
                let copy = envelope.clone();
                let encode = move || {
                    let env = AvEnv::for_project(&path);
                    let settings = env.settings_for(&copy.request);
                    crate::env::prepare_sync(
                        &vidcut_core::Editor::new(project, Default::default()),
                        &copy,
                        &settings,
                        &env,
                        None,
                    )
                };
                Step::Encode(plain(encode), Box::new(envelope), title, "proxy")
            }
            Request::Subtitles(
                SubtitlesCommand::SubtitlesTranscribe(_)
                | SubtitlesCommand::SubtitlesRetime(_)
                | SubtitlesCommand::SubtitlesTimeWords(_),
            )
            | Request::Media(
                MediaCommand::AnalyzeWords { .. } | MediaCommand::MediaTranscribe { .. },
            ) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let project = open.project().clone();
                let tag = self.open_tag();
                let playhead = self.player.position(TIMELINE);
                let context = project.time_context(sheet_id, Some(playhead));
                let envelope = bind_playhead(envelope, &context);
                let inflight = InFlight {
                    job: None,
                    envelope,
                    now_ms: vidcut_system::time::now_ms(),
                    project: tag,
                    playhead: Some(playhead),
                    known: vidcut_core::editor::KnownValues::default(),
                    fetched_steps: std::collections::HashSet::new(),
                    encode_id: None,
                    handed: None,
                    heard_only: false,
                };
                match self.calc_outcome(inflight) {
                    CalcStep::Done(_, res) => Step::Now(*res),
                    CalcStep::Need(need, next) => Step::Need(need, next),
                }
            }
            Request::Sound(SoundCommand::SpeakersMatch(_)) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let context = project.time_context(sheet_id, Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                let copy = envelope.clone();
                let hear = move || {
                    let env = AvEnv::for_project(&path);
                    let settings = env.settings_for(&copy.request);
                    crate::env::prepare_sync(
                        &vidcut_core::Editor::new(project, Default::default()),
                        &copy,
                        &settings,
                        &env,
                        None,
                    )
                };
                Step::Encode(
                    plain(hear),
                    Box::new(envelope),
                    "Match Speakers".into(),
                    "voices",
                )
            }
            Request::Media(MediaCommand::VoicesSave { .. }) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                Step::Task(
                    Work::Job,
                    Box::new(move |_| {
                        let env = AvEnv::for_project(&path);
                        let settings = env.settings_for(&envelope.request);
                        crate::env::apply_sync(
                            &mut vidcut_core::Editor::new(project, Default::default()),
                            envelope,
                            &settings,
                            &env,
                            None,
                        )
                    }),
                )
            }
            Request::Color(ColorCommand::GalleryExport { .. }) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let mut envelope = envelope;
                if let Request::Color(ColorCommand::GalleryExport(vidcut_commands::GalleryExport {
                    stills,
                    album,
                    ..
                })) = &mut envelope.request
                    && stills.as_ref().is_none_or(|s| s.to_vec().is_empty())
                    && album.is_none()
                {
                    *album = self.renderer.gui_state().and_then(|s| s.album);
                }
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                Step::Task(
                    Work::Job,
                    Box::new(move |_| {
                        let env = AvEnv::for_project(&path);
                        let settings = env.settings_for(&envelope.request);
                        crate::env::apply_sync(
                            &mut vidcut_core::Editor::new(project, Default::default()),
                            envelope,
                            &settings,
                            &env,
                            None,
                        )
                    }),
                )
            }
            Request::Timeline(TimelineCommand::MulticamSmartSwitch { .. }) if !envelope.dry_run => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let context = open
                    .project()
                    .time_context(sheet_id, Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                match self.measuring(&envelope) {
                    Some(measure) => Step::Encode(
                        measure,
                        Box::new(envelope),
                        "Multicam SmartSwitch".into(),
                        "smart_switch",
                    ),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Timeline(TimelineCommand::MulticamSmartSwitch { .. }) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let context = open
                    .project()
                    .time_context(sheet_id, Some(self.player.position(TIMELINE)));
                let envelope = bind_playhead(envelope, &context);
                match self.measuring(&envelope) {
                    Some(measure) => Step::Measure(measure, Box::new(envelope), None),
                    None => Step::Now(self.edit(envelope, job.origin)),
                }
            }
            Request::Timeline(
                TimelineCommand::MulticamCreate(vidcut_commands::MulticamCreate {
                    sync: vidcut_project::model::AngleSync::Sound,
                    rows: None,
                    ..
                })
                | TimelineCommand::MulticamClip(vidcut_commands::MulticamClip {
                    sync: vidcut_project::model::AngleSync::Sound,
                    ..
                })
                | TimelineCommand::MulticamLayout {
                    sync: vidcut_project::model::AngleSync::Sound,
                    ..
                },
            ) => {
                let Some(open) = &self.project else {
                    return Step::Now(Err(no_project()));
                };
                let (project, path) = (open.project().clone(), open.store.path().to_path_buf());
                let copy = envelope.clone();
                let hear = move || {
                    let env = AvEnv::for_project(&path);
                    let settings = env.settings_for(&copy.request);
                    crate::env::prepare_sync(
                        &vidcut_core::Editor::new(project, Default::default()),
                        &copy,
                        &settings,
                        &env,
                        None,
                    )
                };
                match envelope.request {
                    Request::Timeline(
                        TimelineCommand::MulticamCreate { .. }
                        | TimelineCommand::MulticamClip { .. },
                    ) => Step::Encode(
                        plain(hear),
                        Box::new(envelope),
                        "Sync by Sound".into(),
                        "sync",
                    ),
                    _ => Step::Measure(plain(hear), Box::new(envelope), None),
                }
            }
            Request::Media(MediaCommand::MediaTranscriptsRemove { .. }) => {
                let result = self.edit(envelope, job.origin);
                self.refresh_transcribed(true);
                Step::Now(result)
            }
            _ => Step::Now(self.edit(envelope, job.origin)),
        }
    }

    pub(super) fn shown_as(
        &mut self,
        motion: Option<u64>,
        wrap: fn(Box<vidcut_commands::PlayerStateAnswer>) -> vidcut_commands::WindowAnswer,
    ) -> Step {
        match motion {
            Some(m) => Step::Wait(Until::Shown {
                motion: m,
                at: self.player.target,
                wrap,
            }),
            None => Step::Now(Ok(self.state_response_as(wrap))),
        }
    }

    pub(super) fn project_task(&mut self, envelope: Envelope, _job: &Job) -> Step {
        let sheet_id = &self.sheet();
        let Some(open) = &self.project else {
            return Step::Now(Err(no_project()));
        };
        let project = open.project().clone();
        let path = open.store.path().to_path_buf();
        let context = open
            .project()
            .time_context(sheet_id, Some(self.player.position(TIMELINE)));
        let envelope = bind_playhead(envelope, &context);
        let work = match envelope.request {
            Request::Media(
                MediaCommand::AnalyzeSilence { .. }
                | MediaCommand::AnalyzeScenes { .. }
                | MediaCommand::AnalyzeBlack { .. }
                | MediaCommand::AnalyzeLoudness { .. }
                | MediaCommand::AnalyzeDucking { .. }
                | MediaCommand::StoryboardRender { .. },
            )
            | Request::Timeline(TimelineCommand::MarkersExport { .. }) => Work::Job,
            _ => Work::Interactive,
        };
        Step::Task(
            work,
            Box::new(move |progress| {
                let cancel_flag = progress
                    .as_ref()
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut report =
                    |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                        if let Some((tx, _)) = &progress
                            && (p.frames == p.total || last.elapsed() >= Duration::from_millis(200))
                        {
                            last = Instant::now();
                            let _ = tx.send(ReplyEvent::Progress(ProgressReport {
                                job: None,
                                title: None,
                                queued: None,
                                output: Some(i),
                                outputs: Some(n),
                                path: Some(out.to_path_buf()),
                                frames: Some(p.frames),
                                total: Some(p.total),
                                pass: Some(p.pass),
                                passes: Some(p.passes),
                                measuring: Some(p.measuring),
                                stage: None,
                                elapsed: Some(p.elapsed.as_secs_f64()),
                            }));
                        }
                    };
                crate::session::render(
                    &project,
                    &project.open_sheet(),
                    &path,
                    &envelope,
                    &mut crate::session::Hooks {
                        cancel: &cancel_flag,
                        control: None,
                        latest_project: None,
                        progress: &mut report,
                    },
                )
            }),
        )
    }

    pub(super) fn edit(&mut self, envelope: Envelope, origin: Origin) -> Result<Response> {
        let playhead = self.player.position(TIMELINE);
        self.edit_at(envelope, origin, playhead, Handed::new())
    }

    pub(super) fn color_targets(&self, playhead: i64) -> Result<OneOrMany<ClipRef>> {
        let sheet_id = &self.sheet();
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let mut targets = self.selection.thumbnails.clone();
        if let Some(at) = lookup::gallery::color_clip(p, sheet_id, playhead)
            && !targets.contains(&at)
        {
            targets.push(at);
        }
        let targets = targets.into_iter().map(ClipRef::Id);
        Ok(OneOrMany::Many(targets.collect()))
    }

    fn clip_of(&self, r: &ClipRef) -> Result<ClipId> {
        let sheet_id = &self.sheet();
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        vidcut_core::editor::resolve_clip(p, sheet_id, r, Some(self.player.position(TIMELINE)))
    }

    fn copied(&mut self, clips: &Copied<Vec<TrackClip>>) -> Option<Arc<CopiedClip>> {
        let clips = clips.raw();
        let first = &clips.first()?.clip;
        let p = self.project.as_ref()?.project();
        self.copies += 1;
        let source = vidcut_edit::ops::attributes::source(clips);
        Some(Arc::new(CopiedClip {
            name: p.clip_name(first).unwrap_or_default(),
            picked: vidcut_edit::ops::attributes::picked_at_open(p, &source),
            copy: self.copies,
        }))
    }

    pub(super) fn tracker_bound(&self, mut envelope: Envelope) -> Envelope {
        let sheet_id = &self.sheet();
        let Request::Color(ColorCommand::GradeWindowTrackRun(
            vidcut_commands::GradeWindowTrackRun {
                clip, at, finds, ..
            },
        )) = &mut envelope.request
        else {
            return envelope;
        };
        if finds.is_none() {
            *finds = self.renderer.gui_state().map(|s| s.tracker_finds);
        }
        let Some(p) = self.project.as_ref().map(|o| o.project()) else {
            return envelope;
        };
        let playhead = Some(self.player.position(TIMELINE));
        if let Some(r) = clip
            && let Ok(id) = vidcut_core::editor::resolve_clip(p, sheet_id, r, playhead)
        {
            *r = ClipRef::Id(id);
        }
        let frame = match at {
            Some(spec) => p.time_context(sheet_id, playhead).resolve(spec).ok(),
            None => playhead,
        };
        if let Some(f) = frame {
            *at = Some(TimeSpec::Frames(f));
        }
        envelope
    }

    pub(super) fn edit_at(
        &mut self,
        mut envelope: Envelope,
        origin: Origin,
        playhead: i64,
        handed: Handed,
    ) -> Result<Response> {
        let sheet_id = &self.sheet();
        match &mut envelope.request {
            Request::Edit(EditCommand::EditPaste(vidcut_commands::EditPaste {
                clips,
                compounds,
                cues,
                fps,
                ..
            })) if clips.is_none() && cues.is_none() => match &self.clipboard.held {
                Held::Clips {
                    clips: copied,
                    compounds: used,
                    ..
                } => {
                    (*clips, *fps) = copied.parts();
                    if compounds.is_empty() {
                        compounds.clone_from(used);
                    }
                }
                Held::Cues(copied) => (*cues, *fps) = copied.parts(),
                _ => return Err(Error::usage("the clipboard is empty")),
            },
            Request::Edit(EditCommand::ClipPasteAttributes(
                vidcut_commands::ClipPasteAttributes {
                    from, copied, fps, ..
                },
            )) if from.is_none() && copied.is_none() => {
                let Held::Clips { clips, .. } = &self.clipboard.held else {
                    return Err(Error::usage("the clipboard has no clip"));
                };
                (*copied, *fps) = clips.parts();
            }
            Request::Color(
                ColorCommand::GalleryApply(vidcut_commands::GalleryApply {
                    clips,
                    grade: GradeLevel::Clip,
                    keyframes,
                    ..
                })
                | ColorCommand::GalleryMemoryApply(vidcut_commands::GalleryMemoryApply {
                    clips,
                    grade: GradeLevel::Clip,
                    keyframes,
                    ..
                }),
            ) if clips.is_none() && *keyframes != Some(ApplyKeys::CurrentFrame) => {
                *clips = Some(self.color_targets(playhead)?);
            }
            Request::Color(ColorCommand::GalleryMemoryLoad {
                clips,
                grade: GradeLevel::Clip,
                ..
            }) if clips.is_none() => {
                *clips = Some(self.color_targets(playhead)?);
            }
            Request::Picture(PictureCommand::KeyframesPaste { keyframes, fps, .. })
                if keyframes.is_none() =>
            {
                let Held::Keys(copied) = &self.clipboard.held else {
                    return Err(Error::usage("the clipboard has no keyframes"));
                };
                (*keyframes, *fps) = copied.parts();
            }
            Request::Sound(SoundCommand::AutomationPaste(vidcut_commands::AutomationPaste {
                automation,
                fps,
                ..
            })) if automation.is_none() => {
                let Held::Automation { line, .. } = &self.clipboard.held else {
                    return Err(Error::usage("the clipboard has no automation"));
                };
                (*automation, *fps) = line.parts();
            }
            Request::Color(
                ColorCommand::GalleryGrab {
                    album,
                    memory: None,
                    ..
                }
                | ColorCommand::GalleryMemoryToStill { album, .. }
                | ColorCommand::GalleryImport { album, .. },
            ) if album.is_none() => {
                *album = self.renderer.gui_state().and_then(|s| s.album);
            }
            Request::Color(ColorCommand::GradePaste { settings, fps, .. })
                if settings.is_none() =>
            {
                let Some(copied) = &self.clipboard.node else {
                    return Err(Error::usage("the clipboard has no node"));
                };
                (*settings, *fps) = copied.parts();
            }
            Request::Color(ColorCommand::GradeApply(vidcut_commands::GradeApply {
                from: None,
                prior: None,
                grade,
                fps,
                ..
            })) if grade.is_none() => {
                let Some(copied) = &self.clipboard.grade else {
                    return Err(Error::usage("the clipboard has no grade"));
                };
                (*grade, *fps) = copied.parts();
            }
            Request::Color(ColorCommand::GradeWindowPaste(vidcut_commands::GradeWindowPaste {
                settings,
                ..
            })) if settings.is_none() => {
                if self.clipboard.window.is_none() {
                    return Err(Error::usage("the clipboard has no window"));
                }
                settings.clone_from(&self.clipboard.window);
            }
            Request::Timeline(TimelineCommand::MarksClip { timeline, at, .. })
                if timeline.is_some() && at.is_none() =>
            {
                let shown = timeline.as_ref().and_then(|q| {
                    let p = self.project.as_ref()?.project();
                    let id = lookup::timelines::find(p, q).ok()?;
                    (self.open_source_timeline() == Some(id)).then_some(id)
                });
                if shown.is_some() {
                    *at = Some(TimeSpec::Frames(self.player.position(SOURCE)));
                }
            }
            Request::Media(MediaCommand::MediaMarksSet(vidcut_commands::MediaMarksSet {
                media,
                compound,
                timeline,
                mark_in,
                out,
                ..
            })) => {
                let shown_compound = compound.as_ref().and_then(|q| {
                    let p = self.project.as_ref()?.project();
                    let id = vidcut_edit::ops::compound::pooled_id(p, q).ok()?;
                    (self.open_compound() == Some(id)).then_some(id)
                });
                let shown_timeline = timeline.as_ref().and_then(|q| {
                    let p = self.project.as_ref()?.project();
                    let id = lookup::timelines::find(p, q).ok()?;
                    (self.open_source_timeline() == Some(id)).then_some(id)
                });
                let base = match (compound, &shown_compound, timeline, &shown_timeline) {
                    (Some(_), Some(_), _, _) | (_, _, Some(_), Some(_)) => {
                        Some(self.player.position(SOURCE))
                    }
                    (Some(_), None, _, _) | (_, _, Some(_), None) => None,
                    (None, _, None, _) => media.and_then(|m| self.source_frame_of(m)),
                };
                for spec in [mark_in, out].into_iter().flatten() {
                    if let Some(frame) = base
                        && matches!(
                            spec,
                            TimeSpec::Keyword(Keyword::Playhead) | TimeSpec::Relative(..)
                        )
                    {
                        let resolved = self.project.as_ref().and_then(|p| {
                            let p = p.project();
                            let c = match (shown_compound, shown_timeline) {
                                (Some(id), _) => compound_context(
                                    p,
                                    sheet_id,
                                    p.pooled_compound(id)?,
                                    Some(frame),
                                ),
                                (None, Some(id)) => {
                                    vidcut_core::editor::timeline_context(p, id, Some(frame))?
                                }
                                (None, None) => media_context(p, p.media((*media)?)?, Some(frame)),
                            };
                            c.resolve_from(spec, frame).ok()
                        });
                        if let Some(f) = resolved {
                            *spec = TimeSpec::Frames(f);
                        }
                    }
                }
            }
            _ => {}
        }
        let env = self
            .project
            .as_ref()
            .map(|open| AvEnv::for_project(open.store.path()).heard_only())
            .unwrap_or_default()
            .with_tracks(handed)
            .following(origin != (Origin::Gui { drag: true }));
        let Some(open) = self.project.as_mut() else {
            return Err(no_project());
        };
        let request = envelope.request.clone();
        let settings = env.settings_for(&request);
        let (result, changed) = open.apply(envelope, &settings, &env, Some(playhead));
        self.after_edit(&request, origin, &result, changed);
        result
    }

    pub(super) fn calc_outcome(&mut self, mut inflight: InFlight) -> CalcStep {
        let Some(open) = self.project.as_mut() else {
            return CalcStep::Done(inflight.job.map(Box::new), Box::new(Err(no_project())));
        };
        let mut env = AvEnv::for_project(open.store.path()).following(
            inflight
                .job
                .as_ref()
                .is_none_or(|j| j.origin != (Origin::Gui { drag: true })),
        );
        if inflight.heard_only {
            env = env.heard_only();
        }
        if let Some(handed) = inflight.handed.clone() {
            env = env.with_tracks(handed);
        }
        let request = inflight.envelope.request.clone();
        let mutation = request.is_mutation();
        let refreshed = open.refresh().unwrap_or(false);
        let settings = env.settings_for(&request);
        let origin = inflight.job.as_ref().map_or(Origin::Session, |j| j.origin);
        loop {
            let calc = open.editor.calculate(
                inflight.envelope.clone(),
                inflight.now_ms,
                &settings,
                &inflight.known,
                &env,
                inflight.playhead,
            );
            match calc {
                Err(e) => {
                    let result = Err(e);
                    if refreshed {
                        self.after_edit(&request, origin, &result, true);
                    }
                    return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                }
                Ok(vidcut_core::editor::EditOutcome::Need(need)) if !need.is_async() => {
                    if let Err(e) = crate::env::fetch_sync_need(need, &env, &mut inflight.known) {
                        let result = Err(e);
                        if refreshed {
                            self.after_edit(&request, origin, &result, true);
                        }
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                    }
                }
                Ok(vidcut_core::editor::EditOutcome::Need(need)) => {
                    if inflight.fetched_steps.contains(&need.key()) {
                        let result = Err(Error::conflict(need.conflict_message()));
                        if refreshed {
                            self.after_edit(&request, origin, &result, true);
                        }
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                    }
                    if refreshed {
                        self.project_changed(None);
                    }
                    return CalcStep::Need(Box::new(need), Box::new(inflight));
                }
                Ok(vidcut_core::editor::EditOutcome::Done(mut out)) => {
                    if let Err(e) = crate::env::verify_transcripts(&out.effects.used_transcripts) {
                        let result = Err(e);
                        if refreshed {
                            self.after_edit(&request, origin, &result, true);
                        }
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                    }
                    let effects = std::mem::take(&mut out.effects);
                    out.effects.pg = effects.pg;
                    let file_effects = vidcut_core::editor::EditEffects {
                        used_transcripts: Vec::new(),
                        pg: None,
                        file_writes: effects.file_writes,
                        render_stills: effects.render_stills,
                        import_stills: effects.import_stills,
                        copy_stills: effects.copy_stills,
                        export_stills: effects.export_stills,
                        write_sidecars: effects.write_sidecars,
                    };
                    let dry_run = inflight.envelope.dry_run;
                    if !mutation || !out.commits() {
                        let result = if !dry_run {
                            crate::env::apply_file_effects(&env, &file_effects)
                                .map(|()| out.response)
                        } else {
                            Ok(out.response)
                        };
                        self.after_edit(&request, origin, &result, refreshed);
                        return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                    }
                    let (result, changed) = open.commit_with(*out, mutation, &env, || {
                        if !dry_run {
                            crate::env::apply_file_effects(&env, &file_effects)
                        } else {
                            Ok(())
                        }
                    });
                    if result.is_ok() && !dry_run {
                        env.commit_unpacked();
                    }
                    self.after_edit(&request, origin, &result, changed || refreshed);
                    return CalcStep::Done(inflight.job.map(Box::new), Box::new(result));
                }
            }
        }
    }

    fn after_edit(
        &mut self,
        request: &Request,
        origin: Origin,
        result: &Result<Response>,
        changed: bool,
    ) {
        if changed
            && matches!(
                request,
                Request::Edit(
                    EditCommand::EditAppend { .. }
                        | EditCommand::EditSmartInsert { .. }
                        | EditCommand::EditInsert { .. }
                        | EditCommand::EditOverwrite { .. }
                        | EditCommand::EditRippleOverwrite { .. }
                        | EditCommand::EditFitToFill { .. }
                        | EditCommand::EditReplaceClip { .. }
                        | EditCommand::EditPlaceOnTop { .. }
                        | EditCommand::EditSourceOverwrite { .. }
                )
            )
        {
            self.multi_alone = false;
        }
        if changed
            && let Request::Media(MediaCommand::BinsRename { path, to }) = &request
            && let Some(rest) = self.pool.bin.strip_prefix(path.as_str())
            && (rest.is_empty() || rest.starts_with('/'))
        {
            self.pool.bin = format!("{to}{rest}");
        }
        if let Request::Media(MediaCommand::MediaAddFolder { .. }) = &request
            && let Ok(r) = &result
            && !r.dry_run
            && let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaAddFolder(a)) =
                &r.result
            && self.pool.bin != a.bin
        {
            self.pool.bin = a.bin.clone();
            if !changed {
                self.refresh_source();
            }
        }
        if changed {
            self.project_changed(result.as_ref().ok());
        }
        if let Ok(r) = &result {
            if !r.dry_run && request_opens_timeline(request) {
                self.timeline_open_seq += 1;
                self.selection.ranges.clear();
                self.dirty = true;
            }
            match &request {
                Request::Edit(
                    EditCommand::EditCopy { .. }
                    | EditCommand::EditCopyRanges { .. }
                    | EditCommand::EditCut { .. },
                ) => {
                    match &r.result {
                        vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditCopy(a)) => {
                            match a.as_ref() {
                                vidcut_commands::CopiedAnswer::Clips(c) => {
                                    let clips = Copied::new(c.clips.clone(), c.fps);
                                    let shown = self.copied(&clips);
                                    self.clipboard.held = Held::Clips {
                                        clips,
                                        compounds: c.compounds.clone(),
                                        shown,
                                    };
                                }
                                vidcut_commands::CopiedAnswer::Cues(c) => {
                                    self.clipboard.held =
                                        Held::Cues(Copied::new(c.cues.clone(), c.fps));
                                }
                            }
                        }
                        vidcut_commands::Answer::Edit(
                            vidcut_commands::EditAnswer::EditCopyRanges(c),
                        ) => {
                            let clips = Copied::new(c.clips.clone(), c.fps);
                            let shown = self.copied(&clips);
                            self.clipboard.held = Held::Clips {
                                clips,
                                compounds: c.compounds.clone(),
                                shown,
                            };
                        }
                        vidcut_commands::Answer::Edit(vidcut_commands::EditAnswer::EditCut(a)) => {
                            match a.as_ref() {
                                vidcut_commands::CutAnswer::Clips(c) => {
                                    let clips = Copied::new(c.clips.clone(), c.fps);
                                    let shown = self.copied(&clips);
                                    self.clipboard.held = Held::Clips {
                                        clips,
                                        compounds: c.compounds.clone(),
                                        shown,
                                    };
                                }
                                vidcut_commands::CutAnswer::Cues(c) => {
                                    self.clipboard.held =
                                        Held::Cues(Copied::new(c.cues.clone(), c.fps));
                                }
                            }
                        }
                        _ => {}
                    }
                    if matches!(
                        request,
                        Request::Edit(EditCommand::EditCut(vidcut_commands::EditCut {
                            ranges: Some(_),
                            ..
                        }))
                    ) && !r.dry_run
                    {
                        self.selection.ranges.clear();
                    }
                }
                Request::Edit(EditCommand::EditPaste(vidcut_commands::EditPaste {
                    cues, ..
                })) if !r.dry_run => {
                    self.selection.ranges.clear();
                    if cues.is_none()
                        && let vidcut_commands::Answer::Edit(
                            vidcut_commands::EditAnswer::EditPaste(
                                vidcut_commands::PasteAnswer::Clips { clips },
                            ),
                        ) = &r.result
                    {
                        self.selection.clips = clips.clone().into();
                    }
                }
                Request::Edit(EditCommand::EditDeleteRanges { .. }) if !r.dry_run => {
                    self.selection.ranges.clear();
                }
                Request::Color(ColorCommand::GradeCopy { .. }) => {
                    if let Answer::Color(ColorAnswer::GradeCopy(copied)) = &r.result {
                        match &**copied {
                            GradeCopyAnswer::Node { settings, fps } => {
                                self.clipboard.node = Some(Copied::new((**settings).clone(), *fps));
                            }
                            GradeCopyAnswer::Grade { grade, fps, .. } => {
                                self.clipboard.grade = Some(Copied::new(grade.clone(), *fps));
                            }
                        }
                    }
                }
                Request::Color(ColorCommand::GradeWindowCopy { .. }) => {
                    if let Answer::Color(ColorAnswer::GradeWindowCopy(w)) = &r.result {
                        self.clipboard.window = Some(w.settings.clone());
                    }
                }
                Request::Picture(
                    PictureCommand::KeyframesCopy { .. } | PictureCommand::KeyframesCut { .. },
                ) => {
                    if let vidcut_commands::Answer::Picture(
                        vidcut_commands::PictureAnswer::KeyframesCopy(a)
                        | vidcut_commands::PictureAnswer::KeyframesCut(a),
                    ) = &r.result
                    {
                        self.clipboard.held = Held::Keys(Copied::new(a.keyframes.clone(), a.fps));
                    }
                }
                Request::Sound(
                    SoundCommand::AutomationCopy { .. } | SoundCommand::AutomationCut { .. },
                ) => {
                    if let vidcut_commands::Answer::Sound(
                        vidcut_commands::SoundAnswer::AutomationCopy(a)
                        | vidcut_commands::SoundAnswer::AutomationCut(a),
                    ) = &r.result
                    {
                        self.clipboard.held = Held::Automation {
                            track: a.track,
                            line: Copied::new(a.automation.clone(), a.fps),
                        };
                    }
                }
                Request::Sound(SoundCommand::AutomationRecord { .. }) if !r.dry_run => {
                    self.player.clear_previews();
                }
                _ => {}
            }
            let to = match &request {
                Request::Project(
                    ProjectCommand::HistoryUndo(_)
                    | ProjectCommand::HistoryRedo(_)
                    | ProjectCommand::HistoryGo { .. },
                ) => match &r.result {
                    vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::HistoryUndo(a),
                    ) => a.playhead,
                    vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::HistoryRedo(a),
                    ) => a.playhead,
                    vidcut_commands::Answer::Project(
                        vidcut_commands::ProjectAnswer::HistoryGo(go),
                    ) => match &**go {
                        vidcut_commands::HistoryGoAnswer::Undone(a) => a.playhead,
                        vidcut_commands::HistoryGoAnswer::Redone(a) => a.playhead,
                        vidcut_commands::HistoryGoAnswer::At { .. } => None,
                    },
                    _ => None,
                },
                _ if origin == (Origin::Gui { drag: true }) => None,
                _ => self.project.as_ref().and_then(|o| {
                    moved_to(
                        request,
                        &r.result_public_json(),
                        o.project(),
                        &o.project().open_sheet(),
                    )
                }),
            };
            if !r.dry_run
                && let Some(at) = to
            {
                self.seek(TIMELINE, at, false);
            }
        }
    }
}

pub(super) enum CalcStep {
    Done(Option<Box<Job>>, Box<Result<Response>>),
    Need(Box<vidcut_core::editor::Need>, Box<InFlight>),
}
