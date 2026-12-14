use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use vidcut_project::model::PluginFormat;
use vidcut_project::plugins::{PluginParamInfo, decode_base64, encode_base64};

use super::native_ui::NativeEditor;
use super::{au, clap, vst3};
use vidcut_media::error::{Error, Result};

pub(crate) struct Setup {
    pub(crate) rate: f64,
    pub(crate) channels: usize,
    pub(crate) max_block: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Settings {
    pub(crate) state: Option<String>,
    pub(crate) params: Vec<(u32, f64)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Facts {
    pub(crate) params: Vec<PluginParamInfo>,
    pub(crate) latency_samples: u32,
    pub(crate) has_editor: bool,
    pub(crate) restarts: u32,
    pub(crate) refused: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Told {
    pub(crate) restart: bool,
    pub(crate) params: bool,
    pub(crate) values: bool,
    pub(crate) state: bool,
    pub(crate) edits: Vec<(u32, f64)>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Changes {
    pub(crate) edits: Vec<(u32, f64, String)>,
    pub(crate) state: Option<String>,
}

pub(crate) struct Ports {
    pub(crate) inputs: Vec<usize>,
    pub(crate) outputs: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct Planes {
    ports: Vec<usize>,
    pub(crate) data: Vec<Vec<f32>>,
    ptrs: Vec<*mut f32>,
}

impl Planes {
    fn new(ports: Vec<usize>, frames: usize) -> Self {
        let channels = ports.iter().sum();
        Self {
            ports,
            data: vec![vec![0.0; frames]; channels],
            ptrs: vec![std::ptr::null_mut(); channels],
        }
    }

    pub(crate) fn ports(&mut self) -> Vec<(usize, *mut *mut f32)> {
        for (ptr, data) in self.ptrs.iter_mut().zip(&mut self.data) {
            *ptr = data.as_mut_ptr();
        }
        let mut rest = self.ptrs.as_mut_slice();
        self.ports
            .iter()
            .map(|&n| {
                let (port, more) = std::mem::take(&mut rest).split_at_mut(n);
                rest = more;
                (n, port.as_mut_ptr())
            })
            .collect()
    }
}

pub(crate) trait Abi {
    fn ports(&mut self, setup: &Setup, channels: usize) -> Result<Ports>;
    fn activate(&mut self, setup: &Setup) -> Result<()>;
    fn deactivate(&mut self);
    fn clear(&mut self);
    fn latency(&self) -> u32;
    fn params(&self) -> Vec<PluginParamInfo>;
    fn value(&self, id: u32) -> Option<f64>;
    fn text(&self, param: &PluginParamInfo, value: f64) -> String;
    fn write(&mut self, id: u32, value: f64);
    fn deliver(&mut self) {}
    fn state(&self) -> Vec<u8>;
    fn load(&mut self, state: &[u8]);
    fn process(&mut self, ins: &mut Planes, outs: &mut Planes, frames: usize) -> bool;
    fn told(&mut self) -> Told {
        Told::default()
    }
    fn has_editor(&self) -> bool {
        false
    }
    fn open_editor(&self, _title: &str) -> std::result::Result<NativeEditor, String> {
        Err("native editor view is not supported for this format yet".into())
    }
}

struct Watched {
    values: BTreeMap<u32, f64>,
    state: Vec<u8>,
    changes: Changes,
}

pub(crate) struct Instance {
    abi: Box<dyn Abi>,
    setup: Setup,
    ins: Planes,
    outs: Planes,
    facts: Facts,
    facts_new: bool,
    read_only: BTreeSet<u32>,
    written: BTreeMap<u32, f64>,
    heard: Told,
    watched: Option<Watched>,
}

impl Instance {
    pub(crate) fn open(
        format: PluginFormat,
        path: &Path,
        id: &str,
        setup: Setup,
        settings: &Settings,
    ) -> Result<Self> {
        let abi = match format {
            PluginFormat::Vst3 => vst3::open(path, id)?,
            PluginFormat::Clap => clap::open(path, id)?,
            PluginFormat::Au => au::open(id)?,
        };
        let mut me = Self {
            abi,
            setup,
            ins: Planes::default(),
            outs: Planes::default(),
            facts: Facts::default(),
            facts_new: true,
            read_only: BTreeSet::new(),
            written: BTreeMap::new(),
            heard: Told::default(),
            watched: None,
        };
        me.load(settings);
        me.ask_params();
        me.write(settings);
        me.lay_out()?;
        me.start()?;
        me.abi.deliver();
        me.settle()?;
        me.facts.has_editor = me.abi.has_editor();
        me.heard = Told::default();
        Ok(me)
    }

    fn lay_out(&mut self) -> Result<()> {
        let ports = match self.fit(self.setup.channels) {
            Err(why) if self.setup.channels == 1 => self.fit(2).map_err(|_| why)?,
            ports => ports?,
        };
        self.ins = Planes::new(ports.inputs, self.setup.max_block);
        self.outs = Planes::new(ports.outputs, self.setup.max_block);
        Ok(())
    }

    fn fit(&mut self, channels: usize) -> Result<Ports> {
        let ports = self.abi.ports(&self.setup, channels)?;
        let want = self.setup.channels;
        let fits = |main: usize| main == want || (main == 2 && want == 1);
        let (Some(&takes), Some(&gives)) = (ports.inputs.first(), ports.outputs.first()) else {
            return Err(Error::Invalid(
                "the plugin does not take sound in and give it back".into(),
            ));
        };
        if !fits(takes) || !fits(gives) {
            return Err(Error::Invalid(format!(
                "the plugin takes {takes} channel(s) and gives {gives}, the track has {want}"
            )));
        }
        Ok(ports)
    }

    fn start(&mut self) -> Result<()> {
        self.abi.activate(&self.setup)?;
        self.facts.latency_samples = self.abi.latency();
        let told = self.abi.told();
        self.hear(told);
        Ok(())
    }

    fn settle(&mut self) -> Result<()> {
        let mut told = self.abi.told();
        let mut restart = told.restart;
        if !told.edits.is_empty() {
            self.hear(told);
            self.abi.deliver();
            told = self.abi.told();
            restart |= told.restart;
        }
        self.hear(told);
        if restart || self.abi.latency() != self.facts.latency_samples {
            self.abi.deactivate();
            self.lay_out()?;
            self.start()?;
            self.facts.restarts += 1;
            self.facts_new = true;
        }
        Ok(())
    }

    fn hear(&mut self, told: Told) {
        if told.params {
            self.ask_params();
        }
        self.heard.values |= told.values || told.params;
        self.heard.state |= told.state;
        if self.watched.is_some() {
            self.heard.edits.extend(told.edits);
        }
    }

    fn ask_params(&mut self) {
        self.facts.params = self.abi.params();
        self.facts_new = true;
        self.read_only = (self.facts.params.iter())
            .filter(|p| p.read_only)
            .map(|p| p.id)
            .collect();
    }

    fn load(&mut self, settings: &Settings) {
        if let Some(state) = settings.state.as_deref().and_then(decode_base64)
            && !state.is_empty()
        {
            self.abi.load(&state);
            self.written.clear();
        }
    }

    fn write(&mut self, settings: &Settings) {
        for &(id, value) in &settings.params {
            let kept = self.written.get(&id) == Some(&value) && self.abi.value(id) == Some(value);
            if kept || self.read_only.contains(&id) {
                continue;
            }
            self.abi.write(id, value);
            self.written.insert(id, value);
        }
    }

    pub(crate) fn apply(&mut self, settings: &Settings) -> Result<Vec<(u32, f64, String)>> {
        self.settle()?;
        self.collect();
        self.load(settings);
        self.write(settings);
        self.abi.deliver();
        self.settle()?;
        let all = std::mem::take(&mut self.heard).values;
        if let Some(watched) = self.watched.take() {
            self.watch();
            if let Some(now) = self.watched.as_mut() {
                now.changes = watched.changes;
            }
        }
        if all || settings.state.is_some() {
            return Ok(self.values());
        }
        let given: BTreeMap<u32, f64> = settings.params.iter().copied().collect();
        Ok((self.facts.params.iter())
            .filter_map(|p| Some((p, *given.get(&p.id)?)))
            .map(|(p, value)| (p.id, value, self.abi.text(p, value)))
            .collect())
    }

    fn value(&self, param: &PluginParamInfo) -> f64 {
        (self.abi.value(param.id))
            .filter(|v| v.is_finite())
            .unwrap_or(param.default)
    }

    pub(crate) fn values(&self) -> Vec<(u32, f64, String)> {
        (self.facts.params.iter())
            .map(|p| {
                let value = self.value(p);
                (p.id, value, self.abi.text(p, value))
            })
            .collect()
    }

    pub(crate) fn state(&self) -> Vec<u8> {
        self.abi.state()
    }

    pub(crate) fn watch(&mut self) {
        self.heard = Told::default();
        self.watched = Some(Watched {
            values: (self.facts.params.iter())
                .map(|p| (p.id, self.value(p)))
                .collect(),
            state: self.abi.state(),
            changes: Changes::default(),
        });
    }

    fn collect(&mut self) {
        let heard = std::mem::take(&mut self.heard);
        let Some(mut watched) = self.watched.take() else {
            return;
        };
        if heard.values || heard.state || !heard.edits.is_empty() {
            let edits: BTreeMap<u32, f64> = heard.edits.into_iter().collect();
            for p in self.facts.params.iter().filter(|p| !p.read_only) {
                let value = edits.get(&p.id).copied().unwrap_or_else(|| self.value(p));
                if watched.values.insert(p.id, value) != Some(value) {
                    let edit = (p.id, value, self.abi.text(p, value));
                    watched.changes.edits.push(edit);
                }
            }
            let state = self.abi.state();
            if state != watched.state {
                watched.changes.state = Some(encode_base64(&state));
                watched.state = state;
            }
        }
        self.watched = Some(watched);
    }

    pub(crate) fn changes(&mut self) -> Result<Changes> {
        self.settle()?;
        self.collect();
        Ok(match self.watched.as_mut() {
            Some(watched) => std::mem::take(&mut watched.changes),
            None => Changes::default(),
        })
    }

    pub(crate) fn clear(&mut self) -> Result<()> {
        self.abi.clear();
        self.settle()
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32]) -> Result<()> {
        let channels = self.setup.channels;
        let frames = interleaved.len() / channels;
        if frames > self.setup.max_block {
            return Err(Error::Invalid("audio block too long".into()));
        }
        let main = self.ins.ports[0];
        for (p, plane) in self.ins.data.iter_mut().enumerate() {
            let plane = &mut plane[..frames];
            if p < main {
                for (s, frame) in plane.iter_mut().zip(interleaved.chunks_exact(channels)) {
                    *s = frame[p % channels];
                }
            } else {
                plane.fill(0.0);
            }
        }
        for plane in &mut self.outs.data {
            plane[..frames].fill(0.0);
        }
        if self.abi.process(&mut self.ins, &mut self.outs, frames) {
            let main = &self.outs.data[..self.outs.ports[0]];
            let sides = (main.len() / channels) as f32;
            for c in 0..channels {
                for (f, frame) in interleaved.chunks_exact_mut(channels).enumerate() {
                    let sum: f32 = main[c..].iter().step_by(channels).map(|p| p[f]).sum();
                    let s = sum / sides;
                    frame[c] = if s.is_finite() { s } else { 0.0 };
                }
            }
        } else if !self.facts.refused {
            self.facts.refused = true;
            self.facts_new = true;
        }
        self.settle()
    }

    pub(crate) fn facts(&self) -> &Facts {
        &self.facts
    }

    pub(crate) fn new_facts(&mut self) -> Option<&Facts> {
        std::mem::take(&mut self.facts_new).then_some(&self.facts)
    }

    pub(crate) fn open_editor(&mut self, title: &str) -> std::result::Result<NativeEditor, String> {
        self.watch();
        self.abi.open_editor(title)
    }
}
