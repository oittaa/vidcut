use crate::model::{Clip, ClipId, MotionPath, Project, SheetId, Tracker};
use crate::motion;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathOption {
    pub clip: ClipId,
    pub clip_name: String,
    pub node: String,
    pub pattern: u32,
    pub pattern_name: String,
    pub has_path: bool,
}

pub fn takes(c: &Clip) -> bool {
    c.video && !c.is_block()
}

pub fn trackers(c: &Clip) -> impl Iterator<Item = (&str, &Tracker)> {
    let comp = c.picture.iter().flat_map(|x| x.composition.iter());
    let nodes = comp.flat_map(|k| &k.nodes);
    nodes.filter_map(|n| Some((n.name.as_str(), n.tool.tracker()?)))
}

pub fn available_paths(p: &Project, sheet_id: &SheetId) -> Vec<PathOption> {
    let mut out = Vec::new();
    for track in p.tracks(sheet_id) {
        for c in &track.clips {
            for (node, t) in trackers(&c) {
                for (i, pat) in t.patterns.iter().enumerate() {
                    out.push(PathOption {
                        clip: c.id,
                        clip_name: p.clip_name(&c).unwrap_or_else(|| c.id.to_string()),
                        node: node.to_string(),
                        pattern: i as u32 + 1,
                        pattern_name: pat.name.clone(),
                        has_path: pat.path.is_some(),
                    });
                }
            }
        }
    }
    out
}

fn paths(c: &Clip) -> impl Iterator<Item = &MotionPath> {
    let patterns = trackers(c).flat_map(|(_, t)| &t.patterns);
    patterns.filter_map(|x| x.path.as_ref())
}

pub fn violation(c: &Clip) -> Option<String> {
    if paths(c).next().is_some() && !takes(c) {
        return Some(format!(
            "{}: motion paths on a clip with no source picture",
            c.id
        ));
    }
    let why = paths(c)
        .find_map(|m| motion::samples_problem(&m.samples).or_else(|| motion::parts_problem(m)));
    why.map(|why| format!("{}: {why}", c.id))
}
