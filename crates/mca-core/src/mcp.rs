//! MCP per profil (lihat `docs/03-arsitektur.md` §11).
//!
//! `claude_desktop_config.json` memuat `mcpServers` **dan** setting lain (preferensi,
//! setting organisasi). Modul ini hanya pernah menulis key `mcpServers`.

use std::path::Path;

use serde_json::Value;

use crate::config::JsonMap;
use crate::error::VaultError;
use crate::fsutil;
use crate::model::{McpPolicy, Profile};
use crate::paths::AppPaths;

pub const DESKTOP_CONFIG: &str = "claude_desktop_config.json";
pub const SERVERS_KEY: &str = "mcpServers";

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> VaultError + '_ {
    move |e| VaultError::io(path, e)
}

fn read_json_object(path: &Path) -> Result<Option<JsonMap>, VaultError> {
    match std::fs::read(path) {
        Ok(b) if b.iter().all(u8::is_ascii_whitespace) => Ok(Some(JsonMap::new())),
        Ok(b) => match serde_json::from_slice::<Value>(&b) {
            Ok(Value::Object(m)) => Ok(Some(m)),
            Ok(_) => Err(VaultError::Config(format!(
                "{} bukan objek JSON",
                path.display()
            ))),
            Err(e) => Err(VaultError::Config(format!("{}: {e}", path.display()))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(VaultError::io(path, e)),
    }
}

/// `mcpServers` live di data dir. `None` bila file atau key tidak ada.
pub fn read_live(data_dir: &Path) -> Result<Option<JsonMap>, VaultError> {
    let path = data_dir.join(DESKTOP_CONFIG);
    Ok(read_json_object(&path)?
        .and_then(|m| m.get(SERVERS_KEY).cloned())
        .and_then(|v| v.as_object().cloned()))
}

/// Tulis `mcpServers` saja (read-modify-write atomik, urutan key lain dipertahankan).
pub fn write_live(data_dir: &Path, servers: &JsonMap) -> Result<(), VaultError> {
    let path = data_dir.join(DESKTOP_CONFIG);
    let mut doc = read_json_object(&path)?.unwrap_or_default();
    doc.insert(SERVERS_KEY.to_string(), Value::Object(servers.clone()));
    let mut bytes = serde_json::to_vec_pretty(&doc).expect("JSON");
    bytes.push(b'\n');
    fsutil::write_atomic(&path, &bytes).map_err(io(&path))
}

/// Baca file `mcp.json` / `mcp-shared.json` milik app.
pub fn read_store(path: &Path) -> Result<Option<JsonMap>, VaultError> {
    read_json_object(path)
}

pub fn write_store(path: &Path, servers: &JsonMap) -> Result<(), VaultError> {
    let bytes = serde_json::to_vec_pretty(servers).expect("JSON");
    fsutil::write_atomic(path, &bytes).map_err(io(path))
}

/// Validasi skema dasar `mcpServers`: objek nama → { command: string, args?: [string], env?: {string} }
/// atau server remote { url: string }.
pub fn validate(value: &Value) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    let Some(obj) = value.as_object() else {
        return Err(vec![
            "mcpServers harus berupa objek {\"nama\": {...}}".into(),
        ]);
    };
    for (name, server) in obj {
        let Some(s) = server.as_object() else {
            errs.push(format!("{name}: harus berupa objek"));
            continue;
        };
        let has_cmd = s.get("command").is_some();
        let has_url = s.get("url").is_some();
        if !has_cmd && !has_url {
            errs.push(format!(
                "{name}: butuh \"command\" (lokal) atau \"url\" (remote)"
            ));
        }
        if let Some(c) = s.get("command")
            && !c.is_string()
        {
            errs.push(format!("{name}: \"command\" harus string"));
        }
        if let Some(u) = s.get("url")
            && !u.is_string()
        {
            errs.push(format!("{name}: \"url\" harus string"));
        }
        if let Some(a) = s.get("args") {
            match a.as_array() {
                Some(items) if items.iter().all(Value::is_string) => {}
                _ => errs.push(format!("{name}: \"args\" harus array string")),
            }
        }
        if let Some(env) = s.get("env") {
            match env.as_object() {
                Some(m) if m.values().all(Value::is_string) => {}
                _ => errs.push(format!("{name}: \"env\" harus objek string → string")),
            }
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Parse teks editor menjadi `mcpServers`. Menerima `{ "mcpServers": {...} }` atau langsung `{...}`.
pub fn parse_editor_text(text: &str) -> Result<JsonMap, Vec<String>> {
    let v: Value =
        serde_json::from_str(text).map_err(|e| vec![format!("JSON tidak valid: {e}")])?;
    let servers = match v.get(SERVERS_KEY) {
        Some(inner) => inner.clone(),
        None => v,
    };
    validate(&servers)?;
    Ok(servers.as_object().cloned().unwrap_or_default())
}

/// File penyimpanan MCP untuk profil sesuai policy.
pub fn store_path(paths: &AppPaths, profile: &Profile) -> std::path::PathBuf {
    match profile.mcp {
        McpPolicy::PerProfile => paths.profile_mcp(profile.id),
        McpPolicy::Shared => paths.mcp_shared(),
    }
}

/// Apakah langkah MCP perlu dijalankan saat switch.
pub fn switch_needed(owner: Option<&Profile>, target: &Profile) -> bool {
    target.mcp == McpPolicy::PerProfile || owner.is_some_and(|o| o.mcp == McpPolicy::PerProfile)
}

/// Langkah MCP saat switch: simpan `mcpServers` live ke penyimpanan profil keluar,
/// lalu pasang milik target (bila ada).
pub fn switch(
    paths: &AppPaths,
    data_dir: &Path,
    owner: Option<&Profile>,
    target: &Profile,
) -> Result<(), VaultError> {
    let live = read_live(data_dir)?;
    if let (Some(owner), Some(live)) = (owner, &live) {
        write_store(&store_path(paths, owner), live)?;
    }
    if let Some(servers) = read_store(&store_path(paths, target))?
        && live.as_ref() != Some(&servers)
    {
        write_live(data_dir, &servers)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn write_live_keeps_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DESKTOP_CONFIG);
        std::fs::write(
            &path,
            r#"{"preferences":{"x":1},"coworkHipaaRestricted":true,"mcpServers":{"a":{"command":"a"}}}"#,
        )
        .unwrap();
        let servers = json!({"b": {"command": "b", "args": ["--x"]}})
            .as_object()
            .unwrap()
            .clone();
        write_live(dir.path(), &servers).unwrap();
        let doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(doc["coworkHipaaRestricted"], true);
        assert_eq!(doc["preferences"]["x"], 1);
        assert_eq!(
            doc["mcpServers"],
            json!({"b": {"command": "b", "args": ["--x"]}})
        );
        let keys: Vec<_> = doc.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            vec!["preferences", "coworkHipaaRestricted", "mcpServers"]
        );
    }

    #[test]
    fn validation() {
        assert!(
            validate(&json!({"a": {"command": "npx", "args": ["x"], "env": {"K": "V"}}})).is_ok()
        );
        assert!(validate(&json!({"r": {"url": "https://example.invalid/mcp"}})).is_ok());
        let errs = validate(&json!({"a": {"args": [1]}, "b": 3})).unwrap_err();
        assert_eq!(errs.len(), 3);
        assert!(parse_editor_text("{\"mcpServers\": {\"a\": {\"command\": \"x\"}}}").is_ok());
        assert!(parse_editor_text("{").is_err());
    }
}
