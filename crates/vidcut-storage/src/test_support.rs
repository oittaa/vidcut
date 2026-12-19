use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    Answer, EditAnswer, EditCommand, Envelope, ExportCommand, MediaAdd, MediaCommand,
    ProjectCommand, Request, Response, SourceParams,
};
use vidcut_edit::editor::{
    EditOutcome, EditSettings, Editor, History, KnownValues, Need, ProbedMedia,
};
use vidcut_project::model::{
    AudioInfo, ClipId, MediaInfo, PowerGrades, PowerGradesDelta, Project, Settings, SheetId,
    TrackSlot, TrackView, VideoInfo,
};
use vidcut_project::time::{RangeSpec, Rational};

pub(crate) fn media_info(secs: f64, fps: Rational, audio: bool) -> MediaInfo {
    MediaInfo {
        format: "mov,mp4,m4a,3gp,3g2,mj2".into(),
        duration: secs,
        start_time: 0.0,
        video: Some(VideoInfo {
            codec: "h264".into(),
            profile: None,
            level: None,
            width: 1920,
            height: 1080,
            sar: [1, 1],
            pix_fmt: "yuv420p".into(),
            fps,
            vfr: false,
            first_pts: 0.0,
            duration: secs,
            rotation: 0,
            fields: None,
            hdr: None,
            still: false,
            mastering: None,
            light: None,
            hdr10plus: false,
            alpha: false,
            dolby_vision: None,
            raw: None,
        }),
        audio: if audio {
            vec![AudioInfo {
                index: 0,
                codec: "aac".into(),
                sample_rate: 48_000,
                channels: 2,
                tracks: Default::default(),
                first_pts: 0.0,
                duration: secs,
            }]
        } else {
            vec![]
        },
        timecode: None,
    }
}

#[derive(Default)]
pub(crate) struct FakeEnv {
    pub files: HashMap<PathBuf, MediaInfo>,
    pub powergrades: Mutex<PowerGrades>,
}

impl FakeEnv {
    pub(crate) fn settings(&self) -> EditSettings {
        EditSettings {
            local_stamp: "2026-01-01-00:00:00".into(),
            proxy_dir: PathBuf::from("/proxies"),
            stills_dir: PathBuf::from("/stills"),
            powergrades_dir: PathBuf::from("/powergrades"),
            ..EditSettings::default()
        }
    }

    pub(crate) fn load_powergrades(&self) -> Result<PowerGrades> {
        Ok(self
            .powergrades
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone())
    }

    pub(crate) fn save_powergrades(&self, pg: &PowerGrades) -> Result<()> {
        *self.powergrades.lock().unwrap_or_else(|e| e.into_inner()) = pg.clone();
        Ok(())
    }

    fn apply_powergrades(&self, deltas: &[(PowerGradesDelta, bool)]) -> Result<()> {
        let mut pg = self.load_powergrades()?;
        for (delta, forward) in deltas {
            delta.apply(&mut pg, *forward);
        }
        self.save_powergrades(&pg)
    }

    fn probe(&self, path: &Path) -> Result<ProbedMedia> {
        let info = self
            .files
            .get(path)
            .cloned()
            .ok_or_else(|| Error::media(format!("cannot open {}", path.display())))?;
        Ok(ProbedMedia {
            path: path.to_path_buf(),
            size: 1,
            mtime_ns: 0,
            info,
            sequence: None,
            fingerprint: None,
            subtitles: None,
            font: None,
            tags: Default::default(),
        })
    }

