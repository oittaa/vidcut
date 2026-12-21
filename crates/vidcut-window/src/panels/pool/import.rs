use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use vidcut_commands::{MediaAdd, MediaCommand, ProjectCommand, Request};
use vidcut_project::folder::{FONT_TYPES, IMAGE_TYPES, MEDIA_TYPES, SUBTITLE_TYPES, is_image};
use vidcut_project::model::{ImageSequence, Matte};
use vidcut_project::time::Rational;

use crate::controls::dialog::escape_cancels;
use crate::controls::theme::dim;

fn filters() -> [(&'static str, Vec<&'static str>); 5] {
    [
        ("all media", media_types()),
        ("video and audio", MEDIA_TYPES.to_vec()),
        ("images", IMAGE_TYPES.to_vec()),
        ("subtitles", SUBTITLE_TYPES.to_vec()),
        ("fonts", FONT_TYPES.to_vec()),
    ]
}

pub(super) fn media_types() -> Vec<&'static str> {
    [MEDIA_TYPES, IMAGE_TYPES, SUBTITLE_TYPES, FONT_TYPES].concat()
}

type PickingFolder = (Option<String>, crate::controls::ask::Picked);
type PickingFiles = (Target, crate::controls::ask::PickedFiles);
type ReadingFolder = (
    PathBuf,
    Option<String>,
    crate::bridge::Pending<crate::bridge::FolderRuns>,
);
type ScanningDrop = (
    Option<String>,
    crate::bridge::Pending<crate::bridge::DroppedScan>,
);

#[derive(Default)]
pub(super) struct ImportUi {
    pub(super) ctx: Option<egui::Context>,
    picks: Picks,
    dropped: Vec<PathBuf>,
    choice: Option<Choice>,
    picking_folder: Vec<PickingFolder>,
    picking_files: Vec<PickingFiles>,
    reading_folder: Vec<ReadingFolder>,
    scanning_drop: Vec<ScanningDrop>,
}

impl ImportUi {
    pub(super) fn asking(&self) -> bool {
        self.choice.is_some()
    }
}

type Picks = Arc<Mutex<VecDeque<Pick>>>;

#[derive(Clone, Default)]
struct Target {
    bin: Option<String>,
    matte: Option<Matte>,
}

impl Target {
    fn media_add(&self, paths: Vec<PathBuf>) -> MediaAdd {
        MediaAdd {
            bin: self.bin.clone(),
            matte: self.matte.clone(),
            ..MediaAdd::new(paths)
        }
    }
}

enum Pick {
    Files(Vec<PathBuf>, Target),
    Folder(PickedFolder),
}

struct PickedFolder {
    path: PathBuf,
    bin: Option<String>,
    runs: Vec<(PathBuf, ImageSequence)>,
}

fn push(picks: &Picks, ctx: Option<&egui::Context>, pick: Pick) {
    picks
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(pick);
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}

struct Choice {
    runs: Vec<Run>,
    others: Vec<PathBuf>,
    files: Vec<PathBuf>,
    folder: Option<PathBuf>,
    to: Target,
    sequences: bool,
    fps: String,
    error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Run {
    name: String,
    count: u64,
    file: PathBuf,
}

fn runs(files: &[PathBuf]) -> (Vec<Run>, Vec<PathBuf>) {
    let (mut runs, mut others) = (Vec::new(), Vec::new());
    let mut taken: HashSet<&Path> = HashSet::new();
    for f in files {
        if taken.contains(f.as_path()) {
            continue;
        }
        let run = is_image(f)
            .then(|| vidcut_bridge::ask().find_sequence(f).ok())
            .flatten()
            .filter(|s| s.count >= 2);
        let Some(s) = run else {
            others.push(f.clone());
            continue;
        };
        let names: HashSet<String> = (0..s.count).map(|k| s.name(s.first + k)).collect();
        for g in files {
            if g.parent() == f.parent()
                && g.file_name()
                    .is_some_and(|n| names.contains(n.to_string_lossy().as_ref()))
            {
                taken.insert(g);
            }
        }
        runs.push(Run {
            name: s.display(),
            count: s.count,
            file: f.clone(),
        });
    }
    (runs, others)
}

fn request(choice: &Choice) -> Result<Request, String> {
    let to = &choice.to;
    let bin = to.bin.clone();
    let fps = match choice.sequences {
        false => None,
        true => Some(
            choice
                .fps
                .trim()
                .parse::<Rational>()
                .ok()
                .filter(|fps| fps.as_f64() > 0.0)
                .ok_or_else(|| format!("{:?} isn't a frame rate", choice.fps))?,
        ),
    };
    if let Some(folder) = &choice.folder {
        return Ok(Request::Media(MediaCommand::MediaAddFolder {
            path: folder.clone(),
            bin,
            sequence: choice.sequences,
            fps,
        }));
    }
    let Some(fps) = fps else {
        return Ok(Request::Media(MediaCommand::MediaAdd(
            to.media_add(choice.files.clone()),
        )));
    };
    let sequences: Vec<PathBuf> = choice.runs.iter().map(|r| r.file.clone()).collect();
    let add = MediaAdd {
        sequence: true,
        fps: Some(fps),
        ..to.media_add(sequences)
    };
    if choice.others.is_empty() {
        return Ok(Request::Media(MediaCommand::MediaAdd(add)));
    }
    Ok(Request::Project(ProjectCommand::Apply {
        commands: vec![
            Request::Media(MediaCommand::MediaAdd(add)),
            Request::Media(MediaCommand::MediaAdd(to.media_add(choice.others.clone()))),
        ],
        label: Some("import media".into()),
    }))
}

pub(crate) struct ImportEnv<'a> {
    pub(crate) has_project: bool,
    pub(crate) fps: Rational,
    pub(crate) folders: &'a mut crate::controls::folders::Folders,
    pub(crate) live: &'a crate::bridge::Bridge,
}

