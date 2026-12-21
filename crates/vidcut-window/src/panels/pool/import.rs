use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;
use vidcut_commands::{MediaAdd, MediaCommand, ProjectCommand, Request};
use vidcut_project::folder::{FONT_TYPES, IMAGE_TYPES, MEDIA_TYPES, SUBTITLE_TYPES, is_image};
use vidcut_project::model::{ImageSequence, Matte, MediaId};
use vidcut_project::time::Rational;

use crate::controls::dialog::escape_cancels;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;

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

impl Workspace {
    pub(crate) fn import_from(&self) -> (Option<String>, PathBuf) {
        let bin = Some(self.snap.pool.bin.clone()).filter(|b| !b.is_empty());
        let folder = self
            .desk
            .folders
            .get(crate::controls::folders::Kind::Media)
            .or_else(|| self.project_folder())
            .unwrap_or_default();
        (bin, folder)
    }

    pub(crate) fn import_folder(&mut self) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import.ctx.clone() else {
            return;
        };
        let (bin, folder) = self.import_from();
        let fut = self
            .desk
            .pickers
            .pick_folder("Import Media Folder", &folder);
        self.pool
            .import
            .picking_folder
            .push((bin, crate::controls::ask::Picked::ask(&ctx, fut)));
    }

    pub(crate) fn import_media(&mut self) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import.ctx.clone() else {
            return;
        };
        let (bin, folder) = self.import_from();
        let filters = filters();
        let filters: Vec<(&str, &[&str])> = filters
            .iter()
            .map(|(name, types)| (*name, types.as_slice()))
            .collect();
        let fut = self
            .desk
            .pickers
            .pick_files("Import Media", &folder, &filters);
        let to = Target { bin, matte: None };
        self.pool
            .import
            .picking_files
            .push((to, crate::controls::ask::PickedFiles::ask(&ctx, fut)));
    }

    pub(super) fn import_matte(&mut self, of: Option<MediaId>) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import.ctx.clone() else {
            return;
        };
        let (bin, folder) = self.import_from();
        let (title, bin) = match of {
            Some(_) => ("Add Clip Matte", None),
            None => ("Add Timeline Matte", bin),
        };
        let to = Target {
            bin,
            matte: Some(Matte { of }),
        };
        let types = [MEDIA_TYPES, IMAGE_TYPES].concat();
        let filters: [(&str, &[&str]); 1] = [("video and images", &types)];
        let fut = self.desk.pickers.pick_files(title, &folder, &filters);
        self.pool
            .import
            .picking_files
            .push((to, crate::controls::ask::PickedFiles::ask(&ctx, fut)));
    }

    fn import_dropped(&mut self, paths: Vec<PathBuf>) {
        if self.project().is_none() {
            return;
        }
        let Some(ctx) = self.pool.import.ctx.clone() else {
            return;
        };
        let (bin, _) = self.import_from();
        let pending = self
            .live
            .scan_dropped(paths, crate::controls::video::wake(&ctx));
        self.pool.import.scanning_drop.push((bin, pending));
    }

    pub(crate) fn take_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.pool.import.dropped.extend(dropped);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        } else if !self.pool.import.dropped.is_empty() {
            let paths = std::mem::take(&mut self.pool.import.dropped);
            self.import_dropped(paths);
        }
    }

    pub(crate) fn drop_hint(&self, ctx: &egui::Context, pool: egui::Rect) {
        if self.project().is_none() || ctx.input(|i| i.raw.hovered_files.is_empty()) {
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

    fn picked_folder(&mut self, f: PickedFolder) {
        let parent = f.path.parent().unwrap_or(&f.path);
        self.desk
            .folders
            .remember(crate::controls::folders::Kind::Media, parent);
        if f.runs.is_empty() {
            self.send_request(Request::Media(MediaCommand::MediaAddFolder {
                path: f.path,
                bin: f.bin,
                sequence: false,
                fps: None,
            }));
            return;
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
        self.pool.import.choice = Some(Choice {
            runs,
            others: Vec::new(),
            files: Vec::new(),
            folder: Some(f.path),
            to: Target {
                bin: f.bin,
                matte: None,
            },
            sequences: true,
            fps: self.fps().decimal(),
            error: None,
        });
    }

    fn picked_files(&mut self, files: Vec<PathBuf>, to: Target) {
        self.desk
            .folders
            .remember(crate::controls::folders::Kind::Media, &files[0]);
        let (runs, others) = runs(&files);
        if runs.is_empty() {
            self.send_request(Request::Media(MediaCommand::MediaAdd(to.media_add(files))));
            return;
        }
        self.pool.import.choice = Some(Choice {
            runs,
            others,
            files,
            folder: None,
            to,
            sequences: true,
            fps: self.fps().decimal(),
            error: None,
        });
    }

    pub(crate) fn import_window(&mut self, ctx: &egui::Context) {
        self.pool.import.ctx = Some(ctx.clone());
        self.take_dropped(ctx);
        for (bin, picked) in std::mem::take(&mut self.pool.import.picking_folder) {
            match picked.take() {
                None => self.pool.import.picking_folder.push((bin, picked)),
                Some(None) => {}
                Some(Some(path)) => {
                    let pending = self
                        .live
                        .read_folder_bg(path.clone(), crate::controls::video::wake(ctx));
                    self.pool.import.reading_folder.push((path, bin, pending));
                }
            }
        }
        for (to, picked) in std::mem::take(&mut self.pool.import.picking_files) {
            match picked.take() {
                None => self.pool.import.picking_files.push((to, picked)),
                Some(files) if !files.is_empty() => {
                    push(&self.pool.import.picks, Some(ctx), Pick::Files(files, to));
                }
                Some(_) => {}
            }
        }
        for (path, bin, pending) in std::mem::take(&mut self.pool.import.reading_folder) {
            match pending.take() {
                None => self.pool.import.reading_folder.push((path, bin, pending)),
                Some(runs) => {
                    push(
                        &self.pool.import.picks,
                        Some(ctx),
                        Pick::Folder(PickedFolder { path, bin, runs }),
                    );
                }
            }
        }
        for (bin, pending) in std::mem::take(&mut self.pool.import.scanning_drop) {
            match pending.take() {
                None => self.pool.import.scanning_drop.push((bin, pending)),
                Some(scan) => {
                    if !scan.files.is_empty() {
                        let to = Target {
                            bin: bin.clone(),
                            matte: None,
                        };
                        push(
                            &self.pool.import.picks,
                            Some(ctx),
                            Pick::Files(scan.files, to),
                        );
                    }
                    for (path, runs) in scan.folders {
                        push(
                            &self.pool.import.picks,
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
        while self.pool.import.choice.is_none() {
            let pick = self
                .pool
                .import
                .picks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            match pick {
                Some(Pick::Folder(f)) => self.picked_folder(f),
                Some(Pick::Files(files, to)) => self.picked_files(files, to),
                None => break,
            }
        }
        let Some(choice) = self.pool.import.choice.as_mut() else {
            return;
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
                    self.send_request(request);
                    self.pool.import.choice = None;
                }
                Err(message) => choice.error = Some(message),
            },
            Some(false) => self.pool.import.choice = None,
            None => {}
        }
        if self.pool.import.choice.is_none() {
            ctx.request_repaint();
        }
    }
}
