use std::sync::Arc;

use crate::editor::{Chain, Editor};
use vidcut_base::error::Result;
use vidcut_base::lru::Lru;
use vidcut_project::model::Project;

const KEPT: usize = 32;

#[derive(Debug, Default)]
pub struct Past {
    key: Option<(u64, usize, usize)>,
    states: Lru<usize, Arc<Project>, KEPT>,
    chain: Option<(u64, Arc<Chain>)>,
    applied: usize,
}

impl Past {
    fn fresh(&mut self, editor: &Editor) -> usize {
        let (u, r) = editor.history_counts();
        let key = (editor.project().rev, u, r);
        if self.key != Some(key) {
            self.states = Lru::new();
            self.chain = None;
            self.key = Some(key);
        }
        u
    }

    pub fn version_at(&mut self, editor: &Editor, id: u64, k: usize) -> Result<Arc<Project>> {
        self.fresh(editor);
        let chain = match &self.chain {
            Some((held, c)) if *held == id => c.clone(),
            _ => {
                let c = Arc::new(editor.chain(id)?);
                self.chain = Some((id, c.clone()));
                c
            }
        };
        let start = self.project_at(editor, chain[0].0)?;
        let mut project = (*start).clone();
        crate::editor::climb(&chain, &mut project, k + 1, &mut Vec::new())?;
        Ok(Arc::new(project))
    }

    pub fn project_at(&mut self, editor: &Editor, step: usize) -> Result<Arc<Project>> {
        let u = self.fresh(editor);
        if let Some(project) = self.states.get(&step) {
            return Ok(project.clone());
        }
        let (from, start) = self
            .states
            .iter()
            .map(|(s, p)| (*s, p.as_ref()))
            .chain(std::iter::once((u, editor.project())))
            .min_by_key(|(s, _)| s.abs_diff(step))
            .map(|(s, p)| (s, p.clone()))
            .expect("the current project is always there");
        let project = Arc::new(editor.project_between(start, from, step)?);
        self.applied += from.abs_diff(step);
        self.states.insert(step, project.clone());
        Ok(project)
    }

    #[doc(hidden)]
    pub fn applied(&self) -> usize {
        self.applied
    }
}
