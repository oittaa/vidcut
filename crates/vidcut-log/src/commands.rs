use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

pub const COMMANDS_KEPT: usize = 500;

#[derive(Debug, Clone)]
pub struct Command {
    pub name: String,
    pub origin: String,
    pub summary: String,
    pub error: Option<String>,
    pub rev: u64,
    pub changed: bool,
    pub took: Duration,
}

#[derive(Debug, Clone)]
pub struct Kept {
    pub seq: u64,
    pub time: SystemTime,
    pub command: Command,
}

struct Commands {
    seq: u64,
    kept: VecDeque<Kept>,
}

static COMMANDS: Mutex<Commands> = Mutex::new(Commands {
    seq: 0,
    kept: VecDeque::new(),
});

#[doc(hidden)]
pub fn keep(command: Command) {
    let mut all = COMMANDS.lock().unwrap_or_else(PoisonError::into_inner);
    all.seq += 1;
    let seq = all.seq;
    all.kept.push_back(Kept {
        seq,
        time: SystemTime::now(),
        command,
    });
    while all.kept.len() > COMMANDS_KEPT {
        all.kept.pop_front();
    }
}

pub fn commands_after(seq: u64) -> Vec<Kept> {
    let all = COMMANDS.lock().unwrap_or_else(PoisonError::into_inner);
    all.kept.iter().filter(|k| k.seq > seq).cloned().collect()
}

#[macro_export]
macro_rules! command {
    ($command:expr) => {{
        let command: $crate::Command = $command;
        $crate::info!(
            command = %command.name,
            origin = %command.origin,
            error = command.error.as_deref(),
            rev = command.rev,
            changed = command.changed,
            nanos = command.took.as_nanos(),
            "{}",
            command.summary
        );
        $crate::keep(command);
    }};
    (quiet: $command:expr) => {{
        let command: $crate::Command = $command;
        $crate::debug!(
            command = %command.name,
            origin = %command.origin,
            error = command.error.as_deref(),
            nanos = command.took.as_nanos(),
            "{}",
            command.summary
        );
    }};
}
