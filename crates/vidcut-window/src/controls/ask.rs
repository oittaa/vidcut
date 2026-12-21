use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use eframe::egui;
use vidcut_commands::{Envelope, Response};

use crate::bridge;
use crate::controls::video::wake;

#[derive(Debug)]
pub(crate) struct Ask(bridge::Asked);

impl Ask {
    pub(crate) fn send_request(
        live: &bridge::Bridge,
        ctx: &egui::Context,
        request: vidcut_commands::Request,
    ) -> Self {
        Self(live.ask(Envelope::new(request), wake(ctx)))
    }

    pub(crate) fn send_request_dry(
        live: &bridge::Bridge,
        ctx: &egui::Context,
        request: vidcut_commands::Request,
    ) -> Self {
        let mut envelope = Envelope::new(request);
        envelope.dry_run = true;
        Self(live.ask(envelope, wake(ctx)))
    }

    pub(crate) fn stop(&self) {
        self.0.cancel();
    }

    pub(crate) fn take(&self) -> Option<vidcut_base::Result<Response>> {
        self.0.take()
    }
}

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

pub(crate) trait Dialogs: Send + Sync {
    fn save_file(
        &self,
        title: &str,
        folder: &Path,
        name: &str,
        extensions: &[&str],
    ) -> BoxFuture<Option<PathBuf>>;
    fn pick_file(
        &self,
        title: &str,
        folder: &Path,
        extensions: &[&str],
    ) -> BoxFuture<Option<PathBuf>>;
    fn pick_folder(&self, title: &str, folder: &Path) -> BoxFuture<Option<PathBuf>>;
    fn pick_files(
        &self,
        _title: &str,
        _folder: &Path,
        _filters: &[(&str, &[&str])],
    ) -> BoxFuture<Vec<PathBuf>> {
        Box::pin(std::future::ready(Vec::new()))
    }
}

pub(crate) struct RfdDialogs;

impl Dialogs for RfdDialogs {
    fn save_file(
        &self,
        title: &str,
        folder: &Path,
        name: &str,
        extensions: &[&str],
    ) -> BoxFuture<Option<PathBuf>> {
        let fut = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(folder)
            .set_file_name(name)
            .add_filter(extensions.join(", "), extensions)
            .save_file();
        Box::pin(async move { fut.await.map(|f| f.path().to_path_buf()) })
    }

    fn pick_file(
        &self,
        title: &str,
        folder: &Path,
        extensions: &[&str],
    ) -> BoxFuture<Option<PathBuf>> {
        let fut = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(folder)
            .add_filter(extensions.join(", "), extensions)
            .pick_file();
        Box::pin(async move { fut.await.map(|f| f.path().to_path_buf()) })
    }

    fn pick_folder(&self, title: &str, folder: &Path) -> BoxFuture<Option<PathBuf>> {
        let fut = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(folder)
            .pick_folder();
        Box::pin(async move { fut.await.map(|f| f.path().to_path_buf()) })
    }

    fn pick_files(
        &self,
        title: &str,
        folder: &Path,
        filters: &[(&str, &[&str])],
    ) -> BoxFuture<Vec<PathBuf>> {
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_directory(folder);
        for (name, extensions) in filters {
            dialog = dialog.add_filter(*name, extensions);
        }
        let fut = dialog.add_filter("all files", &["*"]).pick_files();
        Box::pin(async move {
            fut.await
                .unwrap_or_default()
                .into_iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        })
    }
}

struct WakeCtx(egui::Context);

impl Wake for WakeCtx {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.request_repaint();
    }
}

struct PickSlot<T> {
    fut: Option<BoxFuture<T>>,
    wake: Arc<WakeCtx>,
}

impl<T> std::fmt::Debug for PickSlot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickSlot").finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Picked(Arc<Mutex<PickSlot<Option<PathBuf>>>>);

impl Picked {
    pub(crate) fn ask(
        ctx: &egui::Context,
        fut: impl Future<Output = Option<PathBuf>> + Send + 'static,
    ) -> Self {
        Self(Arc::new(Mutex::new(PickSlot {
            fut: Some(Box::pin(fut)),
            wake: Arc::new(WakeCtx(ctx.clone())),
        })))
    }

    pub(crate) fn file(ctx: &egui::Context, title: &str) -> Self {
        let fut = rfd::AsyncFileDialog::new().set_title(title).pick_file();
        Self::ask(
            ctx,
            async move { fut.await.map(|f| f.path().to_path_buf()) },
        )
    }

    pub(crate) fn folder(ctx: &egui::Context, title: &str) -> Self {
        let fut = rfd::AsyncFileDialog::new().set_title(title).pick_folder();
        Self::ask(
            ctx,
            async move { fut.await.map(|f| f.path().to_path_buf()) },
        )
    }

    pub(crate) fn take(&self) -> Option<Option<PathBuf>> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let waker = Waker::from(slot.wake.clone());
        let fut = slot.fut.as_mut()?;
        let mut cx = Context::from_waker(&waker);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(val) => {
                slot.fut = None;
                Some(val)
            }
            Poll::Pending => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PickedFiles(Arc<Mutex<PickSlot<Vec<PathBuf>>>>);

impl PickedFiles {
    pub(crate) fn ask(
        ctx: &egui::Context,
        fut: impl Future<Output = Vec<PathBuf>> + Send + 'static,
    ) -> Self {
        Self(Arc::new(Mutex::new(PickSlot {
            fut: Some(Box::pin(fut)),
            wake: Arc::new(WakeCtx(ctx.clone())),
        })))
    }

    pub(crate) fn take(&self) -> Option<Vec<PathBuf>> {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let waker = Waker::from(slot.wake.clone());
        let fut = slot.fut.as_mut()?;
        let mut cx = Context::from_waker(&waker);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(val) => {
                slot.fut = None;
                Some(val)
            }
            Poll::Pending => None,
        }
    }
}

pub(crate) fn ask_download(
    ctx: &egui::Context,
    id: &str,
    needs: &[vidcut_project::catalog::Need],
    go: &str,
) -> Option<bool> {
    let total: u64 = needs.iter().filter_map(|n| n.bytes).sum();
    let unknown = needs.iter().any(|n| n.bytes.is_none());
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(crate::controls::dialog::WIDTH);
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.heading(if unknown {
            "Download?".to_string()
        } else {
            format!("Download {}?", vidcut_project::catalog::size(total))
        });
        ui.add(egui::Label::new(vidcut_project::catalog::listed(needs)).wrap());
        if needs.iter().any(|n| !n.system) {
            crate::controls::dialog::note(
                ui,
                format!("Kept in {}", crate::bridge::ask().models_dir().display()),
            );
        }
        if needs.iter().any(|n| n.system) {
            crate::controls::dialog::note(ui, "macOS downloads and keeps its own model");
        }
        crate::controls::dialog::footer(ui, |ui| {
            if crate::controls::dialog::main_button(ui, go, true) {
                answer = Some(true);
            }
            if ui.button("Not Now").clicked() {
                answer = Some(false);
            }
        });
    });
    if crate::controls::dialog::escape_cancels(ctx, &modal) {
        answer = Some(false);
    }
    answer
}
