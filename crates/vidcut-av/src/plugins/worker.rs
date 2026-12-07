use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vidcut_core::model::PluginFormat;
use vidcut_core::plugins::{PluginInfo, PluginParamInfo, encode_base64};

use super::au::{self, AuInstance};
use super::clap::{self, ClapInstance};
use super::native_ui::NativeEditor;
use super::vst3::{self, Vst3Instance};
use crate::error::{Error, Result};

pub const SCAN_FLAG: &str = "--internal-plugin-scan";
pub const HOST_FLAG: &str = "--internal-plugin-host";

const SCAN_TIMEOUT: Duration = Duration::from_secs(15);
const SHUTDOWN_WAIT: Duration = Duration::from_millis(200);
const MAX_FRAME_BYTES: usize = 64 << 20;

const TAG_OPEN: u8 = 1;
const TAG_SET_PARAMS: u8 = 2;
const TAG_GET_PARAMS: u8 = 3;
const TAG_SET_STATE: u8 = 4;
const TAG_GET_STATE: u8 = 5;
const TAG_RESET: u8 = 6;
const TAG_PROCESS: u8 = 7;
const TAG_OPEN_EDITOR: u8 = 8;
const TAG_CLOSE_EDITOR: u8 = 9;
const TAG_POLL_EDITOR: u8 = 10;
const TAG_QUIT: u8 = 11;
const TAG_ERROR: u8 = 255;

#[derive(Debug, Serialize, Deserialize)]
struct OpenReq {
    format: PluginFormat,
    path: PathBuf,
    id: String,
    sample_rate: f64,
    channels: u16,
    max_block: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct OpenedInfo {
    pub(crate) params: Vec<PluginParamInfo>,
    pub(crate) latency_samples: u32,
    pub(crate) tail_samples: u32,
    pub(crate) has_editor: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct EditorPoll {
    pub(crate) open: bool,
    pub(crate) edits: Vec<(u32, f64, String)>,
    pub(crate) state: Option<String>,
}

fn write_frame(w: &mut impl Write, tag: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut header = [0u8; 5];
    header[0] = tag;
    header[1..5].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&header)?;
    if !payload.is_empty() {
        w.write_all(payload)?;
    }
    w.flush()
}

fn read_frame(r: &mut impl Read) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; 5];
    match r.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let tag = header[0];
    let len = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "plugin frame exceeds size limit",
        ));
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        r.read_exact(&mut payload)?;
    }
    Ok(Some((tag, payload)))
}