    fn fulfill(&self, need: Need, known: &mut KnownValues) -> Result<()> {
        match need {
            Need::Probe { path, rate } => {
                known.probes.insert((path.clone(), rate), self.probe(&path));
            }
            Need::ProbeMany { items } => {
                for (path, rate) in items {
                    known.probes.insert((path.clone(), rate), self.probe(&path));
                }
            }
            Need::PowerGrades => {
                known.powergrades = Some(self.load_powergrades());
            }
            Need::RenderStill {
                step,
                spec,
                dry_run,
                ..
            } => {
                known
                    .rendered_stills
                    .push((step, *spec, dry_run, Ok("still.exr".into())));
            }
            other => {
                return Err(Error::internal(format!(
                    "unexpected storage test need: {other:?}"
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn apply_with_env(
        &self,
        ed: &mut Editor,
        envelope: Envelope,
        playhead: Option<i64>,
    ) -> Result<Response> {
        if matches!(
            &envelope.request,
            Request::Project(
                ProjectCommand::HistoryUndo(_)
                    | ProjectCommand::HistoryRedo(_)
                    | ProjectCommand::HistoryGo { .. }
                    | ProjectCommand::HistoryMark { .. }
                    | ProjectCommand::HistoryUnmark { .. }
                    | ProjectCommand::HistoryRestore { .. }
                    | ProjectCommand::HistoryGet { .. }
            ) | Request::Export(ExportCommand::RenderEnded { .. })
        ) {
            return ed.apply(envelope, &self.settings(), playhead, 0, |deltas| {
                self.apply_powergrades(deltas)
            });
        }
        let settings = self.settings();
        let mut known = KnownValues::default();
        loop {
            match ed.calculate(envelope.clone(), 0, &settings, &known, playhead)? {
                EditOutcome::Need(need) => self.fulfill(need, &mut known)?,
                EditOutcome::Done(out) => {
                    if !out.commits() {
                        return Ok(out.response);
                    }
                    return ed.commit_with(*out, |pg| {
                        if let Some(delta) = pg {
                            self.apply_powergrades(&[(delta.clone(), true)])?;
                        }
                        Ok(())
                    });
                }
            }
        }
    }
}

pub(crate) struct Fixture {
    pub editor: Editor,
    pub env: FakeEnv,
}

impl Fixture {
    pub(crate) fn sheet(&self) -> SheetId {
        self.editor.project().open_sheet()
    }

    pub(crate) fn new(media: &[(f64, bool)]) -> Self {
        let fps = Rational::new(25, 1).unwrap();
        let mut env = FakeEnv::default();
        let mut paths = Vec::new();
        for (i, (secs, audio)) in media.iter().enumerate() {
            let path = PathBuf::from(format!("/media/{}.mp4", i + 1));
            env.files
                .insert(path.clone(), media_info(*secs, fps, *audio));
            paths.push(path);
        }
        let settings = Settings {
            fps,
            auto_format: false,
            ..Settings::default()
        };
        let mut project = Project::new(settings);
        let mut timeline = project.new_timeline("Timeline 1".into(), String::new());
        timeline.sheet.start_tc = 0;
        project.add_timeline(timeline);
        let mut f = Self {
            editor: Editor::new(project, History::default()),
            env,
        };
        if !paths.is_empty() {
            f.env
                .apply_with_env(
                    &mut f.editor,
                    Envelope::new(Request::Media(MediaCommand::MediaAdd(MediaAdd::new(paths)))),
                    None,
                )
                .unwrap();
        }
        f
    }

    pub(crate) fn append(&mut self, media_idx: usize, a: i64, b: i64) -> ClipId {
        let media = self
            .editor
            .project()
            .media
            .iter()
            .nth(media_idx)
            .unwrap()
            .id;
        let res = self
            .env
            .apply_with_env(
                &mut self.editor,
                Envelope::new(Request::Edit(EditCommand::EditAppend {
                    source: SourceParams {
                        media: Some(media),
                        range: Some(RangeSpec::parse(&format!("{a}f..{b}f")).unwrap()),
                        ..SourceParams::default()
                    },
                    keep_marks: false,
                    across: false,
                })),
                None,
            )
            .unwrap();
        match res.result {
            Answer::Edit(EditAnswer::EditAppend(out)) => out.clip.unwrap(),
            other => panic!("expected append answer, got {other:?}"),
        }
    }
}

pub(crate) fn track<'a>(p: &'a Project, sheet: &SheetId, place: &str) -> Option<TrackView<'a>> {
    let slot = TrackSlot::parse(place).ok()?;
    p.tracks(sheet).by_slot(slot)
}
