use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::model::{AudioPlugin, PluginFormat, Project};
use crate::plugins::PluginCatalog;
use crate::request::AudioPluginSet;

use super::locate;

pub const CLIP_PLUGINS_MOST: usize = 16;

pub fn resolve(
    catalog: &PluginCatalog,
    query: &str,
    format: Option<PluginFormat>,
    name: Option<&str>,
) -> Result<AudioPlugin> {
    let query = query.trim();
    if query.is_empty() {
        return Err(Error::usage("plugin id or name is empty"));
    }
    if let Some(info) = catalog.find_by_query(query, format) {
        return Ok(AudioPlugin::new(
            info.format,
            info.id.clone(),
            info.name.clone(),
        ));
    }
    if let Some(fmt) = format {
        let label = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(query);
        let p = AudioPlugin::new(fmt, query, label);
        if let Some(why) = crate::plugins::problem(&p) {
            return Err(Error::invalid(why));
        }
        return Ok(p);
    }
    Err(Error::not_found(format!("no audio plugin {query}")))
}

pub fn patch(p: &mut AudioPlugin, change: &AudioPluginSet) -> Result<()> {
    if let Some(on) = change.on {
        p.on = on;
    }
    if let Some(name) = &change.name {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            p.name = trimmed.to_string();
        }
    }
    if change.reset {
        p.params.clear();
        p.state = None;
    }
    for (&k, &v) in &change.params {
        if !v.is_finite() {
            return Err(Error::invalid(format!(
                "plugin parameter {k} is not finite"
            )));
        }
        p.params.insert(k, v);
    }
    if let Some(state) = &change.state {
        if state.is_empty() {
            p.state = None;
        } else {
            p.state = Some(state.clone());
        }
    }
    if let Some(why) = crate::plugins::problem(p) {
        return Err(Error::invalid(why));
    }
    Ok(())
}

pub fn add(
    p: &mut Project,
    ids: &[String],
    plugin: &AudioPlugin,
    at: Option<usize>,
) -> Result<Value> {
    if let Some(why) = crate::plugins::problem(plugin) {
        return Err(Error::invalid(why));
    }
    let mut out = Vec::new();
    for id in ids {
        let (ti, ci) = locate(p, id)?;
        let Some(audio) = p.tracks[ti].clips[ci].audio.as_mut() else {
            return Err(Error::invalid(format!("{id} has no sound")));
        };
        if audio.plugins.len() >= CLIP_PLUGINS_MOST {
            return Err(Error::invalid(format!(
                "{id} has {CLIP_PLUGINS_MOST} audio plugins, the most a clip takes"
            )));
        }
        let k = match at {
            None => audio.plugins.len(),
            Some(n) if n <= audio.plugins.len() => n,
            Some(n) => {
                return Err(Error::invalid(format!(
                    "an audio plugin of {id} takes a place from 0 to {}, not {n}",
                    audio.plugins.len()
                )));
            }
        };
        audio.plugins.insert(k, plugin.clone());
        out.push(json!({ "clip": id, "plugin": k }));
    }
    Ok(json!(out))
}

fn plugins_of<'a>(p: &'a mut Project, id: &str, n: usize) -> Result<&'a mut Vec<AudioPlugin>> {
    let (ti, ci) = locate(p, id)?;
    let Some(audio) = p.tracks[ti].clips[ci].audio.as_mut() else {
        return Err(Error::invalid(format!("{id} has no sound")));
    };
    if n >= audio.plugins.len() {
        return Err(Error::not_found(format!(
            "{id} has no audio plugin {n}; a clip's audio plugins count from 0"
        )));
    }
    Ok(&mut audio.plugins)
}

pub fn set(p: &mut Project, id: &str, n: usize, change: &AudioPluginSet) -> Result<()> {
    let plugins = plugins_of(p, id, n)?;
    patch(&mut plugins[n], change)
}

pub fn reset(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let plugins = plugins_of(p, id, n)?;
    plugins[n].params.clear();
    plugins[n].state = None;
    Ok(())
}

pub fn remove(p: &mut Project, id: &str, n: usize) -> Result<()> {
    let plugins = plugins_of(p, id, n)?;
    plugins.remove(n);
    Ok(())
}

