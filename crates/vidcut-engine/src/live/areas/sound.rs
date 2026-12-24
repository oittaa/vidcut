use vidcut_base::{Error, Result};
use vidcut_bridge::JobKind;
use vidcut_commands::{
    Answer, DynamicsPresetDeletedAnswer, DynamicsPresetSavedAnswer, DynamicsPresetsListAnswer,
    Envelope, LoudnessSet, Request, Response, SoundAnswer, SoundCommand,
};

use vidcut_project::loudness::HistoryView;

use crate::live::owners::jobs::JobWork;
use crate::live::{Job, Live, LocalPieces, Step};

pub(in crate::live) fn dispatch(live: &mut Live, envelope: Envelope, job: &Job) -> Step {
    match envelope.request {
        Request::Sound(SoundCommand::DynamicsPresetsSave { track: Some(_), .. }) => {
            if let Request::Sound(SoundCommand::DynamicsPresetsSave { dynamics, .. }) =
                &envelope.request
                && dynamics.is_some()
            {
                return Step::Now(Err(Error::usage(
                    "dynamics.presets.save takes `track` or `dynamics`, not both",
                )));
            }
            if live.headless
                && let Err(e) = job
                    .pieces
                    .record("storage", || live.project.load_headless(&envelope))
            {
                return Step::Now(Err(e));
            }
            let Request::Sound(SoundCommand::DynamicsPresetsSave {
                name,
                track: Some(target),
                overwrite,
                ..
            }) = envelope.request
            else {
                unreachable!()
            };
            let Some(p) = live.project.project() else {
                return Step::Now(Err(if live.headless {
                    live.no_project()
                } else {
                    Error::usage("no project open")
                }));
            };
            let sheet_id = p.open_sheet();
            let current = match job.pieces.record("editor", || {
                vidcut_edit::editor::track_dynamics(p, &sheet_id, &target)
            }) {
                Ok(d) => d,
                Err(e) => return Step::Now(Err(e)),
            };
            let dry_run = envelope.dry_run;
            if live.headless {
                let mut local = LocalPieces::default();
                let res = run_save_dynamics_preset(&name, &current, overwrite, dry_run, &mut local);
                for p in local.into_vec() {
                    job.pieces.push(p.part, p.took);
                }
                Step::Now(res)
            } else {
                Step::Job(
                    JobKind::Command,
                    Box::new(JobWork::SaveDynamicsPreset {
                        name,
                        current: Box::new(current),
                        overwrite,
                        dry_run,
                    }),
                )
            }
        }
        r if r.is_projectless() => live.run_projectless(Envelope {
            request: r,
            ..envelope
        }),
        Request::Sound(SoundCommand::MixerPreview { strip, volume_db }) => {
            let sheet_id = &live.sheet();
            use vidcut_commands::StripRef;
            use vidcut_project::model::Strip;
            let heard = match &strip {
                StripRef::Id(Strip::Bus(id)) => live.playback.preview_bus(*id, volume_db),
                StripRef::Id(Strip::Vca(id)) => live.preview_vca(*id, volume_db),
                StripRef::Id(Strip::Track(id)) => match live
                    .project
                    .project()
                    .and_then(|p| p.tracks(sheet_id).by_id(*id))
                    .map(|t| t.id)
                {
                    Some(id) => live.playback.preview_fader(id, volume_db),
                    None => live.playback.timeline_playing().then_some(false),
                },
                StripRef::Slot(slot) => match live
                    .project
                    .project()
                    .and_then(|p| p.tracks(sheet_id).by_slot(*slot))
                    .map(|t| t.id)
                {
                    Some(id) => live.playback.preview_fader(id, volume_db),
                    None => live.playback.timeline_playing().then_some(false),
                },
                StripRef::Name(_) => live.playback.timeline_playing().then_some(false),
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
                        let label = live
                            .project
                            .project()
                            .and_then(|p| p.tracks(sheet_id).place_of(*id))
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
            live.loudness_response(vidcut_commands::SoundAnswer::LoudnessGet)
        )),
        Request::Sound(SoundCommand::LoudnessSet(LoudnessSet {
            running,
            absolute,
            history_bus,
            integrated,
            momentary,
            short,
        })) => {
            if let Some(bus) = history_bus
                && let Some(p) = live.project.project()
                && p.bus(bus).is_none()
            {
                return Step::Now(Err(Error::not_found(format!(
                    "the timeline has no bus {bus}"
                ))));
            }
            let view = live.settings.loudness_history();
            live.settings.set_loudness_history(HistoryView {
                bus: history_bus.unwrap_or(view.bus),
                integrated: integrated.unwrap_or(view.integrated),
                momentary: momentary.unwrap_or(view.momentary),
                short: short.unwrap_or(view.short),
            });
            if let Some(on) = running {
                live.playback.set_loudness_running(on);
            }
            if let Some(a) = absolute {
                live.settings.set_loudness_absolute(a);
            }
            Step::Now(Ok(
                live.loudness_response(vidcut_commands::SoundAnswer::LoudnessSet)
            ))
        }
        Request::Sound(SoundCommand::LoudnessReset {}) => {
            live.playback.reset_loudness();
            Step::Now(Ok(
                live.loudness_response(vidcut_commands::SoundAnswer::LoudnessReset)
            ))
        }
        Request::Sound(SoundCommand::VoiceoverStop {}) => {
            Step::Now(match live.playback.stop_voiceover() {
                Some(_) => Ok(Response {
                    result: Answer::Sound(SoundAnswer::VoiceoverStop),
                    ..Response::default()
                }),
                None => Err(Error::invalid("no voice-over is being recorded")),
            })
        }
        request => live.default_step(
            Envelope {
                request,
                ..envelope
            },
            job,
        ),
    }
}

