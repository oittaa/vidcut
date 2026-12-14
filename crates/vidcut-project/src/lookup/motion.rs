use crate::model::{ClipRef, Project, Tracker};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathOption {
    pub clip: String,
    pub clip_name: String,
    pub node: String,
    pub pattern: u32,
    pub pattern_name: String,
    pub has_path: bool,
}

pub fn takes<'a>(c: impl Into<ClipRef<'a>>) -> bool {
    let c = c.into();
    c.video && !c.is_block()
}

pub fn trackers<'a>(c: impl Into<ClipRef<'a>>) -> impl Iterator<Item = (&'a str, &'a Tracker)> {
    let c = c.into();
    let comp = c.picture.iter().flat_map(|x| x.composition.iter());
    let nodes = comp.flat_map(|k| &k.nodes);
    nodes.filter_map(|n| Some((n.name.as_str(), n.tool.tracker()?)))
}

pub fn available_paths(p: &Project) -> Vec<PathOption> {
    let mut out = Vec::new();
    for track in &p.tracks {
        for c in &track.clips {
            for (node, t) in trackers(c) {
                for (i, pat) in t.patterns.iter().enumerate() {
                    out.push(PathOption {
                        clip: c.id.clone(),
                        clip_name: p.clip_name(c).unwrap_or_else(|| c.id.clone()),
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
