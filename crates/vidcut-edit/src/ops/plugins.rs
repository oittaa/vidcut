use vidcut_commands::ClipPluginAnswer;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_project::model::{AudioPlugin, ClipId, PluginFormat, Project};
use vidcut_project::plugins::PluginCatalog;
use vidcut_project::sound_sets::AudioPluginSet;

use vidcut_project::lookup::locate;

const CLIP_PLUGINS_MOST: usize = 16;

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
        if let Some(why) = vidcut_project::plugins::problem(&p) {
            return Err(Error::invalid(why));
        }
        return Ok(p);
    }
    Err(Error::not_found(format!("no audio plugin {query}")))
}

pub(crate) fn patch(p: &mut AudioPlugin, change: &AudioPluginSet) -> Result<()> {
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
    if let Some(why) = vidcut_project::plugins::problem(p) {
        return Err(Error::invalid(why));
    }
    Ok(())
}

pub fn add(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    plugin: &AudioPlugin,
    at: Option<usize>,
) -> Result<Vec<ClipPluginAnswer>> {
    if let Some(why) = vidcut_project::plugins::problem(plugin) {
        return Err(Error::invalid(why));
    }
    let mut out = Vec::new();
    for &id in ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        let Some(audio) = p.tracks_mut(sheet_id).content_mut(ti, ci).audio.as_mut() else {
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
        out.push(ClipPluginAnswer {
            clip: id,
            plugin: k,
        });
    }
    Ok(out)
}

fn plugins_of<'a>(
    p: &'a mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    n: usize,
) -> Result<&'a mut Vec<AudioPlugin>> {
    let (ti, ci) = locate(p, sheet_id, id)?;
    let Some(audio) = p.tracks_mut(sheet_id).content_mut(ti, ci).audio.as_mut() else {
        return Err(Error::invalid(format!("{id} has no sound")));
    };
    if n >= audio.plugins.len() {
        return Err(Error::not_found(format!(
            "{id} has no audio plugin {n}; a clip's audio plugins count from 0"
        )));
    }
    Ok(&mut audio.plugins)
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    n: usize,
    change: &AudioPluginSet,
) -> Result<()> {
    let plugins = plugins_of(p, sheet_id, id, n)?;
    patch(&mut plugins[n], change)
}

pub fn reset(p: &mut Project, sheet_id: &SheetId, id: ClipId, n: usize) -> Result<()> {
    let plugins = plugins_of(p, sheet_id, id, n)?;
    plugins[n].params.clear();
    plugins[n].state = None;
    Ok(())
}

pub fn remove(p: &mut Project, sheet_id: &SheetId, id: ClipId, n: usize) -> Result<()> {
    let plugins = plugins_of(p, sheet_id, id, n)?;
    plugins.remove(n);
    Ok(())
}

pub fn shift(p: &mut Project, sheet_id: &SheetId, id: ClipId, n: usize, to: usize) -> Result<()> {
    let plugins = plugins_of(p, sheet_id, id, n)?;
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
    use vidcut_commands::{PictureCommand, Request};

    #[test]
    fn plugins_set_request_deserializes_string_param_keys() {
        let req = vidcut_commands::Request::from_parts(
            "plugins.set",
            Some(serde_json::json!({ "clip": "c1", "plugin": 0, "params": { "0": 0.75 }, "on": true })),
        )
        .unwrap();
        assert!(matches!(
            req,
            Request::Picture(PictureCommand::PluginsSet { change, .. })
                if change.params.get(&0) == Some(&0.75)
        ));
    }
}