fn encode_samples(channels: u16, samples: &[f32]) -> Vec<u8> {
    let frames = if channels == 0 {
        0
    } else {
        samples.len() / usize::from(channels)
    };
    let mut buf = Vec::with_capacity(6 + samples.len() * 4);
    buf.extend_from_slice(&(frames as u32).to_le_bytes());
    buf.extend_from_slice(&channels.to_le_bytes());
    for &s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

fn decode_samples(bytes: &[u8]) -> Option<(u16, Vec<f32>)> {
    if bytes.len() < 6 {
        return None;
    }
    let frames = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let channels = u16::from_le_bytes([bytes[4], bytes[5]]);
    let expected = frames.checked_mul(usize::from(channels))?.checked_mul(4)?;
    if bytes.len() != 6 + expected {
        return None;
    }
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for chunk in bytes[6..].as_chunks::<4>().0 {
        samples.push(f32::from_le_bytes(*chunk));
    }
    Some((channels, samples))
}

pub(crate) enum LocalPlugin {
    Vst3(Box<Vst3Instance>),
    Clap(Box<ClapInstance>),
    Au(Box<AuInstance>),
}

impl LocalPlugin {
    pub(crate) fn open(
        format: PluginFormat,
        path: &Path,
        id: &str,
        sample_rate: f64,
        channels: u16,
        max_block: usize,
    ) -> Result<Self> {
        match format {
            PluginFormat::Vst3 => Ok(Self::Vst3(Box::new(Vst3Instance::open(
                path,
                id,
                sample_rate,
                channels,
                max_block,
            )?))),
            PluginFormat::Clap => Ok(Self::Clap(Box::new(ClapInstance::open(
                path,
                id,
                sample_rate,
                channels,
                max_block,
            )?))),
            PluginFormat::Au => Ok(Self::Au(Box::new(AuInstance::open(
                id,
                sample_rate,
                channels,
                max_block,
            )?))),
        }
    }

    pub(crate) fn opened_info(&self) -> OpenedInfo {
        match self {
            Self::Vst3(v) => OpenedInfo {
                params: v.parameters(),
                latency_samples: v.latency_samples(),
                tail_samples: v.tail_samples(),
                has_editor: v.has_editor(),
            },
            Self::Clap(c) => OpenedInfo {
                params: c.parameters(),
                latency_samples: c.latency_samples(),
                tail_samples: c.tail_samples(),
                has_editor: c.has_editor(),
            },
            Self::Au(a) => OpenedInfo {
                params: a.parameters(),
                latency_samples: a.latency_samples(),
                tail_samples: a.tail_samples(),
                has_editor: false,
            },
        }
    }

    pub(crate) fn set_param(&mut self, id: u32, value: f64) -> String {
        match self {
            Self::Vst3(v) => v.set_param(id, value),
            Self::Clap(c) => c.set_param(id, value),
            Self::Au(a) => a.set_param(id, value),
        }
    }

    pub(crate) fn param_values(&self) -> Vec<(u32, f64, String)> {
        match self {
            Self::Vst3(v) => v.param_values(),
            Self::Clap(c) => c.param_values(),
            Self::Au(a) => a.param_values(),
        }
    }

    pub(crate) fn set_state(&mut self, bytes: &[u8]) {
        match self {
            Self::Vst3(v) => v.set_state(bytes),
            Self::Clap(c) => c.set_state(bytes),
            Self::Au(a) => a.set_state(bytes),
        }
    }

    pub(crate) fn get_state(&self) -> Vec<u8> {
        match self {
            Self::Vst3(v) => v.get_state(),
            Self::Clap(c) => c.get_state(),
            Self::Au(a) => a.get_state(),
        }
    }

    pub(crate) fn reset(&mut self) {
        match self {
            Self::Vst3(v) => v.reset(),
            Self::Clap(c) => c.reset(),
            Self::Au(a) => a.reset(),
        }
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32]) {
        match self {
            Self::Vst3(v) => v.process(interleaved),
            Self::Clap(c) => c.process(interleaved),
            Self::Au(a) => a.process(interleaved),
        }
    }

    fn open_editor(&self, title: &str) -> std::result::Result<NativeEditor, String> {
        match self {
            Self::Vst3(v) => {
                let view = v
                    .create_view()
                    .ok_or_else(|| "plugin has no native editor view".to_string())?;
                NativeEditor::open_vst3(view, title)
            }
            Self::Clap(_) | Self::Au(_) => {
                Err("native editor view is not supported for this format yet".into())
            }
        }
    }

    fn take_editor_edits(&mut self) -> Vec<(u32, f64, String)> {
        match self {
            Self::Vst3(v) => v.take_editor_edits(),
            Self::Clap(_) | Self::Au(_) => Vec::new(),
        }
    }
}

pub fn run_scan_command(format_str: &str, target: &str) -> Result<String> {
    let format = match format_str {
        "vst3" => PluginFormat::Vst3,
        "clap" => PluginFormat::Clap,
        "au" => PluginFormat::Au,
        other => return Err(Error::Invalid(format!("unknown plugin format: {other}"))),
    };
    let plugins = match format {
        PluginFormat::Vst3 => vst3::scan_module(Path::new(target))?,
        PluginFormat::Clap => clap::scan_module(Path::new(target))?,
        PluginFormat::Au => vec![au::scan_one(target)?],
    };
    serde_json::to_string(&plugins).map_err(|e| Error::Invalid(e.to_string()))
}

