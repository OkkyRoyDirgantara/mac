//! Profile vault: the latest capture from Claude's data dir, and restore into the data dir.
//!
//! Layout of `profiles/<id>/vault/`:
//! - `auth.json`    auth keys from the effective config (encrypted values as is)
//! - `files/<rel>`  byte-identical copies (e.g. `Network/Cookies`)
//! - `dirs/<rel>`   `full` tier folders (optional)
//! - `capture.json` metadata + SHA-256 of every file
//!
//! The vault is always replaced whole: `vault.tmp` → (vault → `vault.old`) → `vault`.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{self, ConfigSource, JsonMap};
use crate::error::VaultError;
use crate::fsutil::{self, join_rel};
use crate::manifest::Layout;
use crate::model::{AccountUuid, Fingerprint};
use crate::paths::{vault_old, vault_tmp};
use crate::settings::AuthTier;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureMeta {
    pub schema: u32,
    pub layout_id: String,
    pub tier: AuthTier,
    #[serde(default)]
    pub claude_version: Option<String>,
    #[serde(default)]
    pub account_uuid: Option<AccountUuid>,
    #[serde(default)]
    pub fingerprint: Option<Fingerprint>,
    pub captured_at: DateTime<Utc>,
    /// "journal" or "config.json".
    pub config_source: String,
    pub auth_sha256: String,
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub dirs: Vec<String>,
}

/// Extra context recorded in `capture.json`.
#[derive(Clone, Debug, Default)]
pub struct CaptureCtx {
    pub claude_version: Option<String>,
    pub fingerprint: Option<Fingerprint>,
}

/// Crash-injection hook (tests). Production implementation: does nothing.
pub trait FaultHook {
    fn hit(&self, point: &str) -> Result<(), crate::EngineError>;
}

pub struct NoFaults;
impl FaultHook for NoFaults {
    fn hit(&self, _: &str) -> Result<(), crate::EngineError> {
        Ok(())
    }
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> VaultError + '_ {
    move |e| VaultError::io(path, e)
}

/// Ensure the files in `must_be_empty_on_capture` are empty/missing.
pub fn check_clean(data_dir: &Path, layout: &Layout) -> Result<(), VaultError> {
    for rel in &layout.minimal.must_be_empty_on_capture {
        let p = join_rel(data_dir, rel);
        if let Some(n) = fsutil::file_len(&p).map_err(io(&p))?
            && n > 0
        {
            return Err(VaultError::NotEmpty(rel.clone()));
        }
    }
    Ok(())
}

/// Capture the live login from `data_dir` into `vault` (replaced whole).
pub fn capture(
    data_dir: &Path,
    layout: &Layout,
    tier: AuthTier,
    ctx: &CaptureCtx,
    vault: &Path,
    faults: &dyn FaultHook,
) -> Result<CaptureMeta, crate::EngineError> {
    check_clean(data_dir, layout)?;
    let eff = config::read_effective(data_dir, &layout.minimal)?;
    let auth = config::extract_auth(&eff.map, &layout.minimal.config_keys);

    let tmp = vault_tmp(vault);
    fsutil::remove_dir_if_exists(&tmp).map_err(io(&tmp))?;
    std::fs::create_dir_all(&tmp).map_err(io(&tmp))?;

    let auth_bytes = serde_json::to_vec_pretty(&auth).expect("a JSON map can always be serialized");
    let auth_path = tmp.join("auth.json");
    fsutil::write_atomic(&auth_path, &auth_bytes).map_err(io(&auth_path))?;
    faults.hit("capture.after_auth")?;

    let mut files = Vec::new();
    for rel in &layout.minimal.files {
        let src = join_rel(data_dir, rel);
        if !src.is_file() {
            continue;
        }
        let dst = join_rel(&tmp.join("files"), rel);
        let size = fsutil::copy_atomic(&src, &dst).map_err(io(&src))?;
        files.push(FileEntry {
            path: rel.clone(),
            sha256: fsutil::sha256_file(&dst).map_err(io(&dst))?,
            size,
        });
    }

    let mut dirs = Vec::new();
    if tier == AuthTier::Full {
        for rel in &layout.full.dirs {
            let src = join_rel(data_dir, rel);
            if src.is_dir() {
                let dst = join_rel(&tmp.join("dirs"), rel);
                fsutil::copy_dir(&src, &dst).map_err(io(&src))?;
                dirs.push(rel.clone());
            }
        }
    }

    let meta = CaptureMeta {
        schema: 1,
        layout_id: layout.id.clone(),
        tier,
        claude_version: ctx.claude_version.clone(),
        account_uuid: config::identity(&eff.map, &layout.minimal.identity_key),
        fingerprint: ctx.fingerprint.clone(),
        captured_at: Utc::now(),
        config_source: match eff.source {
            ConfigSource::Journal => "journal",
            ConfigSource::ConfigJson => "config.json",
            ConfigSource::Empty => "kosong",
        }
        .into(),
        auth_sha256: fsutil::sha256_bytes(&auth_bytes),
        files,
        dirs,
    };
    let meta_path = tmp.join("capture.json");
    fsutil::write_atomic(&meta_path, &serde_json::to_vec_pretty(&meta).expect("meta"))
        .map_err(io(&meta_path))?;
    faults.hit("capture.before_swap")?;

    swap_in(&tmp, vault, faults)?;
    Ok(meta)
}

