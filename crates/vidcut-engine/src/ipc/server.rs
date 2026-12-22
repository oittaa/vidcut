use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::{Envelope, ProgressReport, Response};

use super::transport::{Listener, Stream};

type Handler = dyn Fn(
        Envelope,
        Option<PathBuf>,
        &mut dyn FnMut(Option<ProgressReport>) -> bool,
    ) -> Result<Response>
    + Send
    + Sync;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub line: u64,
    pub(crate) connections: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            line: 64 << 20,
            connections: 64,
        }
    }
}

pub fn start(path: &Path, handler: Arc<Handler>) -> std::io::Result<()> {
    start_limited(path, handler, Limits::default())
}

fn start_limited(path: &Path, handler: Arc<Handler>, limits: Limits) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        super::private_dir(dir)?;
    }
    let listener = Listener::bind(path)?;
    let open = Arc::new(AtomicUsize::new(0));
    vidcut_system::threads::spawn(
        "vidcut-ipc",
        vidcut_system::threads::Work::Interactive,
        move || {
            loop {
                let Ok(mut stream) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                };
                if open.load(Ordering::SeqCst) >= limits.connections {
                    let e = Error::usage(format!(
                        "this vidcut GUI is serving {} connections already; try again later",
                        limits.connections
                    ));
                    let _ = write_failure(&mut stream, "null", &e);
                    continue;
                }
                let slot = Slot::take(&open);
                let handler = handler.clone();
                let _ = vidcut_system::threads::spawn(
                    "vidcut-ipc-conn",
                    vidcut_system::threads::Work::Interactive,
                    move || {
                        let _slot = slot;
                        serve(stream, &*handler, limits.line);
                    },
                );
            }
        },
    )?;
    Ok(())
}

struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(open: &Arc<AtomicUsize>) -> Self {
        open.fetch_add(1, Ordering::SeqCst);
        Self(open.clone())
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Serialize)]
struct ErrorData {
    code: ErrorCode,
}

#[derive(Serialize)]
struct RpcError<'a> {
    code: i32,
    data: ErrorData,
    message: &'a str,
}

#[derive(Serialize)]
struct ProgressMessage<'a> {
    jsonrpc: &'static str,
    method: &'static str,
    params: &'a ProgressReport,
}

fn write_line(writer: &mut Stream, mut line: Vec<u8>) -> std::io::Result<()> {
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

fn write_failure(writer: &mut Stream, id: &str, e: &Error) -> std::io::Result<()> {
    let mut line = Vec::new();
    line.extend_from_slice(br#"{"error":"#);
    let err = RpcError {
        code: e.code.exit_code(),
        data: ErrorData { code: e.code },
        message: &e.message,
    };
    serde_json::to_writer(&mut line, &err).map_err(std::io::Error::other)?;
    line.extend_from_slice(br#","id":"#);
    line.extend_from_slice(id.as_bytes());
    line.extend_from_slice(br#","jsonrpc":"2.0"}"#);
    write_line(writer, line)
}

fn write_result(writer: &mut Stream, id: &str, response: &Response) -> std::io::Result<()> {
    let mut line = Vec::new();
    line.extend_from_slice(br#"{"id":"#);
    line.extend_from_slice(id.as_bytes());
    line.extend_from_slice(br#","jsonrpc":"2.0","result":"#);
    serde_json::to_writer(&mut line, &vidcut_json::response_to_ipc_json(&response))
        .map_err(std::io::Error::other)?;
    line.push(b'}');
    write_line(writer, line)
}

fn write_progress(writer: &mut Stream, params: &ProgressReport) -> std::io::Result<()> {
    let msg = ProgressMessage {
        jsonrpc: "2.0",
        method: "progress",
        params,
    };
    let line = serde_json::to_vec(&msg).map_err(std::io::Error::other)?;
    write_line(writer, line)
}

fn serve(stream: Stream, handler: &Handler, max_line: u64) {
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut writer = stream;
    let mut reader = BufReader::new(read_half);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut reader).take(max_line + 1).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let content = buf.strip_suffix(b"\n").unwrap_or(&buf);
        if content.len() as u64 > max_line {
            let e = Error::usage(format!("a request is limited to {max_line} bytes"));
            let _ = write_failure(&mut writer, "null", &e);
            return;
        }
        let Ok(line) = std::str::from_utf8(content) else {
            let e = Error::usage("a request must be UTF-8 JSON");
            if write_failure(&mut writer, "null", &e).is_err() {
                return;
            }
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        let (id, outcome) = answer(line, handler, &mut writer);
        let sent = match outcome {
            Ok(response) => write_result(&mut writer, id, &response),
            Err(e) => write_failure(&mut writer, id, &e),
        };
        if sent.is_err() {
            return;
        }
    }
}

fn answer<'a>(
    line: &'a str,
    handler: &Handler,
    writer: &mut Stream,
) -> (&'a str, Result<Response>) {
    let (id, project, envelope) = vidcut_json::envelope_from_ipc_line(line);
    let envelope = match envelope {
        Ok(e) => e,
        Err(e) => return (id, Err(e)),
    };
    let mut progress = |params: Option<ProgressReport>| {
        if writer.peer_gone() {
            return false;
        }
        let Some(params) = params else {
            return true;
        };
        write_progress(writer, &params).is_ok()
    };
    (id, handler(envelope, project, &mut progress))
}
