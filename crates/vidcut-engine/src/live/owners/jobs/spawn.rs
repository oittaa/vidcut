use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vidcut_base::{Error, Result};
use vidcut_bridge::PreviewAt;
use vidcut_system::threads::Work;

use crate::live::Msg;
use crate::live::handle::Preview;
use crate::live::workers::Workers;

pub(crate) fn plugin_scan(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-plugin-scan", Work::Interactive, f);
}

pub(crate) fn audio_devices(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-audio-devices", Work::Interactive, f);
}

pub(crate) fn wipe(
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    vidcut_system::threads::spawn("vidcut-wipe", Work::Job, f)
}

pub(in crate::live) fn listed_job(id: &str, f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, f);
}

pub(in crate::live) fn measure_interactive(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Interactive, f);
}

pub(in crate::live) fn task(work: Work, f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-task", work, f);
}

pub(in crate::live) fn make(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-make", Work::Interactive, f);
}

pub(in crate::live) fn measure_job(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Job, f);
}

pub(in crate::live) fn masks(f: impl FnOnce() + Send + 'static) {
    let _ = vidcut_system::threads::spawn("vidcut-masks", Work::Job, f);
}

pub(in crate::live) fn previews(
    inbox: Sender<Msg>,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> Option<Sender<Preview>> {
    let (tx, rx) = channel::<Preview>();
    vidcut_system::threads::spawn("vidcut-preview", Work::Interactive, move || {
        let mut past = vidcut_edit::past::Past::default();
        while let Ok(mut job) = rx.recv() {
            std::thread::sleep(Duration::from_millis(30));
            while let Ok(newer) = rx.try_recv() {
                job = newer;
            }
            let result = match (job.saving.wait(), job.at) {
                (false, _) => Err(Error::internal("the last edit isn't saved")),
                (true, PreviewAt::Step(step)) => job.store.history().and_then(|(db, meta)| {
                    past.project_at(&vidcut_edit::Editor::on_db(job.project, db, &meta), step)
                }),
                (true, PreviewAt::Version(id, k)) => job.store.history().and_then(|(db, meta)| {
                    past.version_at(&vidcut_edit::Editor::on_db(job.project, db, &meta), id, k)
                }),
            };
            let done = Msg::Previewed {
                at: job.at,
                rev: job.rev,
                result,
            };
            if inbox.send(done).is_err() {
                return;
            }
            notify();
        }
    })
    .ok()?;
    Some(tx)
}

pub(in crate::live) fn workers(threads: usize) -> Workers {
    let (tx, rx) = channel::<Box<dyn FnOnce() + Send>>();
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..threads.max(1) {
        let rx = rx.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-worker-{i}"), Work::Job, move || {
            loop {
                let job = match rx.lock() {
                    Ok(r) => r.recv(),
                    Err(_) => return,
                };
                match job {
                    Ok(job) => job(),
                    Err(_) => return,
                }
            }
        });
    }
    Workers::from_sender(tx)
}

pub(in crate::live) fn colors(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-colors", Work::Job, job).is_ok()
}

pub(in crate::live) fn history_compact(store: Arc<vidcut_storage::Store>) {
    let _ = vidcut_system::threads::spawn("vidcut-history", Work::Job, move || store.compact());
}

pub(in crate::live) fn layout_worker() -> Sender<Box<dyn FnOnce() + Send>> {
    let (tx, rx) = channel::<Box<dyn FnOnce() + Send>>();
    let _ = vidcut_system::threads::spawn("vidcut-layout", Work::Interactive, move || {
        while let Ok(job) = rx.recv() {
            job();
        }
    });
    tx
}

pub(in crate::live) fn render_plan(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-render-plan", Work::Job, job).is_ok()
}

pub(in crate::live) fn render_index(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-render-index", Work::Job, job).is_ok()
}

pub(in crate::live) fn render_cache(job: Box<dyn FnOnce() + Send>) -> bool {
    vidcut_system::threads::spawn("vidcut-render-cache", Work::Job, job).is_ok()
}

pub(crate) fn storyboard_chunks<T: Sync, R: Send, F>(
    items: &[T],
    chunk: usize,
    f: F,
) -> Result<Vec<R>>
where
    F: Fn(&[T]) -> Result<Vec<R>> + Sync,
{
    let cancel = vidcut_media::cancel::current();
    std::thread::scope(|s| {
        let handles = items
            .chunks(chunk)
            .enumerate()
            .map(|(i, part)| {
                let cancel = cancel.clone();
                let f = &f;
                let name = format!("vidcut-story-{i}");
                vidcut_system::threads::scoped(s, name, Work::current(), move || {
                    let _guard = cancel.map(vidcut_media::cancel::Guard::set);
                    f(part)
                })
            })
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| Error::internal(format!("starting a storyboard thread: {e}")))?;
        let mut all = Vec::with_capacity(items.len());
        for handle in handles {
            let part = handle
                .join()
                .map_err(|_| Error::internal("a storyboard picture panicked"))??;
            all.extend(part);
        }
        Ok(all)
    })
}