pub fn run_host_worker() -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut writer = BufWriter::new(stdout.lock());
    let (tx, rx) = mpsc::channel::<Option<(u8, Vec<u8>)>>();
    std::thread::Builder::new()
        .name("vidcut-plugin-rx".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdin.lock());
            loop {
                match read_frame(&mut reader) {
                    Ok(Some(frame)) => {
                        if tx.send(Some(frame)).is_err() {
                            break;
                        }
                    }
                    Ok(None) | Err(_) => {
                        let _ = tx.send(None);
                        break;
                    }
                }
            }
        })
        .map_err(|e| Error::Invalid(format!("starting plugin worker reader: {e}")))?;

    let mut plugin: Option<LocalPlugin> = None;
    let mut editor: Option<NativeEditor> = None;

    loop {
        if let Some(ed) = editor.as_mut()
            && !ed.pump()
        {
            editor = None;
        }
        let msg = if editor.is_some() {
            match rx.recv_timeout(Duration::from_millis(16)) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
            }
        } else {
            rx.recv().ok().flatten()
        };
        let Some((tag, payload)) = msg else {
            break;
        };
        let reply: std::result::Result<(u8, Vec<u8>), String> = match tag {
            TAG_OPEN => serde_json::from_slice::<OpenReq>(&payload)
                .map_err(|e| e.to_string())
                .and_then(|req| {
                    editor = None;
                    let inst = LocalPlugin::open(
                        req.format,
                        &req.path,
                        &req.id,
                        req.sample_rate,
                        req.channels,
                        req.max_block,
                    )
                    .map_err(|e| e.to_string())?;
                    let info = inst.opened_info();
                    plugin = Some(inst);
                    serde_json::to_vec(&info)
                        .map(|b| (TAG_OPEN, b))
                        .map_err(|e| e.to_string())
                }),
            TAG_SET_PARAMS => match plugin.as_mut() {
                Some(p) => serde_json::from_slice::<Vec<(u32, f64)>>(&payload)
                    .map_err(|e| e.to_string())
                    .and_then(|pairs| {
                        let updated: Vec<(u32, f64, String)> = pairs
                            .into_iter()
                            .map(|(id, v)| {
                                let disp = p.set_param(id, v);
                                (id, v, disp)
                            })
                            .collect();
                        serde_json::to_vec(&updated)
                            .map(|b| (TAG_SET_PARAMS, b))
                            .map_err(|e| e.to_string())
                    }),
                None => Err("plugin not open".into()),
            },
            TAG_GET_PARAMS => match plugin.as_ref() {
                Some(p) => serde_json::to_vec(&p.param_values())
                    .map(|b| (TAG_GET_PARAMS, b))
                    .map_err(|e| e.to_string()),
                None => Err("plugin not open".into()),
            },
            TAG_SET_STATE => match plugin.as_mut() {
                Some(p) => {
                    p.set_state(&payload);
                    Ok((TAG_SET_STATE, Vec::new()))
                }
                None => Err("plugin not open".into()),
            },
            TAG_GET_STATE => match plugin.as_ref() {
                Some(p) => Ok((TAG_GET_STATE, p.get_state())),
                None => Err("plugin not open".into()),
            },
            TAG_RESET => match plugin.as_mut() {
                Some(p) => {
                    p.reset();
                    Ok((TAG_RESET, Vec::new()))
                }
                None => Err("plugin not open".into()),
            },
            TAG_PROCESS => match plugin.as_mut() {
                Some(p) => match decode_samples(&payload) {
                    Some((_ch, mut samples)) => {
                        p.process(&mut samples);
                        let mut out = Vec::with_capacity(samples.len() * 4);
                        for s in samples {
                            out.extend_from_slice(&s.to_le_bytes());
                        }
                        Ok((TAG_PROCESS, out))
                    }
                    None => Err("malformed audio block".into()),
                },
                None => Err("plugin not open".into()),
            },
            TAG_OPEN_EDITOR => match plugin.as_ref() {
                Some(p) => {
                    let title = String::from_utf8_lossy(&payload).into_owned();
                    editor = None;
                    match p.open_editor(&title) {
                        Ok(ed) => {
                            editor = Some(ed);
                            Ok((TAG_OPEN_EDITOR, Vec::new()))
                        }
                        Err(e) => Err(e),
                    }
                }
                None => Err("plugin not open".into()),
            },
            TAG_CLOSE_EDITOR => {
                editor = None;
                Ok((TAG_CLOSE_EDITOR, Vec::new()))
            }
            TAG_POLL_EDITOR => match plugin.as_mut() {
                Some(p) => {
                    if let Some(ed) = editor.as_mut()
                        && !ed.pump()
                    {
                        editor = None;
                    }
                    let edits = p.take_editor_edits();
                    let state = if !edits.is_empty() {
                        let raw = p.get_state();
                        (!raw.is_empty()).then(|| encode_base64(&raw))
                    } else {
                        None
                    };
                    let poll = EditorPoll {
                        open: editor.is_some(),
                        edits,
                        state,
                    };
                    serde_json::to_vec(&poll)
                        .map(|b| (TAG_POLL_EDITOR, b))
                        .map_err(|e| e.to_string())
                }
                None => Err("plugin not open".into()),
            },
            TAG_QUIT => {
                let _ = write_frame(&mut writer, TAG_QUIT, &[]);
                break;
            }
            other => Err(format!("unknown plugin worker command {other}")),
        };
        let write_ok = match reply {
            Ok((rtag, data)) => write_frame(&mut writer, rtag, &data),
            Err(msg) => write_frame(&mut writer, TAG_ERROR, msg.as_bytes()),
        };
        if write_ok.is_err() {
            break;
        }
    }
    drop(editor);
    drop(plugin);
    Ok(())
}

