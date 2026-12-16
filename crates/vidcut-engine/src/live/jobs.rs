use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub(crate) struct ExportControl {
    pub(crate) render: Arc<vidcut_media::control::RenderControl>,
    pub(crate) latest_project: Arc<Mutex<Option<vidcut_project::Project>>>,
    pub(crate) project_path: PathBuf,
    pub(crate) timeline: Option<vidcut_project::model::TimelineId>,
}

pub(crate) struct JobControl {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) export: Option<ExportControl>,
}

impl JobControl {
    pub(crate) fn simple(cancel: Arc<AtomicBool>) -> Self {
        Self {
            cancel,
            export: None,
        }
    }

    pub(crate) fn cancel(&self) {
        if let Some(e) = &self.export {
            e.render.cancel();
        } else {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Turns {
    current: Option<String>,
    waiting: Vec<(String, bool)>,
}

impl Turns {
    pub(crate) fn ask(&mut self, id: &str, export: bool) -> bool {
        if self.current.is_none() {
            self.current = Some(id.to_string());
            return true;
        }
        let at = match export {
            true => self.waiting.iter().position(|(_, e)| !e),
            false => None,
        };
        let at = at.unwrap_or(self.waiting.len());
        self.waiting.insert(at, (id.to_string(), export));
        false
    }

    pub(crate) fn ended(&mut self, id: &str) -> Option<String> {
        self.waiting.retain(|(w, _)| w != id);
        if self.current.as_deref() != Some(id) {
            return None;
        }
        self.current = (!self.waiting.is_empty()).then(|| self.waiting.remove(0).0);
        self.current.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_export_waits_for_the_first() {
        let mut t = Turns::default();
        assert_eq!((t.ask("j1", true), t.ask("j2", true)), (true, false));
        assert_eq!(t.ended("j1").as_deref(), Some("j2"));
    }

    #[test]
    fn an_export_goes_before_a_waiting_proxy() {
        let mut t = Turns::default();
        t.ask("j1", false);
        t.ask("j2", false);
        t.ask("j3", true);
        assert_eq!(t.ended("j1").as_deref(), Some("j3"));
    }

    #[test]
    fn a_job_cancelled_while_waiting_never_gets_a_turn() {
        let mut t = Turns::default();
        t.ask("j1", true);
        t.ask("j2", true);
        t.ask("j3", true);
        t.ended("j2");
        assert_eq!(t.ended("j1").as_deref(), Some("j3"));
    }
}