/// Replace `vault` with `tmp`: vault → vault.old, tmp → vault, delete vault.old.
fn swap_in(tmp: &Path, vault: &Path, faults: &dyn FaultHook) -> Result<(), crate::EngineError> {
    let old = vault_old(vault);
    fsutil::remove_dir_if_exists(&old).map_err(io(&old))?;
    if vault.exists() {
        std::fs::rename(vault, &old).map_err(io(vault))?;
    }
    faults.hit("capture.mid_swap")?;
    std::fs::rename(tmp, vault).map_err(io(tmp))?;
    if let Some(parent) = vault.parent() {
        fsutil::sync_dir(parent);
    }
    fsutil::remove_dir_if_exists(&old).map_err(io(&old))?;
    Ok(())
}

/// Clean up after an interrupted swap: restore `vault.old` if `vault` is missing,
/// delete `vault.tmp`.
pub fn repair(vault: &Path) -> Result<(), VaultError> {
    let tmp = vault_tmp(vault);
    let old = vault_old(vault);
    if !vault.exists() && old.exists() {
        std::fs::rename(&old, vault).map_err(io(&old))?;
    }
    fsutil::remove_dir_if_exists(&tmp).map_err(io(&tmp))?;
    fsutil::remove_dir_if_exists(&old).map_err(io(&old))?;
    Ok(())
}

pub fn exists(vault: &Path) -> bool {
    vault.join("capture.json").is_file()
}

pub fn read_meta(vault: &Path) -> Result<CaptureMeta, VaultError> {
    let p = vault.join("capture.json");
    let bytes = std::fs::read(&p).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            VaultError::Missing(vault.to_path_buf())
        } else {
            VaultError::io(&p, e)
        }
    })?;
    serde_json::from_slice(&bytes).map_err(|e| VaultError::Corrupt(format!("capture.json: {e}")))
}

pub fn read_auth(vault: &Path) -> Result<JsonMap, VaultError> {
    let p = vault.join("auth.json");
    let bytes = std::fs::read(&p).map_err(io(&p))?;
    serde_json::from_slice(&bytes).map_err(|e| VaultError::Corrupt(format!("auth.json: {e}")))
}

/// Check vault integrity (SHA-256 of auth + every file).
pub fn verify(vault: &Path) -> Result<CaptureMeta, VaultError> {
    let meta = read_meta(vault)?;
    let auth = std::fs::read(vault.join("auth.json")).map_err(io(vault))?;
    if fsutil::sha256_bytes(&auth) != meta.auth_sha256 {
        return Err(VaultError::Corrupt("auth.json berubah".into()));
    }
    for f in &meta.files {
        let p = join_rel(&vault.join("files"), &f.path);
        let h = fsutil::sha256_file(&p).map_err(io(&p))?;
        if h != f.sha256 {
            return Err(VaultError::Corrupt(format!("{} berubah", f.path)));
        }
    }
    Ok(meta)
}

