use vidcut_base::Result;
use vidcut_core::{Commit, Loaded, Store};
use vidcut_edit::Editor;

pub fn editor_from_loaded(loaded: Loaded, opened: Option<u64>) -> Editor {
    let mut editor = if loaded.meta.external_dirty
        && let Some(mut last) = loaded.external_prev
    {
        for job in &mut last.queue {
            if let Some(now) = loaded.project.queue.iter().find(|j| j.id == job.id) {
                job.status.clone_from(&now.status);
            }
        }
        vidcut_edit::ops::clip_filter::copy_rendered(&loaded.project, &mut last);
        let mut editor = Editor::on_db(last, loaded.history, &loaded.meta);
        editor.record_external(loaded.project, vidcut_system::time::now_ms());
        editor
    } else {
        Editor::on_db(loaded.project, loaded.history, &loaded.meta)
    };
    if let Some(ms) = opened {
        editor.opened_at(ms);
    }
    editor
}

pub fn load_editor(store: &Store) -> Result<Editor> {
    let loaded = store.load()?;
    vidcut_edit::validate::check_loaded(store.path(), &loaded.project)?;
    Ok(editor_from_loaded(loaded, None))
}

pub fn load_project_editor(store: &Store) -> Result<Editor> {
    let loaded = store.load_project()?;
    vidcut_edit::validate::check_loaded(store.path(), &loaded.project)?;
    Ok(editor_from_loaded(loaded, None))
}

pub fn transact<T>(store: &Store, f: impl FnOnce(&mut Editor) -> Result<T>) -> Result<T> {
    store.transact(|loaded| {
        vidcut_edit::validate::check_loaded(store.path(), &loaded.project)?;
        let mut editor = editor_from_loaded(loaded, None);
        let was = editor.unsaved();
        let out = f(&mut editor)?;
        if editor.unsaved() == was {
            return Ok((out, None));
        }
        let commit = Commit {
            project: editor.project().clone(),
            moves: editor.moved().to_vec(),
            generation: editor.db_generation(),
        };
        Ok((out, Some(commit)))
    })
}
