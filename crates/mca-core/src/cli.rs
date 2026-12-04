//! Claude Code CLI accounts (see ADR-0004 and `docs/03-architecture.md` §12).
//!
//! Default: a per-profile `CLAUDE_CONFIG_DIR` (`~/.claude-profiles/<slug>`). Running
//! sessions are not disturbed. Optional: `GlobalSwap` — swap the global credentials,
//! only when there is not a single Claude Code process.

use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use crate::config::JsonMap;
use crate::fsutil;
use crate::host::{CliEnv, LinkKind, SecretStore};
use crate::model::{CliLink, Profile};
use crate::paths::AppPaths;
use crate::settings::Settings;

pub const ENV_VAR: &str = "CLAUDE_CONFIG_DIR";
const SECRET_MAGIC: &[u8; 4] = b"MCA1";

/// Safe folder name from a profile name ("Kantor Utama" → "kantor-utama").
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "profil".into() } else { out }
}

pub fn profiles_root(settings: &Settings, home: &Path) -> PathBuf {
    settings
        .cli
        .profiles_root
        .clone()
        .unwrap_or_else(|| home.join(".claude-profiles"))
}

/// Suggested config folder for a profile.
pub fn suggested_dir(settings: &Settings, home: &Path, profile: &Profile) -> PathBuf {
    profiles_root(settings, home).join(slugify(&profile.name))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LinkReport {
    pub item: String,
    pub kind: Option<LinkKind>,
    pub note: String,
}

/// Create the profile's config dir and link the shared items from `~/.claude`.
pub fn setup_config_dir(
    settings: &Settings,
    cli: &dyn CliEnv,
    dir: &Path,
) -> Result<Vec<LinkReport>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let shared_root = cli.home().join(".claude");
    if fsutil::same_path(&shared_root, dir) {
        return Err("folder profil tidak boleh sama dengan ~/.claude".into());
    }
    let mut out = Vec::new();
    for item in &settings.cli.shared_items {
        let src = shared_root.join(item);
        let dst = dir.join(item);
        if !src.exists() {
            out.push(LinkReport {
                item: item.clone(),
                kind: None,
                note: "tidak ada di ~/.claude (dilewati)".into(),
            });
            continue;
        }
        if dst.exists() || dst.symlink_metadata().is_ok() {
            out.push(LinkReport {
                item: item.clone(),
                kind: None,
                note: "sudah ada".into(),
            });
            continue;
        }
        match cli.link(&src, &dst) {
            Ok(kind) => out.push(LinkReport {
                item: item.clone(),
                kind: Some(kind),
                note: "dibagi".into(),
            }),
            Err(e) => out.push(LinkReport {
                item: item.clone(),
                kind: None,
                note: format!("gagal: {e}"),
            }),
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LinkHealth {
    pub item: String,
    pub ok: bool,
    pub note: String,
}

/// Check that shared items still point to the same contents (a hard link can break
/// when an editor saves via rename).
pub fn check_links(settings: &Settings, home: &Path, dir: &Path) -> Vec<LinkHealth> {
    let shared_root = home.join(".claude");
    settings
        .cli
        .shared_items
        .iter()
        .filter(|item| shared_root.join(item).exists())
        .map(|item| {
            let src = shared_root.join(item);
            let dst = dir.join(item);
            let (ok, note) = if !dst.exists() {
                (false, "belum dibagi".to_string())
            } else if src.is_file() {
                match (fsutil::sha256_file(&src), fsutil::sha256_file(&dst)) {
                    (Ok(a), Ok(b)) if a == b => (true, "ok".into()),
                    _ => (false, "isi berbeda (link putus?)".into()),
                }
            } else {
                (true, "ok".into())
            };
            LinkHealth {
                item: item.clone(),
                ok,
                note,
            }
        })
        .collect()
}

/// Env for `mca exec`.
pub fn exec_env(profile: &Profile) -> Option<(&'static str, PathBuf)> {
    match &profile.cli {
        CliLink::ConfigDir { dir } => Some((ENV_VAR, dir.clone())),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Posix,
    Fish,
    PowerShell,
    Cmd,
}

impl Shell {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "sh" | "bash" | "zsh" | "posix" => Some(Shell::Posix),
            "fish" => Some(Shell::Fish),
            "powershell" | "pwsh" | "ps" => Some(Shell::PowerShell),
            "cmd" => Some(Shell::Cmd),
            _ => None,
        }
    }

    pub fn default_for_platform() -> Self {
        if cfg!(windows) {
            Shell::PowerShell
        } else {
            Shell::Posix
        }
    }
}

/// Script for `eval "$(mca env)"`.
pub fn env_script(shell: Shell, dir: Option<&Path>) -> String {
    match (shell, dir) {
        (Shell::Posix, Some(d)) => format!(
            "export {ENV_VAR}='{}'\n",
            d.display().to_string().replace('\'', "'\\''")
        ),
        (Shell::Posix, None) => format!("unset {ENV_VAR}\n"),
        (Shell::Fish, Some(d)) => format!(
            "set -gx {ENV_VAR} '{}'\n",
            d.display().to_string().replace('\'', "\\'")
        ),
        (Shell::Fish, None) => format!("set -e {ENV_VAR}\n"),
        (Shell::PowerShell, Some(d)) => format!(
            "$env:{ENV_VAR} = '{}'\n",
            d.display().to_string().replace('\'', "''")
        ),
        (Shell::PowerShell, None) => {
            format!("Remove-Item Env:{ENV_VAR} -ErrorAction SilentlyContinue\n")
        }
        (Shell::Cmd, Some(d)) => format!("set \"{ENV_VAR}={}\"\n", d.display()),
        (Shell::Cmd, None) => format!("set {ENV_VAR}=\n"),
    }
}

/// Called by the engine at the CliDefault step.
pub fn apply_on_switch(
    paths: &AppPaths,
    settings: &Settings,
    cli: &dyn CliEnv,
    secrets: Option<&dyn SecretStore>,
    owner: Option<&Profile>,
    target: &Profile,
) -> Result<(), String> {
    let owner_swap = owner.filter(|o| matches!(o.cli, CliLink::GlobalSwap));
    let target_swap = matches!(target.cli, CliLink::GlobalSwap);
    if owner_swap.is_some() || target_swap {
        let secrets = secrets.ok_or("keystore tidak tersedia")?;
        global_swap(
            paths,
            cli,
            secrets,
            owner_swap,
            target_swap.then_some(target),
        )?;
    }
    if settings.cli_follows_active_profile {
        let dir = match &target.cli {
            CliLink::ConfigDir { dir } => Some(dir.as_path()),
            _ => None,
        };
        cli.set_default_config_dir(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Claude Code credentials stored encrypted (`cli-secret.bin`).
#[derive(Serialize, Deserialize, Default)]
struct CliSecret {
    credentials: Option<String>,
    oauth_account: Option<Value>,
}

impl Drop for CliSecret {
    fn drop(&mut self) {
        if let Some(c) = self.credentials.as_mut() {
            c.zeroize();
        }
    }
}

fn encrypt(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(&nonce, plain)
        .map_err(|_| "enkripsi gagal")?;
    let mut out = SECRET_MAGIC.to_vec();
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt(key: &[u8; 32], data: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if data.len() < 16 || &data[..4] != SECRET_MAGIC {
        return Err("format cli-secret.bin tidak dikenal".into());
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = Nonce::from_slice(&data[4..16]);
    cipher
        .decrypt(nonce, &data[16..])
        .map(Zeroizing::new)
        .map_err(|_| "dekripsi gagal (kunci keystore berubah?)".to_string())
}

fn claude_json_path(cli: &dyn CliEnv) -> PathBuf {
    cli.home().join(".claude.json")
}

/// Patch the `oauthAccount` key in `~/.claude.json` via read-modify-write + hash check
/// (retry 3×).
fn patch_oauth_account(path: &Path, value: Option<&Value>) -> Result<(), String> {
    for _ in 0..3 {
        let before = std::fs::read(path).unwrap_or_default();
        let mut doc: JsonMap = if before.is_empty() {
            JsonMap::new()
        } else {
            serde_json::from_slice(&before).map_err(|e| format!("~/.claude.json: {e}"))?
        };
        match value {
            Some(v) => {
                doc.insert("oauthAccount".into(), v.clone());
            }
            None => {
                doc.shift_remove("oauthAccount");
            }
        }
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        let now = std::fs::read(path).unwrap_or_default();
        if fsutil::sha256_bytes(&now) != fsutil::sha256_bytes(&before) {
            continue; // another writer is active; retry
        }
        return fsutil::write_atomic(path, &bytes).map_err(|e| e.to_string());
    }
    Err("~/.claude.json terus berubah; coba lagi setelah Claude Code ditutup".into())
}

fn global_swap(
    paths: &AppPaths,
    cli: &dyn CliEnv,
    secrets: &dyn SecretStore,
    owner: Option<&Profile>,
    target: Option<&Profile>,
) -> Result<(), String> {
    let procs = cli.running_claude_code().map_err(|e| e.to_string())?;
    if !procs.is_empty() {
        let pids: Vec<_> = procs
            .iter()
            .map(|p| format!("{} ({})", p.name, p.pid))
            .collect();
        return Err(format!(
            "ada {} proses Claude Code berjalan: {}. Tutup dulu, atau pakai config dir per profil",
            procs.len(),
            pids.join(", ")
        ));
    }
    let key = secrets.vault_key().map_err(|e| e.to_string())?;
    let claude_json = claude_json_path(cli);

    if let Some(owner) = owner {
        let creds = cli.read_credentials().map_err(|e| e.to_string())?;
        let oauth = std::fs::read(&claude_json)
            .ok()
            .and_then(|b| serde_json::from_slice::<JsonMap>(&b).ok())
            .and_then(|m| m.get("oauthAccount").cloned());
        let secret = CliSecret {
            credentials: creds
                .as_ref()
                .map(|c| String::from_utf8_lossy(c).into_owned()),
            oauth_account: oauth,
        };
        let plain = Zeroizing::new(serde_json::to_vec(&secret).map_err(|e| e.to_string())?);
        let enc = encrypt(&key, &plain)?;
        let p = paths.cli_secret(owner.id);
        fsutil::write_atomic(&p, &enc).map_err(|e| format!("{}: {e}", p.display()))?;
    }

    if let Some(target) = target {
        let p = paths.cli_secret(target.id);
        let data = std::fs::read(&p).map_err(|_| {
            format!(
                "profil \"{}\" belum punya login Claude Code tersimpan; login sekali dengan `claude` lalu switch lagi",
                target.name
            )
        })?;
        let plain = decrypt(&key, &data)?;
        let secret: CliSecret = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
        cli.write_credentials(secret.credentials.as_deref().map(str::as_bytes))
            .map_err(|e| e.to_string())?;
        patch_oauth_account(&claude_json, secret.oauth_account.as_ref())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slugify("Kantor Utama"), "kantor-utama");
        assert_eq!(slugify("  ##Pribadi!! 2 "), "pribadi-2");
        assert_eq!(slugify("..."), "profil");
    }

    #[test]
    fn env_scripts_quote() {
        let d = Path::new("/home/u/it's");
        assert_eq!(
            env_script(Shell::Posix, Some(d)),
            "export CLAUDE_CONFIG_DIR='/home/u/it'\\''s'\n"
        );
        assert_eq!(
            env_script(Shell::PowerShell, None),
            "Remove-Item Env:CLAUDE_CONFIG_DIR -ErrorAction SilentlyContinue\n"
        );
    }

    #[test]
    fn secret_roundtrip() {
        let key = [7u8; 32];
        let enc = encrypt(&key, b"rahasia").unwrap();
        assert_ne!(&enc[16..], b"rahasia");
        assert_eq!(decrypt(&key, &enc).unwrap().as_slice(), b"rahasia");
        assert!(decrypt(&[8u8; 32], &enc).is_err());
    }

    #[test]
    fn patch_keeps_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join(".claude.json");
        std::fs::write(
            &p,
            r#"{"numStartups": 3, "oauthAccount": {"a": 1}, "projects": {}}"#,
        )
        .unwrap();
        patch_oauth_account(&p, Some(&serde_json::json!({"b": 2}))).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["oauthAccount"]["b"], 2);
        assert_eq!(v["numStartups"], 3);
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, vec!["numStartups", "oauthAccount", "projects"]);
    }
}
