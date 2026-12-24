#![recursion_limit = "256"]

pub mod cli;
pub mod ipc;
pub mod mcp;
pub mod output;

use std::path::PathBuf;

use vidcut_base::Result;
use vidcut_engine::system::{self, Program};

#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub fn ready() {
    vidcut_engine::ready();
    vidcut_engine::link::install(ipc::link());
    system::run_by(Program {
        build: env!("VIDCUT_BUILD"),
        command_line: cli::command_line,
        rpc_command: cli::rpc_command,
    });
}

pub fn window(project: Option<PathBuf>, wrap: vidcut_window::Wrap) -> Result<()> {
    vidcut_system::own_code::load();
    let ran = vidcut_window::run(vidcut_engine::live::for_window(project), wrap);
    vidcut_system::threads::ending("the closing threads");
    vidcut_system::threads::join_closing();
    vidcut_system::threads::ending("the process's exit");
    if ran.is_ok() {
        vidcut_system::threads::exit_now(0);
    }
    ran
}