impl crate::panels::pool::PoolUi {
    pub(crate) fn import_ctx(&self) -> Option<egui::Context> {
        self.import.ctx.clone()
    }

    pub(crate) fn push_folder_pick(
        &mut self,
        bin: Option<String>,
        picked: crate::controls::ask::Picked,
    ) {
        self.import.picking_folder.push((bin, picked));
    }

    pub(crate) fn push_files_pick(
        &mut self,
        bin: Option<String>,
        matte: Option<Matte>,
        picked: crate::controls::ask::PickedFiles,
    ) {
        let to = Target { bin, matte };
        self.import.picking_files.push((to, picked));
    }

    fn import_dropped(
        &mut self,
        has_project: bool,
        bin: &str,
        live: &crate::bridge::Bridge,
        paths: Vec<PathBuf>,
    ) {
        if !has_project {
            return;
        }
        let Some(ctx) = self.import.ctx.clone() else {
            return;
        };
        let bin = (!bin.is_empty()).then(|| bin.to_string());
        let pending = live.scan_dropped(paths, crate::controls::video::wake(&ctx));
        self.import.scanning_drop.push((bin, pending));
    }

    pub(crate) fn take_dropped(
        &mut self,
        has_project: bool,
        bin: &str,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
    ) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.import.dropped.extend(dropped);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        } else if !self.import.dropped.is_empty() {
            let paths = std::mem::take(&mut self.import.dropped);
            self.import_dropped(has_project, bin, live, paths);
        }
    }

    pub(crate) fn drop_hint(&self, has_project: bool, ctx: &egui::Context, pool: egui::Rect) {
        if !has_project || ctx.input(|i| i.raw.hovered_files.is_empty()) {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("import-drop"),
        ));
        let colors = crate::controls::theme::colors();
        let card = crate::controls::theme::card(colors.panel);
        let rect = pool - card.outer_margin;
        painter.rect_filled(rect, card.corner_radius, colors.panel.gamma_multiply(0.9));
        painter.rect_stroke(
            rect,
            card.corner_radius,
            egui::Stroke::new(2.0, colors.accent),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Drop to Import",
            egui::TextStyle::Heading.resolve(&ctx.global_style()),
            colors.text,
        );
    }

    fn picked_folder(
        &mut self,
        folders: &mut crate::controls::folders::Folders,
        fps: Rational,
        f: PickedFolder,
    ) -> Option<Request> {
        let parent = f.path.parent().unwrap_or(&f.path);
        folders.remember(crate::controls::folders::Kind::Media, parent);
        if f.runs.is_empty() {
            return Some(Request::Media(MediaCommand::MediaAddFolder {
                path: f.path,
                bin: f.bin,
                sequence: false,
                fps: None,
            }));
        }
        let runs = f
            .runs
            .into_iter()
            .map(|(file, s)| Run {
                name: s.display(),
                count: s.count,
                file,
            })
            .collect();
        self.import.choice = Some(Choice {
            runs,
            others: Vec::new(),
            files: Vec::new(),
            folder: Some(f.path),
            to: Target {
                bin: f.bin,
                matte: None,
            },
            sequences: true,
            fps: fps.decimal(),
            error: None,
        });
        None
    }

    fn picked_files(
        &mut self,
        folders: &mut crate::controls::folders::Folders,
        fps: Rational,
        files: Vec<PathBuf>,
        to: Target,
    ) -> Option<Request> {
        folders.remember(crate::controls::folders::Kind::Media, &files[0]);
        let (runs, others) = runs(&files);
        if runs.is_empty() {
            return Some(Request::Media(MediaCommand::MediaAdd(to.media_add(files))));
        }
        self.import.choice = Some(Choice {
            runs,
            others,
            files,
            folder: None,
            to,
            sequences: true,
            fps: fps.decimal(),
            error: None,
        });
        None
    }

    pub(crate) fn import_window(
        &mut self,
        bin: &str,
        env: ImportEnv<'_>,
        ctx: &egui::Context,
    ) -> Vec<Request> {
        self.import.ctx = Some(ctx.clone());
        self.take_dropped(env.has_project, bin, env.live, ctx);
        for (bin, picked) in std::mem::take(&mut self.import.picking_folder) {
            match picked.take() {
                None => self.import.picking_folder.push((bin, picked)),
                Some(None) => {}
                Some(Some(path)) => {
                    let pending = env
                        .live
                        .read_folder_bg(path.clone(), crate::controls::video::wake(ctx));
                    self.import.reading_folder.push((path, bin, pending));
                }
            }
        }
        for (to, picked) in std::mem::take(&mut self.import.picking_files) {
            match picked.take() {
                None => self.import.picking_files.push((to, picked)),
                Some(files) if !files.is_empty() => {
                    push(&self.import.picks, Some(ctx), Pick::Files(files, to));
                }
                Some(_) => {}
            }
        }
        for (path, bin, pending) in std::mem::take(&mut self.import.reading_folder) {
            match pending.take() {
                None => self.import.reading_folder.push((path, bin, pending)),
                Some(runs) => {
                    push(
                        &self.import.picks,
                        Some(ctx),
                        Pick::Folder(PickedFolder { path, bin, runs }),
                    );
                }
            }
        }
        for (bin, pending) in std::mem::take(&mut self.import.scanning_drop) {
            match pending.take() {
                None => self.import.scanning_drop.push((bin, pending)),
                Some(scan) => {
                    if !scan.files.is_empty() {
                        let to = Target {
                            bin: bin.clone(),
                            matte: None,
                        };
                        push(&self.import.picks, Some(ctx), Pick::Files(scan.files, to));
                    }
                    for (path, runs) in scan.folders {
                        push(
                            &self.import.picks,
                            Some(ctx),
                            Pick::Folder(PickedFolder {
                                path,
                                bin: bin.clone(),
                                runs,
                            }),
                        );
                    }
                }
            }
        }
        let mut send = Vec::new();
        while self.import.choice.is_none() {
            let pick = self
                .import
                .picks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            match pick {
                Some(Pick::Folder(f)) => {
                    if let Some(req) = self.picked_folder(env.folders, env.fps, f) {
                        send.push(req);
                    }
                }
                Some(Pick::Files(files, to)) => {
                    if let Some(req) = self.picked_files(env.folders, env.fps, files, to) {
                        send.push(req);
                    }
                }
                None => break,
            }
        }
        let Some(choice) = self.import.choice.as_mut() else {
            return send;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("import-numbered-images")).show(ctx, |ui| {
            ui.set_max_width(480.0);
            ui.label(egui::RichText::new("Numbered images").strong());
            for run in choice.runs.iter().take(6) {
                ui.label(format!("{}: {} files", run.name, run.count));
            }
            if choice.runs.len() > 6 {
                ui.label(dim(format!("and {} more", choice.runs.len() - 6)));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.radio_value(&mut choice.sequences, true, "One clip each, at");
                ui.add_enabled(
                    choice.sequences,
                    egui::TextEdit::singleline(&mut choice.fps).desired_width(64.0),
                );
                ui.label("fps");
            });
            ui.radio_value(&mut choice.sequences, false, "Separate stills");
            if let Some(e) = &choice.error {
                ui.colored_label(crate::controls::theme::colors().error, e);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Import").clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && escape_cancels(ctx, &modal) {
            done = Some(false);
        }
        match done {
            Some(true) => match request(choice) {
                Ok(request) => {
                    send.push(request);
                    self.import.choice = None;
                }
                Err(message) => choice.error = Some(message),
            },
            Some(false) => self.import.choice = None,
            None => {}
        }
        if self.import.choice.is_none() {
            ctx.request_repaint();
        }
        send
    }
}

pub(crate) fn media_filters() -> [(&'static str, Vec<&'static str>); 5] {
    filters()
}

pub(crate) fn matte_types() -> Vec<&'static str> {
    [MEDIA_TYPES, IMAGE_TYPES].concat()
}