pub fn shift(p: &mut Project, id: &str, n: usize, to: usize) -> Result<()> {
    let plugins = plugins_of(p, id, n)?;
    if to >= plugins.len() {
        return Err(Error::invalid(format!(
            "{id} has {} audio plugin(s); place counts from 0",
            plugins.len()
        )));
    }
    let item = plugins.remove(n);
    plugins.insert(to, item);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use super::*;
    use crate::model::{Insert, InsertEffect, Track, TrackKind};
    use crate::ops::inserts::{self, InsertChange};
    use crate::otio;
    use crate::plugins::{PluginCatalog, PluginInfo};
    use crate::render::{self, AudioPiece};
    use crate::test_support::Fixture;

    fn audio_fixture() -> (Project, String) {
        let mut f = Fixture::new(&[(4.0, true)]);
        let _ = f.append("m1", 0, 48);
        let p = f.editor.project().clone();
        let id = p.track("A1").unwrap().clips[0].id.clone();
        (p, id)
    }

    fn sample_catalog() -> PluginCatalog {
        PluginCatalog {
            plugins: vec![
                PluginInfo {
                    format: PluginFormat::Vst3,
                    id: "3F17183B7D8B56ABA078B160CEDAD317".into(),
                    name: "LoudMax".into(),
                    vendor: "Thomas Mundt".into(),
                    category: "Dynamics".into(),
                    version: "1.45".into(),
                    path: PathBuf::from("/vst3/LoudMax.vst3"),
                    has_editor: true,
                    parameters: Vec::new(),
                },
                PluginInfo {
                    format: PluginFormat::Clap,
                    id: "org.example.eq".into(),
                    name: "Clean EQ".into(),
                    vendor: "Example".into(),
                    category: "EQ".into(),
                    version: "1.0".into(),
                    path: PathBuf::from("/clap/clean.clap"),
                    has_editor: false,
                    parameters: Vec::new(),
                },
            ],
            ..PluginCatalog::default()
        }
    }

    #[test]
    fn clip_plugin_add_set_move_reset_remove_and_plan() {
        let (mut p, cid) = audio_fixture();
        let cat = sample_catalog();
        let lim = resolve(&cat, "LoudMax", None, None).unwrap();
        let eq = resolve(&cat, "org.example.eq", None, None).unwrap();
        assert_eq!(
            add(&mut p, std::slice::from_ref(&cid), &lim, None).unwrap(),
            json!([{"clip": cid, "plugin": 0}])
        );
        assert_eq!(
            add(&mut p, std::slice::from_ref(&cid), &eq, None).unwrap(),
            json!([{"clip": cid, "plugin": 1}])
        );
        set(
            &mut p,
            &cid,
            0,
            &AudioPluginSet {
                params: BTreeMap::from([(0, 0.75)]),
                state: Some("AQID".into()),
                ..AudioPluginSet::default()
            },
        )
        .unwrap();
        shift(&mut p, &cid, 1, 0).unwrap();
        set(
            &mut p,
            &cid,
            0,
            &AudioPluginSet {
                on: Some(false),
                ..AudioPluginSet::default()
            },
        )
        .unwrap();
        let plan = render::flatten(&p, 0, 48).unwrap();
        let AudioPiece::Source { plugins, .. } = &plan.audio[0][0] else {
            panic!("expected audio source piece");
        };
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].name, "LoudMax");
        assert_eq!(plugins[0].params.get(&0), Some(&0.75));
        reset(&mut p, &cid, 1).unwrap();
        assert!(
            p.clip(&cid).unwrap().audio.as_ref().unwrap().plugins[1]
                .params
                .is_empty()
        );
        remove(&mut p, &cid, 0).unwrap();
        assert_eq!(
            p.clip(&cid).unwrap().audio.as_ref().unwrap().plugins.len(),
            1
        );
    }

    #[test]
    fn insert_plugin_ops_and_otio_round_trip() {
        let (mut p, cid) = audio_fixture();
        let cat = sample_catalog();
        let lim = resolve(&cat, "LoudMax", None, None).unwrap();
        add(&mut p, std::slice::from_ref(&cid), &lim, None).unwrap();
        inserts::add_plugin(&mut p, "A1", lim, None).unwrap();
        inserts::set(
            &mut p,
            "A1",
            1,
            &InsertChange {
                plugin: Some(AudioPluginSet {
                    params: BTreeMap::from([(0, 0.5)]),
                    ..Default::default()
                }),
                ..InsertChange::default()
            },
            &cat,
        )
        .unwrap();
        p.tracks.push(Track::new("A2", TrackKind::Audio));
        inserts::moved(&mut p, "A1", 1, (Some("A2"), None), true).unwrap();
        assert_eq!(p.track("A2").unwrap().inserts.len(), 1);
        assert!(matches!(
            p.track("A2").unwrap().inserts[0],
            Insert::Plugin(ref x) if x.params.get(&0) == Some(&0.5)
        ));
        inserts::set(
            &mut p,
            "A2",
            1,
            &InsertChange {
                effect: Some(InsertEffect::Reverb),
                ..InsertChange::default()
            },
            &cat,
        )
        .unwrap();
        assert!(matches!(
            p.track("A2").unwrap().inserts[0],
            Insert::Reverb(_)
        ));
        assert!(otio::unheard_audio_plugins(&p, None).is_some());
        assert!(otio::unheard_track_inserts(&p, None).is_some());
        let doc = otio::export(&p, "test", None, otio::Locations::Absolute).unwrap();
        let imported = otio::import(&doc, None).unwrap();
        let audio_clip = imported.clips.iter().find(|c| c.audio).unwrap();
        assert_eq!(audio_clip.audio_plugins.len(), 1);
        assert_eq!(audio_clip.audio_plugins[0].name, "LoudMax");
        let a1 = imported.tracks.iter().find(|t| t.id == "A1").unwrap();
        assert_eq!(a1.inserts.len(), 1);
        assert!(matches!(
            a1.inserts[0],
            Insert::Plugin(ref x) if x.params.get(&0) == Some(&0.5)
        ));
        let req = crate::request::Request::from_parts(
            "plugins.set",
            Some(json!({ "clip": cid, "plugin": 0, "params": { "0": 0.75 }, "on": true })),
        )
        .unwrap();
        assert!(matches!(
            req,
            crate::request::Request::PluginsSet { change, .. }
                if change.params.get(&0) == Some(&0.75)
        ));
    }
}
