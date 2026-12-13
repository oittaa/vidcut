#![recursion_limit = "256"]

pub mod bridge;
pub mod bundle;
pub mod cli;
pub mod env;
pub mod export;
pub mod gui;
pub mod ipc;
pub mod live;
pub mod look;
pub mod mcp;
mod omarchy;
pub mod output;
pub mod paths;
pub mod preferences;
pub mod queue;
pub mod registers;
pub mod render_caches;
pub mod reset;
pub mod services;
pub mod session;
pub mod storyboard;
pub mod system;
pub mod themes;
pub mod threads;
pub mod thumbcache;
pub mod when;

#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;
