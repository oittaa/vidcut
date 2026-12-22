use std::collections::HashMap;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use vidcut_base::{Error, Result};
use vidcut_commands::{Client, ClientKind, ProgressReport, Request};
use vidcut_json::McpMessage;
use vidcut_project::Project;
use vidcut_project::model::Settings;
use vidcut_storage::store::Store;

use crate::ipc::{self, RouteOptions};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const HIDDEN: &[&str] = &["schema"];

const PICTURES: &[&str] = &[
    "frame.render",
    "frame.scope",
    "gui.screenshot",
    "storyboard.render",
];

const INSTRUCTIONS: &str = "vidcut edits a video timeline: its media, a magnetic Track 1, B-roll \
tracks above it and audio tracks below; these tools are the same requests the vidcut CLI and GUI make. Choose the project with use_project \
(create: true makes a new one). Times are strings with a unit: \"450f\" (frames), \"15s\", \"1m30s\", \
\"00:01:00:00\"; a bare number is a frame. Ranges: \"10s..20s\" or \"1m..+5s\". Clips: their id \
(\"c17\") or \"V1@1m\" (the clip on V1 at 1 minute). Each change is one undo step (history_undo), \
under your name in the person's History window; history_get lists the steps with who made them, \
and history_go goes back to any of them. Changes take dry_run: true to preview. Look at your edit with frame_render or storyboard_render, \
which return images. If a vidcut GUI has the project open, calls run inside it and the person at it \
sees each edit; viewer_*, player_*, selection_*, gui_*, jobs_* and pool_set need that GUI.";

#[derive(Clone)]
struct Out(Arc<Mutex<std::io::Stdout>>);

impl Out {
    fn send(&self, message: &str) {
        let mut out = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = writeln!(out, "{message}");
        let _ = out.flush();
    }

    fn result(&self, id: &str, result_json: &str) {
        self.send(&vidcut_json::mcp_result_line(id, result_json));
    }

    fn error(&self, id: &str, code: i64, message: &str) {
        self.send(&vidcut_json::mcp_error_line(id, code, message));
    }
}

