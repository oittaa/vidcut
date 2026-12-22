use std::io::{BufReader, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;
use vidcut_system::threads::Work;

use serde_json::Value;
use vidcut_base::{Error, ErrorCode, Result};
use vidcut_commands::{Envelope, Response};

use super::transport::Stream;

pub(crate) fn call(
    socket: &Path,
    envelope: &Envelope,
    project: Option<&Path>,
    progress: &mut dyn FnMut(&Value),
    cancel: Option<&AtomicBool>,
) -> Result<Response> {
    call_with_timeout(socket, envelope, project, progress, cancel, None)
}

pub(crate) fn call_with_timeout(
    socket: &Path,
    envelope: &Envelope,
    project: Option<&Path>,
    progress: &mut dyn FnMut(&Value),
    cancel: Option<&AtomicBool>,
    read_timeout: Option<Duration>,
) -> Result<Response> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(Error::new(ErrorCode::Cancelled, "cancelled"));
    }
    let mut stream = Stream::connect(socket).map_err(|e| {
        Error::no_instance(format!(
            "can't reach the vidcut GUI at {}: {e}",
            socket.display()
        ))
    })?;
    let mut line = super::request_json(1, envelope, project)?.to_string();
    line.push('\n');
    let lost = |e: std::io::Error| Error::no_instance(format!("lost the vidcut GUI: {e}"));
    let watched = match cancel {
        Some(c) => Some((c, stream.try_clone().map_err(lost)?)),
        None => None,
    };
    let method = envelope.request.method();
    if let Err(e) = stream
        .write_all(line.as_bytes())
        .and_then(|()| stream.flush())
    {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        return match read_answer(BufReader::new(stream), &method, progress) {
            Err(answer) if answer.code == ErrorCode::NoInstance => Err(lost(e)),
            answer => answer,
        };
    }
    let (answered, waiting) = channel::<()>();
    std::thread::scope(|scope| {
        if let Some((cancel, s)) = &watched {
            vidcut_system::threads::scoped(scope, "vidcut-cancel", Work::Interactive, move || {
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = s.shutdown();
                        return;
                    }
                    match waiting.recv_timeout(Duration::from_millis(20)) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                }
            })
            .map_err(|e| Error::internal(format!("starting the cancel watcher: {e}")))?;
        }
        if let Some(timeout) = read_timeout {
            let _ = stream.set_read_timeout(Some(timeout));
        }
        let answer = read_answer(BufReader::new(stream), &method, progress);
        drop(answered);
        match answer {
            Err(_) if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) => {
                Err(Error::new(ErrorCode::Cancelled, "cancelled"))
            }
            answer => answer,
        }
    })
}

fn read_answer(
    mut reader: BufReader<Stream>,
    method: &str,
    progress: &mut dyn FnMut(&Value),
) -> Result<Response> {
    let lost = |e: std::io::Error| Error::no_instance(format!("lost the vidcut GUI: {e}"));
    let max = super::server::Limits::default().line;
    loop {
        let buf = match super::read_capped_line(&mut reader, max) {
            Ok(None) => {
                return Err(Error::no_instance(
                    "the vidcut GUI closed the connection without answering",
                ));
            }
            Ok(Some(buf)) => buf,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return Err(Error::internal(format!(
                    "bad reply from the vidcut GUI: {e}"
                )));
            }
            Err(e) => return Err(lost(e)),
        };
        let v: Value = serde_json::from_str(&buf)
            .map_err(|e| Error::internal(format!("bad reply from the vidcut GUI: {e}")))?;
        if let Some(e) = v.get("error") {
            return Err(super::error_from_json(e));
        }
        if v.get("id").is_none() || v["id"].is_null() {
            if v["method"] == "progress" {
                progress(&v["params"]);
            }
            continue;
        }
        return vidcut_json::response_from_ipc_json(method, v["result"].clone())
            .map_err(|e| Error::internal(format!("bad reply from the vidcut GUI: {e}")));
    }
}
