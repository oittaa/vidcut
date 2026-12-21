use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use vidcut_bridge::{NATIVE_POLL, NativeAsk, PluginAsk, PluginNews, PluginTarget, Plugins, Wake};
use vidcut_system::threads;
use vidcut_system::threads::Work;

use super::Answers;
use vidcut_plugins::{EditorPoll, HostedPlugin};
use vidcut_project::model::AudioPlugin;
use vidcut_project::plugins::{PluginCatalog, PluginInfo, PluginParamInfo};
use vidcut_render::audio::LivePlugins;

struct PinGuard {
    target: PluginTarget,
    live: LivePlugins,
    host: Arc<Mutex<HostedPlugin>>,
}

impl Drop for PinGuard {
    fn drop(&mut self) {
        self.host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .close_editor();
        self.live.unpin(self.target, &self.host);
    }
}

struct UiWorker {
    target: PluginTarget,
    live: LivePlugins,
    info: PluginInfo,
    format: (u32, u16),
    host: Arc<Mutex<HostedPlugin>>,
    generation: u64,
    shown: Vec<PluginParamInfo>,
    native: Option<NativeAsk>,
    evt_tx: Sender<PluginNews>,
    wake: Wake,
}

impl UiWorker {
    fn send(&self, event: PluginNews) -> bool {
        (self.wake)();
        self.evt_tx.send(event).is_ok()
    }

    fn ready(&mut self) -> bool {
        let (values, faulted, has_editor, params) = {
            let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
            let values = host.get_params();
            (
                values,
                host.is_faulted(),
                host.has_editor(),
                host.parameters().to_vec(),
            )
        };
        self.shown = params;
        self.send(PluginNews::Ready {
            faulted,
            has_editor,
            params: self.shown.clone(),
            values,
        })
    }

    fn reopen(&mut self, spec: &AudioPlugin) -> bool {
        self.generation =
            self.live
                .reopen_pinned(self.target, &self.host, &self.info, spec, self.format);
        let native = self.native.take();
        self.ready() && native.is_none_or(|ask| self.open_native(ask))
    }

    fn open_native(&mut self, ask: NativeAsk) -> bool {
        let opened = self
            .host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .open_editor(&ask.title, Arc::clone(&ask.wanted))
            .is_ok();
        self.native = opened.then(|| ask.clone());
        self.send(PluginNews::NativeOpened(ask, opened)) && self.tell_fault()
    }

    fn close_native(&mut self) -> bool {
        self.native = None;
        self.host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .close_editor();
        self.tell_fault()
    }

    fn tell_fault(&mut self) -> bool {
        let faulted = self
            .host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_faulted();
        !faulted || self.ready()
    }

    fn set_params(&mut self, pairs: &[(u32, f64)]) -> bool {
        let (values, same_params) = {
            let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
            let values = host.set_params(pairs);
            (values, host.parameters() == self.shown)
        };
        if !same_params {
            return self.ready();
        }
        self.send(PluginNews::Values(values))
    }

    fn poll(&mut self) -> bool {
        let cur_gen = self.live.generation(self.target, &self.host);
        if cur_gen != 0 && cur_gen != self.generation {
            self.generation = cur_gen;
            let native = self.native.take();
            if !self.ready() {
                return false;
            }
            if let Some(ask) = native
                && !self.open_native(ask)
            {
                return false;
            }
        }
        let (poll, same_params) = {
            let mut host = self.host.lock().unwrap_or_else(PoisonError::into_inner);
            let poll = host.poll_editor();
            (poll, host.parameters() == self.shown)
        };
        if !same_params && !self.ready() {
            return false;
        }
        if !poll.as_ref().is_some_and(|p| p.open)
            && let Some(ask) = self.native.take()
            && !self.send(PluginNews::NativeClosed(ask))
        {
            return false;
        }
        match poll {
            Some(EditorPoll { edits, state, .. }) if !edits.is_empty() || state.is_some() => {
                self.send(PluginNews::Edited { edits, state })
            }
            Some(_) => true,
            None => self.tell_fault(),
        }
    }

    fn answer(&mut self, cmd: PluginAsk) -> bool {
        match cmd {
            PluginAsk::Shutdown => false,
            PluginAsk::Sync(latest) => {
                let updated = self
                    .host
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .update(&latest);
                if updated {
                    self.ready()
                } else {
                    self.reopen(&latest)
                }
            }
            PluginAsk::Reset { spec, native } => {
                self.native = native;
                self.reopen(&spec)
            }
            PluginAsk::SetParams(pairs) => self.set_params(&pairs),
            PluginAsk::CaptureState(params) => {
                let state = self
                    .host
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_state();
                self.send(PluginNews::StateCaptured { params, state })
            }
            PluginAsk::OpenNative(ask) => self.open_native(ask),
            PluginAsk::CloseNative => self.close_native(),
        }
    }

    fn run(&mut self, cmd_rx: &Receiver<PluginAsk>) {
        let mut pending: Option<PluginAsk> = None;
        loop {
            let cmd = if pending.is_some() {
                pending.take()
            } else if self.native.is_some() {
                match cmd_rx.recv_timeout(NATIVE_POLL) {
                    Ok(cmd) => Some(cmd),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match cmd_rx.recv() {
                    Ok(cmd) => Some(cmd),
                    Err(_) => break,
                }
            };
            let more = match cmd {
                Some(PluginAsk::SetParams(first)) => {
                    let mut merged: BTreeMap<u32, f64> = first.into_iter().collect();
                    while pending.is_none()
                        && let Ok(next) = cmd_rx.try_recv()
                    {
                        match next {
                            PluginAsk::SetParams(more) => merged.extend(more),
                            other => pending = Some(other),
                        }
                    }
                    self.answer(PluginAsk::SetParams(merged.into_iter().collect()))
                }
                Some(cmd) => self.answer(cmd),
                None => self.poll(),
            };
            if !more {
                break;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_ui_worker(
    target: PluginTarget,
    live: LivePlugins,
    info: PluginInfo,
    initial: &AudioPlugin,
    format: (u32, u16),
    native: Option<NativeAsk>,
    cmd_rx: &Receiver<PluginAsk>,
    evt_tx: Sender<PluginNews>,
    wake: Wake,
) {
    let (host, generation) = live.pin_open(target, &info, initial, format);
    let _guard = PinGuard {
        target,
        live: live.clone(),
        host: Arc::clone(&host),
    };
    let mut worker = UiWorker {
        target,
        live,
        info,
        format,
        host,
        generation,
        shown: Vec::new(),
        native: None,
        evt_tx,
        wake,
    };
    if worker.ready() && native.is_none_or(|ask| worker.open_native(ask)) {
        worker.run(cmd_rx);
    }
}

impl Plugins for Answers {
    fn plugin_catalog(&self) -> PluginCatalog {
        match vidcut_storage::cache_db::CacheDb::load_plugins() {
            Ok(cat) => cat,
            Err(e) => {
                vidcut_log::warn!("loading plugin catalog: {e}");
                PluginCatalog::default()
            }
        }
    }

    fn open_plugin(
        &self,
        target: PluginTarget,
        info: PluginInfo,
        initial: AudioPlugin,
        format: (u32, u16),
        native: Option<NativeAsk>,
        wake: Wake,
    ) -> Option<(Sender<PluginAsk>, Receiver<PluginNews>)> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let live = self.live_plugins.clone();
        threads::spawn("vidcut-plugin-ui", Work::Interactive, move || {
            run_ui_worker(
                target, live, info, &initial, format, native, &cmd_rx, evt_tx, wake,
            )
        })
        .ok()?;
        Some((cmd_tx, evt_rx))
    }
}