pub fn serve(project: Option<PathBuf>, options: RouteOptions) -> Result<()> {
    let tools = vidcut_json::build_mcp_tools(HIDDEN)?;
    let out = Out(Arc::new(Mutex::new(std::io::stdout())));
    let state = Arc::new(State {
        project: Mutex::new(project.map(absolute)),
        options,
        running: Mutex::new(HashMap::new()),
        methods: tools.methods,
        client: Mutex::new(None),
    });
    let mut calls = Vec::new();
    let max = ipc::server::Limits::default().line;
    let mut input = std::io::stdin().lock();
    loop {
        let line = match ipc::read_capped_line(&mut input, max) {
            Ok(None) => break,
            Ok(Some(line)) => line,
            Err(e) => {
                out.error("null", -32700, &format!("parse error: {e}"));
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let message = match vidcut_json::parse_mcp_line(&line) {
            Ok(m) => m,
            Err(e) => {
                out.error("null", -32700, &format!("parse error: {}", e.message));
                continue;
            }
        };
        match message {
            McpMessage::NotificationCancelled { request_id } => {
                if let Some(flag) = state.lock_running().get(&request_id) {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            McpMessage::Ignored => {}
            McpMessage::Initialize {
                id,
                client_name,
                asked_version,
            } => {
                *state.client.lock().unwrap_or_else(PoisonError::into_inner) = client_name;
                let version = VERSIONS
                    .iter()
                    .find(|v| **v == asked_version)
                    .unwrap_or(&VERSIONS[0]);
                let result = vidcut_json::mcp_initialize_result(
                    version,
                    vidcut_engine::system::build(),
                    INSTRUCTIONS,
                );
                out.result(&id, &result);
            }
            McpMessage::Ping { id } => out.result(&id, "{}"),
            McpMessage::ToolsList { id } => out.result(&id, &tools.listed_json),
            McpMessage::ToolsCall {
                id,
                name,
                args_json,
                progress_token,
            } => {
                let (out, state) = (out.clone(), state.clone());
                let cancel = Arc::new(AtomicBool::new(false));
                state.lock_running().insert(id.clone(), cancel.clone());
                let call = vidcut_system::threads::spawn(
                    "vidcut-mcp-call",
                    vidcut_system::threads::Work::Interactive,
                    move || {
                        let call = || {
                            state.call(&name, &args_json, progress_token.as_deref(), &cancel, &out)
                        };
                        let result = catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
                            vidcut_json::mcp_call_failure(&Error::internal(
                                "the call crashed (a vidcut bug)",
                            ))
                        });
                        state.lock_running().remove(&id);
                        if !cancel.load(Ordering::Relaxed) {
                            out.result(&id, &result);
                        }
                    },
                );
                calls.push(call.expect("starting a thread"));
                calls.retain(|c| !c.is_finished());
            }
            McpMessage::Unknown { id, method } => {
                out.error(&id, -32601, &format!("method not found: {method}"))
            }
        }
    }
    for c in calls {
        let _ = c.join();
    }
    Ok(())
}

struct State {
    project: Mutex<Option<PathBuf>>,
    options: RouteOptions,
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
    methods: HashMap<String, String>,
    client: Mutex<Option<String>>,
}

impl State {
    fn lock_running(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<AtomicBool>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn project(&self) -> Option<PathBuf> {
        self.project
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn call(
        &self,
        name: &str,
        args_json: &str,
        token: Option<&str>,
        cancel: &Arc<AtomicBool>,
        out: &Out,
    ) -> String {
        if name == "use_project" {
            return match self.use_project(args_json) {
                Ok(v) => v,
                Err(e) => vidcut_json::mcp_call_failure(&e),
            };
        }
        let Some(method) = self.methods.get(name) else {
            return vidcut_json::mcp_call_failure(&Error::not_found(format!("no tool {name:?}")));
        };
        let mut last = Instant::now() - Duration::from_secs(1);
        let mut progress = |r: &ProgressReport| {
            let Some(token) = token else {
                return;
            };
            if last.elapsed() < Duration::from_millis(250) && r.frames != r.total {
                return;
            }
            last = Instant::now();
            out.send(&vidcut_json::mcp_progress_line(token, r));
        };
        let mut envelope = match vidcut_json::envelope_from_mcp_call(method, args_json) {
            Ok(e) => e,
            Err(e) => return vidcut_json::mcp_call_failure(&e),
        };
        absolute_paths(&mut envelope.request);
        envelope.client = Some(Client::new(
            ClientKind::Mcp,
            self.client
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        ));
        let project = self.project();
        match ipc::run(
            project.as_deref(),
            &self.options,
            envelope,
            cancel,
            &mut progress,
        ) {
            Ok(r) => vidcut_json::mcp_call_success(&r, PICTURES.contains(&method.as_str()), base64),
            Err(e) => vidcut_json::mcp_call_failure(&e),
        }
    }

    fn use_project(&self, args_json: &str) -> Result<String> {
        let args = vidcut_json::parse_use_project_args(args_json)?;
        let path = absolute(PathBuf::from(args.path));
        if args.create {
            let sides = |size: &str| {
                size.split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .ok_or_else(|| Error::usage(format!("size {size:?}: expected WIDTHxHEIGHT")))
            };
            let size = args.size.as_deref().map(sides).transpose()?;
            let settings = Settings::with_format(args.fps.as_deref(), size)?;
            Store::create(&path, &Project::new(settings))?;
        } else {
            if !path.exists() {
                return Err(Error::not_found(format!(
                    "no project file {}",
                    path.display()
                )));
            }
            let want = vidcut_system::dirs::canonical(&path).ok();
            let live_gui = !self.options.headless
                && want.is_some()
                && ipc::registry::list()
                    .iter()
                    .any(|i| i.project.is_some() && i.project.as_deref() == want.as_deref());
            if !live_gui && self.options.instance.is_none() {
                if vidcut_storage::is_window_owned(&path) {
                    let msg = if self.options.headless {
                        format!(
                            "{} is open in a vidcut window; run without --headless to send commands to it",
                            path.display()
                        )
                    } else {
                        format!("{} is open in a vidcut window", path.display())
                    };
                    return Err(Error::conflict(msg));
                }
                Store::open(&path)?.rev()?;
            }
        }
        *self.project.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.clone());
        Ok(vidcut_json::mcp_use_project_success(&path, args.create))
    }
}

fn absolute_paths(request: &mut Request) {
    for p in request.paths_mut() {
        *p = absolute(std::mem::take(p));
    }
}

fn absolute(p: PathBuf) -> PathBuf {
    std::path::absolute(&p).unwrap_or(p)
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn mcp_tools_cover_every_schema_method_without_editor_names() {
        use std::collections::HashSet;
        use vidcut_json::{method_names, protocol_schema};

        let listed = vidcut_json::build_mcp_tools(HIDDEN).expect("mcp tools");
        let mut names = HashSet::new();
        let mut methods = HashSet::new();
        let forbidden = concat!("Re", "solve");
        assert!(!INSTRUCTIONS.contains(forbidden));
        let doc: serde_json::Value = serde_json::from_str(&listed.listed_json).expect("tools json");
        for tool in doc["tools"].as_array().expect("tools") {
            let name = tool["name"].as_str().expect("tool name");
            assert!(names.insert(name.to_string()), "duplicate tool {name}");
            let desc = tool["description"].as_str().unwrap_or_default();
            assert!(
                !desc.contains(forbidden),
                "tool {name} mentions forbidden name"
            );
        }
        for m in listed.methods.values() {
            methods.insert(m.clone());
        }
        assert!(names.contains("use_project"));
        for variant in protocol_schema()["oneOf"].as_array().expect("oneOf") {
            for method in method_names(variant) {
                if HIDDEN.contains(&method) {
                    assert!(!methods.contains(method), "hidden method exposed: {method}");
                } else {
                    assert!(
                        methods.contains(method),
                        "schema method missing from MCP: {method}"
                    );
                }
            }
        }
    }
}
