use std::path::PathBuf;
use std::sync::Arc;

use vidcut_bridge::{Engine, Start, Started};

use super::draw::Viewer;
use super::{Config, Origin, start};
use crate::ipc;

pub fn for_window(project: Option<PathBuf>) -> Start {
    let bridge_prefs = crate::system::SharedPrefs::default();
    let caches = Arc::new(crate::caches::EngineCaches::default());
    let live_plugins = vidcut_render::audio::LivePlugins::default();
    crate::answers::ready_with(bridge_prefs.clone(), caches.clone(), live_plugins.clone());
    Box::new(move |card, wake, renderer| {
        let viewer = Viewer::start(card, wake.clone(), caches.render.clone());
        let socket = ipc::registry::socket_path(std::process::id());
        let create = project.as_ref().is_some_and(|p| !p.exists());
        let (engine, session) = start(Config {
            project,
            create,
            viewer: Some(viewer.handle()),
            preview_error: None,
            renderer,
            notify: wake,
            socket: Some(socket.clone()),
            registers_dir: None,
            bridge_prefs: Some(bridge_prefs),
            caches: Some(caches),
            live_plugins: Some(live_plugins),
        });
        let asked = engine.clone();
        let served = ipc::server::start(
            &socket,
            Arc::new(move |envelope, project, progress| {
                asked.call(envelope, Origin::Ipc, project, progress)
            }),
        );
        if let Err(e) = served {
            vidcut_log::warn!(
                "live control is off: can't listen on {}: {e}",
                socket.display()
            );
        }
        engine.attach_session(session);
        Started {
            engine: Arc::new(engine),
            viewer: Arc::new(viewer),
        }
    })
}