pub(crate) fn worker_exe() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("VIDCUT_PLUGIN_WORKER") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_string_lossy().to_ascii_lowercase();
    if stem == "vidcut" {
        return Some(exe);
    }
    let sibling = exe.with_file_name(if cfg!(windows) {
        "vidcut.exe"
    } else {
        "vidcut"
    });
    sibling.is_file().then_some(sibling)
}

fn format_arg(format: PluginFormat) -> &'static str {
    match format {
        PluginFormat::Vst3 => "vst3",
        PluginFormat::Au => "au",
        PluginFormat::Clap => "clap",
    }
}

pub(crate) fn scan_isolated(
    format: PluginFormat,
    target: &str,
) -> std::result::Result<Vec<PluginInfo>, String> {
    let Some(exe) = worker_exe() else {
        return match format {
            PluginFormat::Vst3 => vst3::scan_module(Path::new(target)),
            PluginFormat::Clap => clap::scan_module(Path::new(target)),
            PluginFormat::Au => au::scan_one(target).map(|p| vec![p]),
        }
        .map_err(|e| e.to_string());
    };
    let mut cmd = Command::new(exe);
    cmd.arg(SCAN_FLAG)
        .arg(format_arg(format))
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn plugin scanner: {e}"))?;
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let out_handle = std::thread::Builder::new()
        .name("vidcut-plugin-out".into())
        .spawn(move || {
            let mut buf = String::new();
            if let Some(mut s) = stdout.take() {
                let _ = s.read_to_string(&mut buf);
            }
            buf
        })
        .map_err(|e| e.to_string())?;
    let err_handle = std::thread::Builder::new()
        .name("vidcut-plugin-err".into())
        .spawn(move || {
            let mut buf = String::new();
            if let Some(mut s) = stderr.take() {
                let _ = s.read_to_string(&mut buf);
            }
            buf
        })
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() >= SCAN_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                break Err("plugin timed out during scan".to_string());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(format!("plugin scanner wait failed: {e}"));
            }
        }
    };
    let stdout_text = out_handle.join().unwrap_or_default();
    let stderr_text = err_handle.join().unwrap_or_default();
    let status = status?;
    if !status.success() {
        let detail = stderr_text.trim();
        if detail.is_empty() {
            return Err(format!("plugin crashed during scan ({status})"));
        }
        return Err(detail.lines().next().unwrap_or(detail).to_string());
    }
    serde_json::from_str::<Vec<PluginInfo>>(&stdout_text)
        .map_err(|e| format!("invalid scan output: {e}"))
}

#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

pub(crate) struct RemotePlugin {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    stdout: BufReader<ChildStdout>,
    channels: u16,
    info: OpenedInfo,
}

impl RemotePlugin {
    pub(crate) fn open(
        format: PluginFormat,
        path: &Path,
        id: &str,
        sample_rate: f64,
        channels: u16,
        max_block: usize,
    ) -> std::result::Result<Self, String> {
        let exe =
            worker_exe().ok_or_else(|| "vidcut plugin worker binary not found".to_string())?;
        let mut cmd = Command::new(exe);
        cmd.arg(HOST_FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        hide_console(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to start plugin host process: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "missing plugin host stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "missing plugin host stdout".to_string())?;
        let mut remote = Self {
            child,
            stdin: Some(BufWriter::new(stdin)),
            stdout: BufReader::new(stdout),
            channels,
            info: OpenedInfo {
                params: Vec::new(),
                latency_samples: 0,
                tail_samples: 0,
                has_editor: false,
            },
        };
        let req = OpenReq {
            format,
            path: path.to_path_buf(),
            id: id.to_string(),
            sample_rate,
            channels,
            max_block,
        };
        let payload = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
        let reply = remote.call(TAG_OPEN, &payload)?;
        remote.info = serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
        Ok(remote)
    }

    pub(crate) fn info(&self) -> &OpenedInfo {
        &self.info
    }

    fn call(&mut self, tag: u8, payload: &[u8]) -> std::result::Result<Vec<u8>, String> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "plugin host closed".to_string())?;
        write_frame(stdin, tag, payload)
            .map_err(|e| format!("plugin host crashed during write: {e}"))?;
        let Some((rtag, data)) = read_frame(&mut self.stdout)
            .map_err(|e| format!("plugin host crashed during read: {e}"))?
        else {
            return Err("plugin host exited unexpectedly".into());
        };
        if rtag == TAG_ERROR {
            return Err(String::from_utf8_lossy(&data).into_owned());
        }
        if rtag != tag {
            return Err(format!("unexpected plugin reply tag {rtag}"));
        }
        Ok(data)
    }