pub(in crate::live) fn bind_envelope(live: &Live, cmd: &mut SoundCommand) -> Result<()> {
    if let SoundCommand::AutomationPaste(vidcut_commands::AutomationPaste {
        automation, fps, ..
    }) = cmd
        && automation.is_none()
    {
        let Some((got, got_fps)) = live.workspace.paste_automation() else {
            return Err(Error::usage("the clipboard has no automation"));
        };
        *automation = got;
        *fps = got_fps;
    }
    Ok(())
}

pub(in crate::live) fn after_edit_after_diff(live: &mut Live, cmd: &SoundCommand, r: &Response) {
    match cmd {
        SoundCommand::AutomationCopy { .. } | SoundCommand::AutomationCut { .. } => {
            if let vidcut_commands::Answer::Sound(
                vidcut_commands::SoundAnswer::AutomationCopy(a)
                | vidcut_commands::SoundAnswer::AutomationCut(a),
            ) = &r.result
            {
                live.workspace.set_copied_automation(
                    a.track,
                    vidcut_project::model::Copied::new(a.automation.clone(), a.fps),
                );
            }
        }
        SoundCommand::AutomationRecord { .. } if !r.dry_run => {
            live.playback.clear_previews();
        }
        _ => {}
    }
}

pub(in crate::live) fn run_save_dynamics_preset(
    name: &str,
    current: &vidcut_project::model::TrackDynamics,
    overwrite: bool,
    dry_run: bool,
    pieces: &mut LocalPieces,
) -> Result<Response> {
    let (preset, path) = pieces.record("storage", || {
        let dir = vidcut_storage::settings::dynamics::presets_dir();
        vidcut_storage::settings::dynamics::save_user_preset(
            &dir, name, current, overwrite, dry_run,
        )
    })?;
    Ok(Response {
        result: vidcut_commands::Answer::Sound(vidcut_commands::SoundAnswer::DynamicsPresetsSave(
            vidcut_commands::DynamicsPresetSavedAnswer { preset, path },
        )),
        dry_run,
        ..Response::default()
    })
}

pub(super) fn run_projectless(envelope: Envelope, pieces: &mut LocalPieces) -> Result<Response> {
    let response = match &envelope.request {
        Request::Sound(SoundCommand::DynamicsPresetsList {}) => {
            let (presets, path) = pieces.record("storage", || {
                let dir = vidcut_storage::settings::dynamics::presets_dir();
                let presets = vidcut_storage::settings::dynamics::list_all_presets(&dir);
                (presets, dir)
            });
            Response {
                result: Answer::Sound(SoundAnswer::DynamicsPresetsList(
                    DynamicsPresetsListAnswer { presets, path },
                )),
                ..Response::default()
            }
        }
        Request::Sound(SoundCommand::DynamicsPresetsSave {
            name,
            track: None,
            dynamics,
            overwrite,
        }) => {
            let Some(set) = dynamics.as_deref() else {
                return Err(Error::usage(
                    "dynamics.presets.save needs `track` or `dynamics`",
                ));
            };
            let (preset, path) = pieces.record("storage", || -> Result<_> {
                let dir = vidcut_storage::settings::dynamics::presets_dir();
                let users = vidcut_storage::settings::dynamics::list_user_presets(&dir);
                let d = vidcut_settings::dynamics::patched_named(set, &users)?;
                vidcut_storage::settings::dynamics::save_user_preset(
                    &dir,
                    name,
                    &d,
                    *overwrite,
                    envelope.dry_run,
                )
            })?;
            Response {
                result: Answer::Sound(SoundAnswer::DynamicsPresetsSave(
                    DynamicsPresetSavedAnswer { preset, path },
                )),
                dry_run: envelope.dry_run,
                ..Response::default()
            }
        }
        Request::Sound(SoundCommand::DynamicsPresetsDelete { name }) => {
            let path = pieces.record("storage", || {
                let dir = vidcut_storage::settings::dynamics::presets_dir();
                vidcut_storage::settings::dynamics::delete_user_preset(&dir, name, envelope.dry_run)
            })?;
            Response {
                result: Answer::Sound(SoundAnswer::DynamicsPresetsDelete(
                    DynamicsPresetDeletedAnswer {
                        deleted: name.trim().to_string(),
                        path,
                    },
                )),
                ..Response::default()
            }
        }
        Request::Sound(SoundCommand::VoiceoverDevices {}) => {
            let devices =
                vidcut_play::player::input_devices().map_err(|e| Error::media(e.to_string()))?;
            Response {
                result: Answer::Sound(SoundAnswer::VoiceoverDevices(devices)),
                ..Response::default()
            }
        }
        _ => return Err(Error::internal("command is not projectless")),
    };
    Ok(response)
}