/// Install the login from `vault` into `data_dir`. Config base = the target's effective config
/// (a valid journal is newer than config.json), then the auth keys are merged, config.json
/// is written atomically, the journal + `delete_on_restore` files are deleted, and the login
/// files are replaced.
pub fn restore(
    vault: &Path,
    data_dir: &Path,
    layout: &Layout,
    faults: &dyn FaultHook,
) -> Result<(), crate::EngineError> {
    let meta = verify(vault)?;
    if meta.layout_id != layout.id {
        tracing::warn!(vault = %meta.layout_id, live = %layout.id, "vault layout differs from the live layout");
    }
    let auth = read_auth(vault)?;
    std::fs::create_dir_all(data_dir).map_err(io(data_dir))?;

    let mut base = config::read_effective(data_dir, &layout.minimal)?.map;
    config::apply_auth(&mut base, &layout.minimal.config_keys, &auth);
    config::write_config(data_dir, &layout.minimal, &base)?;
    faults.hit("restore.after_config")?;

    for rel in &layout.minimal.delete_on_restore {
        let p = join_rel(data_dir, rel);
        fsutil::remove_file_if_exists(&p).map_err(io(&p))?;
    }
    faults.hit("restore.after_delete")?;

    let in_vault: std::collections::HashSet<&str> =
        meta.files.iter().map(|f| f.path.as_str()).collect();
    for rel in &layout.minimal.files {
        let dst = join_rel(data_dir, rel);
        if in_vault.contains(rel.as_str()) {
            let src = join_rel(&vault.join("files"), rel);
            fsutil::copy_atomic(&src, &dst).map_err(io(&src))?;
        } else {
            fsutil::remove_file_if_exists(&dst).map_err(io(&dst))?;
        }
        faults.hit("restore.after_file")?;
    }

    for rel in &meta.dirs {
        let src = join_rel(&vault.join("dirs"), rel);
        let dst = join_rel(data_dir, rel);
        fsutil::replace_dir(&src, &dst).map_err(io(&dst))?;
    }
    Ok(())
}

/// Remove login artifacts from `data_dir` (for add account). **Not** a sign out:
/// the previous account's token stays alive in the vault.
pub fn clear(data_dir: &Path, layout: &Layout, tier: AuthTier) -> Result<(), VaultError> {
    let mut base = config::read_effective(data_dir, &layout.minimal)?.map;
    config::apply_auth(&mut base, &layout.minimal.config_keys, &JsonMap::new());
    config::write_config(data_dir, &layout.minimal, &base)?;
    let mut to_delete: Vec<&String> = layout.minimal.delete_on_restore.iter().collect();
    to_delete.extend(layout.minimal.files.iter());
    for rel in to_delete {
        let p = join_rel(data_dir, rel);
        fsutil::remove_file_if_exists(&p).map_err(io(&p))?;
    }
    if tier == AuthTier::Full {
        for rel in &layout.full.dirs {
            let p = join_rel(data_dir, rel);
            fsutil::remove_dir_if_exists(&p).map_err(io(&p))?;
        }
    }
    Ok(())
}

/// List every file in the vault (used by export), as paths relative to the vault folder.
pub fn list_files(vault: &Path) -> Result<Vec<PathBuf>, VaultError> {
    let mut out = Vec::new();
    fn walk(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            if e.file_type()?.is_dir() {
                walk(base, &p, out)?;
            } else {
                out.push(p.strip_prefix(base).expect("under base").to_path_buf());
            }
        }
        Ok(())
    }
    walk(vault, vault, &mut out).map_err(io(vault))?;
    out.sort();
    Ok(out)
}
