use std::path::Path;
use std::sync::Arc;

use tract_onnx::prelude::*;

use crate::error::{Error, Result};
use crate::models::{self, Need};

pub use vidcut_project::catalog::VITTRACK_ONNX as FILE;

pub(crate) const TEMPLATE: usize = 128;
pub(crate) const SEARCH: usize = 256;
pub(crate) const GRID: usize = 16;

pub fn needed(dir: &Path) -> Vec<Need> {
    models::needs(dir, &FILE)
}

pub fn get_ready(dir: &Path, download: bool) -> Result<()> {
    models::ready(dir, &FILE, download)
}

pub fn inspect(dir: &Path, download: bool) -> Result<()> {
    get_ready(dir, download)?;
    models::verify(dir, &[FILE])?;
    Model::load(&dir.join(FILE.name)).map(drop)
}

pub(crate) struct Model {
    plan: Arc<TypedRunnableModel>,
    search_first: bool,
    outputs: [usize; 3],
}

impl Model {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let bad = |what: String| Error::Invalid(format!("{}: {what}", path.display()));
        let onnx = tract_onnx::onnx()
            .with_ignore_output_shapes(true)
            .with_ignore_value_info(true);
        let proto = onnx
            .proto_model_for_path(path)
            .map_err(|e| bad(e.to_string()))?;
        let graph = proto.graph.iter();
        let names: Vec<&str> = graph
            .flat_map(|g| g.output.iter().map(|o| o.name.as_str()))
            .collect();
        let at = |name: &str| {
            let found = names.iter().position(|n| *n == name);
            found.ok_or_else(|| bad(format!("it has no output {name}")))
        };
        let outputs = [at("output1")?, at("output2")?, at("output3")?];
        let mut model = onnx
            .model_for_proto_model(&proto)
            .map_err(|e| bad(e.to_string()))?;
        let inputs: Vec<String> = model
            .input_outlets()
            .map_err(|e| bad(e.to_string()))?
            .iter()
            .map(|o| model.node(o.node).name.clone())
            .collect();
        let place = |name: &str| {
            let found = inputs.iter().position(|n| n == name);
            found.ok_or_else(|| bad(format!("it has no input {name}")))
        };
        let (template, search) = (place("template")?, place("search")?);
        for (input, side) in [(template, TEMPLATE), (search, SEARCH)] {
            model
                .set_input_fact(input, f32::fact([1, 3, side, side]).into())
                .map_err(|e| bad(e.to_string()))?;
        }
        let plan = model
            .into_optimized()
            .and_then(|m| m.into_runnable())
            .map_err(|e| bad(e.to_string()))?;
        Ok(Self {
            plan,
            search_first: search < template,
            outputs,
        })
    }

    pub(crate) fn look(&self, template: &[f32], search: &[f32]) -> Result<[Vec<f32>; 3]> {
        let failed = |e: TractError| Error::Invalid(format!("tracking: {e}"));
        let template = Tensor::from_shape(&[1, 3, TEMPLATE, TEMPLATE], template).map_err(failed)?;
        let search = Tensor::from_shape(&[1, 3, SEARCH, SEARCH], search).map_err(failed)?;
        let inputs = if self.search_first {
            tvec!(search.into(), template.into())
        } else {
            tvec!(template.into(), search.into())
        };
        let out = self.plan.run(inputs).map_err(failed)?;
        let flat = |i: usize, len: usize| {
            let view = out[self.outputs[i]]
                .to_plain_array_view::<f32>()
                .map_err(failed)?;
            let values = view.as_slice().filter(|s| s.len() == len);
            let values = values.map(<[f32]>::to_vec);
            values.ok_or_else(|| Error::Invalid("tracking: an unexpected output".into()))
        };
        let cells = GRID * GRID;
        Ok([flat(0, cells)?, flat(1, 2 * cells)?, flat(2, 2 * cells)?])
    }
}
