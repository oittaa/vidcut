use serde_json::Value;
use vidcut_base::{Error, Result};
use vidcut_settings::preferences::PreferencesPatch;

pub fn preferences_patch_from_pairs(pairs: &[String]) -> Result<PreferencesPatch> {
    let mut root = Value::Object(Default::default());
    for pair in pairs {
        let (path, raw) = pair
            .split_once('=')
            .ok_or_else(|| Error::usage(format!("{pair:?}: expected key=value")))?;
        let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.into()));
        let keys: Vec<&str> = path.split('.').collect();
        let (last, groups) = keys.split_last().expect("split gives one key at least");
        let mut node = &mut root;
        for key in groups {
            node = node
                .as_object_mut()
                .ok_or_else(|| Error::usage(format!("{path}: {key} is not a group")))?
                .entry(*key)
                .or_insert_with(|| Value::Object(Default::default()));
        }
        node.as_object_mut()
            .ok_or_else(|| Error::usage(format!("{path}: not a group")))?
            .insert((*last).to_string(), value);
    }
    serde_json::from_value(root).map_err(|e| Error::usage(format!("preferences: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vidcut_settings::preferences::{Preferences, ThumbnailsPatch};

    #[test]
    fn pairs_make_patches() {
        let pairs = |p: &[&str]| {
            preferences_patch_from_pairs(&p.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        let p = pairs(&["cache.percent=5", "thumbnails.disk_cache=false"]).unwrap();
        assert_eq!(
            p.thumbnails,
            Some(ThumbnailsPatch {
                disk_cache: Some(false),
            })
        );
        assert_eq!(p.cache.and_then(|c| c.percent), Some(5));
        assert_eq!(pairs(&[]).unwrap(), PreferencesPatch::default());
        for bad in [
            &["thumbnails.disk_cache"][..],
            &["thumbnails.size=3"],
            &["thumbnails=3"],
            &["cache.percent=-1"],
            &["thumbnails.disk_cache=1", "thumbnails.disk_cache.x=2"],
        ] {
            let e = pairs(bad).unwrap_err();
            assert_eq!(e.code, vidcut_base::ErrorCode::Usage, "{bad:?}: {e:?}");
        }
    }

    #[test]
    fn preferences_set_does_not_toggle_framing_guides() {
        let patch =
            preferences_patch_from_pairs(&["viewer.guides.action=true".to_string()]).unwrap();
        let p = Preferences::default().patched(&patch).unwrap();
        assert!(!p.viewer.guides.enabled);
        assert!(p.viewer.guides.action);
        assert!(!p.viewer.guides.title);
        assert!(!p.viewer.guides.extents);
    }
}
