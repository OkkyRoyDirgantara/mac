//! Pre-switch snapshots (`backups/<UTC>-<switch-id>/`) and rollback.
//!
//! A snapshot stores every path restore can touch, including a record of which
//! paths did *not exist* before the switch (so rollback removes them too).

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::VaultError;
use crate::fsutil::{self, join_rel};
use crate::manifest::Layout;
use crate::settings::AuthTier;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapEntry {
    pub path: String,
    pub existed: bool,
    #[serde(default)]
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub created_at: DateTime<Utc>,
    pub switch_id: String,
    pub data_dir: PathBuf,
    pub layout_id: String,
    /// Live account UUID at snapshot time (truncated for display).
    #[serde(default)]
    pub live_account: Option<String>,
    pub entries: Vec<SnapEntry>,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> VaultError + '_ {
    move |e| VaultError::io(path, e)
}

/// Snapshot folder name: `20261203T101500Z-<switch-id 8>`.
pub fn snapshot_dir_name(now: DateTime<Utc>, switch_id: &str) -> String {
    format!(
        "{}-{}",
        now.format("%Y%m%dT%H%M%SZ"),
        &switch_id[..switch_id.len().min(8)]
    )
}

pub fn take(
    data_dir: &Path,
    layout: &Layout,
    tier: AuthTier,
    switch_id: &str,
    live_account: Option<String>,
    dest: &Path,
) -> Result<SnapshotMeta, VaultError> {
    std::fs::create_dir_all(dest).map_err(io(dest))?;
    let mut entries = Vec::new();
    for rel in layout.tracked_files() {
        let src = join_rel(data_dir, &rel);
        let existed = src.is_file();
        if existed {
            let dst = join_rel(&dest.join("files"), &rel);
            fsutil::copy_atomic(&src, &dst).map_err(io(&src))?;
        }
        entries.push(SnapEntry {
            path: rel,
            existed,
            is_dir: false,
        });
    }
    if tier == AuthTier::Full {
        for rel in &layout.full.dirs {
            let src = join_rel(data_dir, rel);
            let existed = src.is_dir();
            if existed {
                fsutil::copy_dir(&src, &join_rel(&dest.join("files"), rel)).map_err(io(&src))?;
            }
            entries.push(SnapEntry {
                path: rel.clone(),
                existed,
                is_dir: true,
            });
        }
    }
    let meta = SnapshotMeta {
        created_at: Utc::now(),
        switch_id: switch_id.to_string(),
        data_dir: data_dir.to_path_buf(),
        layout_id: layout.id.clone(),
        live_account,
        entries,
    };
    let p = dest.join("snapshot.json");
    fsutil::write_atomic(&p, &serde_json::to_vec_pretty(&meta).expect("meta")).map_err(io(&p))?;
    Ok(meta)
}

pub fn read_meta(snapshot: &Path) -> Result<SnapshotMeta, VaultError> {
    let p = snapshot.join("snapshot.json");
    let bytes = std::fs::read(&p).map_err(io(&p))?;
    serde_json::from_slice(&bytes).map_err(|e| VaultError::Corrupt(format!("snapshot.json: {e}")))
}

/// Return the data dir to the snapshot state (rollback). Paths that did not exist at
/// snapshot time are removed.
pub fn restore(snapshot: &Path, data_dir: &Path) -> Result<(), VaultError> {
    let meta = read_meta(snapshot)?;
    for e in &meta.entries {
        let live = join_rel(data_dir, &e.path);
        let saved = join_rel(&snapshot.join("files"), &e.path);
        match (e.existed, e.is_dir) {
            (true, false) => {
                fsutil::copy_atomic(&saved, &live).map_err(io(&saved))?;
            }
            (true, true) => fsutil::replace_dir(&saved, &live).map_err(io(&live))?,
            (false, false) => {
                fsutil::remove_file_if_exists(&live).map_err(io(&live))?;
            }
            (false, true) => {
                fsutil::remove_dir_if_exists(&live).map_err(io(&live))?;
            }
        }
    }
    Ok(())
}

/// List snapshots, newest first.
pub fn list(backups_dir: &Path) -> Vec<(PathBuf, SnapshotMeta)> {
    let mut out: Vec<_> = std::fs::read_dir(backups_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| read_meta(&e.path()).ok().map(|m| (e.path(), m)))
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.1.created_at));
    out
}

/// Keep the `keep` newest snapshots, delete the rest. The snapshot used by the active journal
/// (`protect`) is never deleted.
pub fn prune(backups_dir: &Path, keep: usize, protect: Option<&Path>) -> Result<usize, VaultError> {
    let mut removed = 0;
    for (path, _) in list(backups_dir).into_iter().skip(keep.max(1)) {
        if protect.is_some_and(|p| fsutil::same_path(p, &path)) {
            continue;
        }
        fsutil::remove_dir_if_exists(&path).map_err(io(&path))?;
        removed += 1;
    }
    Ok(removed)
}
