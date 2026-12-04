//! Drift detector (§17): look for the account UUID in data dir files the manifest does not manage.
//! A new finding means Claude may have added a new login location → the manifest needs updating.

use std::path::Path;

use crate::manifest::Layout;
use crate::model::AccountUuid;

const MAX_SIZE: u64 = 1024 * 1024;

/// Names of files (in the data dir root) that contain `uuid` but are not covered by the manifest.
pub fn scan(data_dir: &Path, layout: &Layout, uuid: &AccountUuid) -> Vec<String> {
    let patterns: Vec<glob::Pattern> = layout
        .drift_scan
        .globs
        .iter()
        .filter_map(|g| glob::Pattern::new(g).ok())
        .collect();
    let tracked = layout.tracked_files();
    let mut found = Vec::new();
    let Ok(rd) = std::fs::read_dir(data_dir) else {
        return found;
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || meta.len() > MAX_SIZE {
            continue;
        }
        if !patterns.iter().any(|p| p.matches(&name))
            || tracked.contains(&name)
            || layout.drift_scan.known.contains(&name)
            || layout.never_copy.matches(&name)
        {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(entry.path())
            && text.to_lowercase().contains(uuid.as_str())
        {
            found.push(name);
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::AuthManifest;

    #[test]
    fn finds_only_unmanaged_files() {
        let dir = tempfile::tempdir().unwrap();
        let u = AccountUuid::parse("aaaaaaaa-0000-4000-8000-000000000001").unwrap();
        let l = AuthManifest::embedded().layouts[0].clone();
        for name in [
            "config.json",
            "cowork-enabled-cli-ops.json",
            "ant-device-registry.json",
            "claude_desktop_config.json",
            "new-login-store.json",
        ] {
            std::fs::write(
                dir.path().join(name),
                format!("{{\"x\":\"{}\"}}", u.as_str().to_uppercase()),
            )
            .unwrap();
        }
        std::fs::write(dir.path().join("other.json"), "{}").unwrap();
        assert_eq!(
            scan(dir.path(), &l, &u),
            vec!["new-login-store.json".to_string()]
        );
    }
}
