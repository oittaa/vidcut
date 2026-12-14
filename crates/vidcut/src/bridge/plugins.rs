use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use vidcut_av::plugins::{EditorPoll, HostedPlugin, ScanConfig, refresh_catalog};
use vidcut_project::model::AudioPlugin;
use vidcut_project::plugins::{PluginCatalog, PluginInfo, PluginParamInfo};
use vidcut_project::preferences::AudioPluginPrefs;

use super::Wake;
use crate::threads::{self, Work};

pub const NATIVE_POLL: Duration = Duration::from_millis(50);
const UI_BLOCK: usize = 512;

pub fn scan_plugins(
    prefs: &AudioPluginPrefs,
    clear_failed: bool,
    wake: Wake,
) -> Receiver<PluginCatalog> {
    let cfg = ScanConfig {
        vst3: prefs.vst3,
        au: prefs.au,
        clap: prefs.clap,
        paths: prefs.folders.clone(),
        disabled: prefs.disabled.clone(),
    };
    let (tx, rx) = mpsc::channel();
    let _ = threads::spawn("vidcut-plugin-scan", Work::Interactive, move || {
        let _ = tx.send(refresh_catalog(&cfg, clear_failed));
        wake();
    });
    rx
}

pub fn open_plugin(
    info: PluginInfo,
    initial: AudioPlugin,
    format: (u32, u16),
    native: Option<NativeAsk>,
    wake: Wake,
) -> Option<(Sender<PluginAsk>, Receiver<PluginNews>)> {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (evt_tx, evt_rx) = mpsc::channel();
    threads::spawn("vidcut-plugin-ui", Work::Interactive, move || {
        run_ui_worker(info, &initial, format, native, &cmd_rx, evt_tx, wake)
    })
    .ok()?;
    Some((cmd_tx, evt_rx))
}

pub enum PluginAsk {
    Sync(AudioPlugin),
    Reset {
        spec: AudioPlugin,
        native: Option<NativeAsk>,
    },
    SetParams(Vec<(u32, f64)>),
    CaptureState(BTreeMap<u32, f64>),
    OpenNative(NativeAsk),
    CloseNative,
    Shutdown,
}

#[derive(Clone)]
pub struct NativeAsk {
    pub title: String,
    pub wanted: Arc<AtomicBool>,
}

pub enum PluginNews {
    Ready {
        faulted: bool,
        has_editor: bool,
        params: Vec<PluginParamInfo>,
        values: Vec<(u32, f64, String)>,
    },
    Values(Vec<(u32, f64, String)>),
    StateCaptured {
        params: BTreeMap<u32, f64>,
        state: Option<String>,
    },
    NativeOpened(NativeAsk, bool),
    NativeClosed(NativeAsk),
    Edited {
        edits: Vec<(u32, f64, String)>,
        state: Option<String>,
    },
}

struct UiWorker {
    info: PluginInfo,
    format: (u32, u16),
    host: HostedPlugin,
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
        let values = self.host.get_params();
        self.shown = self.host.parameters().to_vec();
        self.send(PluginNews::Ready {
            faulted: self.host.is_faulted(),
            has_editor: self.host.has_editor(),
            params: self.shown.clone(),
            values,
        })
    }

    fn reopen(&mut self, spec: &AudioPlugin) -> bool {
        self.host.close_editor();
        let (rate, channels) = self.format;
        self.host = HostedPlugin::open_info(&self.info, spec, rate, channels, UI_BLOCK);
        let native = self.native.take();
        self.ready() && native.is_none_or(|ask| self.open_native(ask))
    }

    fn open_native(&mut self, ask: NativeAsk) -> bool {
        let opened = (self.host)
            .open_editor(&ask.title, Arc::clone(&ask.wanted))
            .is_ok();
        self.native = opened.then(|| ask.clone());
        self.send(PluginNews::NativeOpened(ask, opened)) && self.tell_fault()
    }

    fn close_native(&mut self) -> bool {
        self.native = None;
        self.host.close_editor();
        self.tell_fault()
    }

    fn tell_fault(&mut self) -> bool {
        !self.host.is_faulted() || self.ready()
    }

    fn set_params(&mut self, pairs: &[(u32, f64)]) -> bool {
        let values = self.host.set_params(pairs);
        if self.host.parameters() != self.shown {
            return self.ready();
        }
        self.send(PluginNews::Values(values))
    }

    fn poll(&mut self) -> bool {
        let poll = self.host.poll_editor();
        if self.host.parameters() != self.shown && !self.ready() {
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
            PluginAsk::Sync(latest) if self.host.update(&latest) => self.ready(),
            PluginAsk::Sync(latest) => self.reopen(&latest),
            PluginAsk::Reset { spec, native } => {
                self.native = native;
                self.reopen(&spec)
            }
            PluginAsk::SetParams(pairs) => self.set_params(&pairs),
            PluginAsk::CaptureState(params) => {
                let state = self.host.get_state();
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
        self.host.close_editor();
    }
}

fn run_ui_worker(
    info: PluginInfo,
    initial: &AudioPlugin,
    format: (u32, u16),
    native: Option<NativeAsk>,
    cmd_rx: &Receiver<PluginAsk>,
    evt_tx: Sender<PluginNews>,
    wake: Wake,
) {
    let host = HostedPlugin::open_info(&info, initial, format.0, format.1, UI_BLOCK);
    let mut worker = UiWorker {
        info,
        format,
        host,
        shown: Vec::new(),
        native: None,
        evt_tx,
        wake,
    };
    if worker.ready() && native.is_none_or(|ask| worker.open_native(ask)) {
        worker.run(cmd_rx);
    }
}
