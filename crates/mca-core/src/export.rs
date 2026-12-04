//! Profile export & import (`.mcaprofile` = tar encrypted with `age` passphrase/scrypt).
//! See `docs/03-architecture.md` §13.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use age::secrecy::SecretString;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::EngineError;
use crate::fsutil;
use crate::manifest::Platform;
use crate::model::{
    AccountUuid, CliLink, Fingerprint, Profile, ProfileId, ProfileMode, ProfileStatus,
};
use crate::paths::{AppPaths, vault_tmp};
use crate::store::ProfileStore;
use crate::vault;

pub const MIN_PASSPHRASE: usize = 12;
pub const EXTENSION: &str = "mcaprofile";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExportMeta {
    pub schema: u32,
    pub app_version: String,
    pub platform: Platform,
    #[serde(default)]
    pub claude_version: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<Fingerprint>,
    pub exported_at: DateTime<Utc>,
    pub include_vault: bool,
}

pub struct ExportBundle {
    pub meta: ExportMeta,
    pub profile: Profile,
    pub mcp: Option<Vec<u8>>,
    /// (relative path inside the vault, contents)
    pub vault_files: Vec<(PathBuf, Vec<u8>)>,
}

fn err(e: impl std::fmt::Display) -> EngineError {
    EngineError::Other(e.to_string())
}

fn append(builder: &mut tar::Builder<Vec<u8>>, path: &str, data: &[u8]) -> Result<(), EngineError> {
    let mut h = tar::Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(0o600);
    h.set_mtime(Utc::now().timestamp().max(0) as u64);
    h.set_cksum();
    builder.append_data(&mut h, path, data).map_err(err)
}

pub fn check_passphrase(p: &str) -> Result<(), EngineError> {
    if p.chars().count() < MIN_PASSPHRASE {
        return Err(EngineError::Other(format!(
            "passphrase minimal {MIN_PASSPHRASE} karakter"
        )));
    }
    Ok(())
}

/// Export a profile to `out` (written atomically).
pub fn export_profile(
    paths: &AppPaths,
    profile: &Profile,
    passphrase: &str,
    include_vault: bool,
    claude_version: Option<String>,
    fingerprint: Option<Fingerprint>,
    out: &Path,
) -> Result<(), EngineError> {
    check_passphrase(passphrase)?;
    let has_vault = vault::exists(&paths.vault(profile.id));
    let meta = ExportMeta {
        schema: 1,
        app_version: crate::APP_VERSION.into(),
        platform: Platform::current(),
        claude_version,
        fingerprint,
        exported_at: Utc::now(),
        include_vault: include_vault && has_vault,
    };
    let mut b = tar::Builder::new(Vec::new());
    append(
        &mut b,
        "export.json",
        &serde_json::to_vec_pretty(&meta).map_err(err)?,
    )?;
    append(
        &mut b,
        "profile.toml",
        toml::to_string_pretty(profile).map_err(err)?.as_bytes(),
    )?;
    let mcp = paths.profile_mcp(profile.id);
    if mcp.is_file() {
        append(&mut b, "mcp.json", &std::fs::read(&mcp)?)?;
    }
    if meta.include_vault {
        let vdir = paths.vault(profile.id);
        vault::verify(&vdir)?;
        for rel in vault::list_files(&vdir)? {
            let data = zeroize::Zeroizing::new(std::fs::read(vdir.join(&rel))?);
            let name = format!("vault/{}", rel.to_string_lossy().replace('\\', "/"));
            append(&mut b, &name, &data)?;
        }
    }
    let plain = zeroize::Zeroizing::new(b.into_inner().map_err(err)?);

    let enc = age::Encryptor::with_user_passphrase(SecretString::from(passphrase.to_owned()));
    let mut cipher = Vec::new();
    let mut w = enc.wrap_output(&mut cipher).map_err(err)?;
    w.write_all(&plain).map_err(err)?;
    w.finish().map_err(err)?;
    fsutil::write_atomic(out, &cipher).map_err(err)
}

