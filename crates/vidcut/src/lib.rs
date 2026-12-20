#![recursion_limit = "256"]

pub mod cli;
pub mod mcp;
pub mod output;

use std::path::PathBuf;

use vidcut_base::Result;
use vidcut_engine::system::{self, Program};

#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub fn ready() {
    vidcut_engine::ready();
    system::run_by(Program {
        build: env!("VIDCUT_BUILD"),
        command_line: cli::command_line,
    });
}

pub fn window(project: Option<PathBuf>, wrap: vidcut_window::Wrap) -> Result<()> {
    vidcut_window::run(vidcut_engine::live::for_window(project), wrap)
}
