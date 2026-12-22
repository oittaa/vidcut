use vidcut_base::Result;
use vidcut_edit::Editor;
use vidcut_storage::{Commit, Loaded, Store};

pub fn editor_from_loaded(loaded: Loaded, opened: Option<u64>) -> Editor {
    let mut editor = Editor::on_db(loaded.project, loaded.history, &loaded.meta);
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

pub(crate) fn load_project_editor(store: &Store) -> Result<Editor> {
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
            slices: editor.take_writes(),
        };
        Ok((out, Some(commit)))
    })
}