/// Paths inside the archive must be relative and without `..`.
fn safe_rel(p: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Decrypt + read an export archive.
pub fn read_bundle(path: &Path, passphrase: &str) -> Result<ExportBundle, EngineError> {
    let data = std::fs::read(path)?;
    let dec = age::Decryptor::new_buffered(&data[..])
        .map_err(|e| err(format!("bukan file .mcaprofile: {e}")))?;
    if !dec.is_scrypt() {
        return Err(err("file tidak dienkripsi dengan passphrase"));
    }
    let identity = age::scrypt::Identity::new(SecretString::from(passphrase.to_owned()));
    let mut r = dec
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|_| err("passphrase salah atau file rusak"))?;
    let mut plain = zeroize::Zeroizing::new(Vec::new());
    r.read_to_end(&mut plain).map_err(err)?;

    let mut meta = None;
    let mut profile = None;
    let mut mcp = None;
    let mut vault_files = Vec::new();
    let mut ar = tar::Archive::new(&plain[..]);
    for entry in ar.entries().map_err(err)? {
        let mut entry = entry.map_err(err)?;
        let raw = entry.path().map_err(err)?.into_owned();
        let rel = safe_rel(&raw)
            .ok_or_else(|| err(format!("path tidak aman di arsip: {}", raw.display())))?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).map_err(err)?;
        let name = rel.to_string_lossy().replace('\\', "/");
        match name.as_str() {
            "export.json" => meta = Some(serde_json::from_slice::<ExportMeta>(&buf).map_err(err)?),
            "profile.toml" => {
                profile =
                    Some(toml::from_str::<Profile>(&String::from_utf8_lossy(&buf)).map_err(err)?)
            }
            "mcp.json" => mcp = Some(buf),
            n if n.starts_with("vault/") => {
                let inner = rel.strip_prefix("vault").map_err(err)?.to_path_buf();
                vault_files.push((inner, buf));
            }
            _ => tracing::warn!("unknown archive entry ignored: {name}"),
        }
    }
    Ok(ExportBundle {
        meta: meta.ok_or_else(|| err("export.json tidak ada"))?,
        profile: profile.ok_or_else(|| err("profile.toml tidak ada"))?,
        mcp,
        vault_files,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    /// Replace the profile that already holds the same account.
    Replace,
    /// Skip the import if the account already belongs to another profile.
    Skip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportReport {
    pub profile_id: Option<ProfileId>,
    pub name: String,
    pub vault_imported: bool,
    pub replaced: bool,
    pub notes: Vec<String>,
}

/// Import a bundle. Never touches Claude's live data.
pub fn import_bundle(
    store: &mut ProfileStore,
    bundle: ExportBundle,
    current_fp: Option<&Fingerprint>,
    live_uuid: Option<&AccountUuid>,
    policy: ConflictPolicy,
) -> Result<ImportReport, EngineError> {
    let paths = store.paths().clone();
    let mut notes = Vec::new();
    let mut p = bundle.profile;
    let mut import_vault = bundle.meta.include_vault && !bundle.vault_files.is_empty();

    if import_vault
        && let (Some(a), Some(b)) = (&bundle.meta.fingerprint, current_fp)
        && a != b
    {
        import_vault = false;
        notes.push("kunci enkripsi berbeda (user/mesin lain): hanya metadata yang diimpor, login ulang diperlukan".into());
    }
    if import_vault && bundle.meta.platform != Platform::current() {
        import_vault = false;
        notes.push("arsip dari platform lain: hanya metadata yang diimpor".into());
    }
    if import_vault && live_uuid.is_some() && p.account_uuid.as_ref() == live_uuid {
        import_vault = false;
        notes.push(
            "akun ini sedang aktif di Claude; login live lebih baru sehingga vault tidak diimpor"
                .into(),
        );
    }

    let mut replaced = false;
    let existing = p
        .account_uuid
        .as_ref()
        .and_then(|u| store.find_by_uuid(u))
        .map(|e| e.id)
        .or_else(|| store.get(p.id).map(|e| e.id));
    if let Some(eid) = existing {
        match policy {
            ConflictPolicy::Skip => {
                return Ok(ImportReport {
                    profile_id: None,
                    name: p.name,
                    vault_imported: false,
                    replaced: false,
                    notes: vec!["akun sudah tersimpan di profil lain; dilewati".into()],
                });
            }
            ConflictPolicy::Replace => {
                store.delete(eid)?;
                replaced = true;
                p.id = eid;
            }
        }
    }

    // Normalize for this machine.
    if let ProfileMode::Parallel { .. } = p.mode {
        p.mode = ProfileMode::Swap;
        notes.push(
            "mode Paralel dikembalikan ke Swap (data dir paralel tidak ikut diekspor)".into(),
        );
    }
    if let CliLink::ConfigDir { dir } = &p.cli
        && !dir.exists()
    {
        p.cli = CliLink::None;
        notes.push("folder Claude Code profil tidak ada di mesin ini; tautan CLI dilepas".into());
    }
    p.last_used_at = None;
    if import_vault {
        p.status = match p.status {
            ProfileStatus::Unsaved => ProfileStatus::Unsaved,
            _ => ProfileStatus::Ready,
        };
    } else {
        p.status = ProfileStatus::NeedsLogin;
        p.captured_at = None;
        p.key_fingerprint = None;
    }
    let id = store.insert(p.clone())?;

    if let Some(mcp) = &bundle.mcp {
        fsutil::write_atomic(&paths.profile_mcp(id), mcp)?;
    }
    if import_vault {
        let vdir = paths.vault(id);
        let tmp = vault_tmp(&vdir);
        fsutil::remove_dir_if_exists(&tmp)?;
        for (rel, data) in &bundle.vault_files {
            let rel = safe_rel(rel).ok_or_else(|| err("path vault tidak aman"))?;
            fsutil::write_atomic(&tmp.join(rel), data)?;
        }
        if let Err(e) = vault::verify(&tmp) {
            fsutil::remove_dir_if_exists(&tmp)?;
            store.set_status(id, ProfileStatus::NeedsLogin)?;
            notes.push(format!(
                "vault di arsip rusak ({e}); hanya metadata yang diimpor"
            ));
            import_vault = false;
        } else {
            fsutil::remove_dir_if_exists(&vdir)?;
            std::fs::rename(&tmp, &vdir)?;
        }
    }
    Ok(ImportReport {
        profile_id: Some(id),
        name: p.name,
        vault_imported: import_vault,
        replaced,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_rel_rejects_escape() {
        assert!(safe_rel(Path::new("../x")).is_none());
        assert!(safe_rel(Path::new("/abs")).is_none());
        assert_eq!(
            safe_rel(Path::new("a/./b")).unwrap(),
            PathBuf::from("a").join("b")
        );
    }

    #[test]
    fn passphrase_rule() {
        assert!(check_passphrase("pendek").is_err());
        assert!(check_passphrase("cukup-panjang-sekali").is_ok());
    }
}
