use crate::model::{ColorGroup, GroupVersion, GroupVersions};

pub const FIRST: &str = "Version 1";

pub fn listed(g: &ColorGroup) -> GroupVersions {
    g.versions.clone().unwrap_or_else(|| GroupVersions {
        list: vec![GroupVersion {
            name: FIRST.to_string(),
            ..Default::default()
        }],
        current: 1,
    })
}

pub fn fresh_name(list: &[GroupVersion]) -> String {
    (1..)
        .map(|n| format!("Version {n}"))
        .find(|name| list.iter().all(|v| v.name != *name))
        .expect("a free name")
}