    pub(crate) fn set_params(
        &mut self,
        pairs: &[(u32, f64)],
    ) -> std::result::Result<Vec<(u32, f64, String)>, String> {
        let payload = serde_json::to_vec(pairs).map_err(|e| e.to_string())?;
        let reply = self.call(TAG_SET_PARAMS, &payload)?;
        serde_json::from_slice(&reply).map_err(|e| e.to_string())
    }

    pub(crate) fn get_params(&mut self) -> std::result::Result<Vec<(u32, f64, String)>, String> {
        let reply = self.call(TAG_GET_PARAMS, &[])?;
        serde_json::from_slice(&reply).map_err(|e| e.to_string())
    }

    pub(crate) fn set_state(&mut self, bytes: &[u8]) -> std::result::Result<(), String> {
        let _ = self.call(TAG_SET_STATE, bytes)?;
        Ok(())
    }

    pub(crate) fn get_state(&mut self) -> std::result::Result<Vec<u8>, String> {
        self.call(TAG_GET_STATE, &[])
    }

    pub(crate) fn reset(&mut self) -> std::result::Result<(), String> {
        let _ = self.call(TAG_RESET, &[])?;
        Ok(())
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32]) -> std::result::Result<(), String> {
        if interleaved.is_empty() {
            return Ok(());
        }
        let payload = encode_samples(self.channels, interleaved);
        let reply = self.call(TAG_PROCESS, &payload)?;
        if reply.len() != interleaved.len() * 4 {
            return Err("plugin returned unexpected sample count".into());
        }
        for (dst, chunk) in interleaved.iter_mut().zip(reply.as_chunks::<4>().0) {
            let s = f32::from_le_bytes(*chunk);
            *dst = if s.is_finite() { s } else { 0.0 };
        }
        Ok(())
    }

    pub(crate) fn open_editor(&mut self, title: &str) -> std::result::Result<(), String> {
        let _ = self.call(TAG_OPEN_EDITOR, title.as_bytes())?;
        Ok(())
    }

    pub(crate) fn close_editor(&mut self) -> std::result::Result<(), String> {
        let _ = self.call(TAG_CLOSE_EDITOR, &[])?;
        Ok(())
    }

    pub(crate) fn poll_editor(&mut self) -> std::result::Result<EditorPoll, String> {
        let reply = self.call(TAG_POLL_EDITOR, &[])?;
        serde_json::from_slice(&reply).map_err(|e| e.to_string())
    }
}

impl Drop for RemotePlugin {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = write_frame(&mut stdin, TAG_QUIT, &[]);
        }
        let started = Instant::now();
        while started.elapsed() < SHUTDOWN_WAIT {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::{decode_samples, encode_samples, read_frame, write_frame};

    #[test]
    fn binary_frame_round_trips_tag_and_payload() {
        let mut wire = Vec::new();
        write_frame(&mut wire, 7, b"hello").unwrap();
        let mut cursor = Cursor::new(wire);
        assert_eq!(
            read_frame(&mut cursor).unwrap(),
            Some((7, b"hello".to_vec()))
        );
        assert_eq!(read_frame(&mut cursor).unwrap(), None);
    }

    #[test]
    fn packed_sample_buffer_round_trips_exact_floats() {
        let input = [0.25f32, -0.5, 1.0, 0.0];
        let encoded = encode_samples(2, &input);
        assert_eq!(decode_samples(&encoded), Some((2, input.to_vec())));
    }
}
