//! Reads Claude's "effective config" and merges the auth keys
//! (see `docs/03-architecture.md` §8.6).
//!
//! `config.json.journal` is a full JSON snapshot that is newer than `config.json`.
//! Its first line: `sha256(body) sha256(config.json) <third hash>`, followed by the body.
//! If the first two hashes match, the journal is the latest version.

use std::path::Path;

use serde_json::{Map, Value};

use crate::error::VaultError;
use crate::fsutil::{self, join_rel, sha256_bytes};
use crate::manifest::MinimalLayout;
use crate::model::AccountUuid;

pub type JsonMap = Map<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigSource {
    ConfigJson,
    Journal,
    /// `config.json` is missing (new / empty data dir).
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalStatus {
    Absent,
    Valid,
    /// Body hash or config hash does not match → ignored.
    HashMismatch,
    /// Header/body cannot be read → ignored.
    Malformed,
}

impl JournalStatus {
    pub fn label(self) -> &'static str {
        match self {
            JournalStatus::Absent => "tidak ada",
            JournalStatus::Valid => "valid (lebih baru dari config.json)",
            JournalStatus::HashMismatch => "hash tidak cocok (diabaikan)",
            JournalStatus::Malformed => "tidak terbaca (diabaikan)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct EffectiveConfig {
    pub map: JsonMap,
    pub source: ConfigSource,
    pub journal: JournalStatus,
    /// SHA-256 of the bytes read (to detect changes during Verify).
    pub digest: String,
}

impl EffectiveConfig {
    pub fn identity(&self, layout: &MinimalLayout) -> Option<AccountUuid> {
        identity(&self.map, &layout.identity_key)
    }
}

/// Split the journal into (3 header hashes, body).
pub fn parse_journal(bytes: &[u8]) -> Option<([String; 3], &[u8])> {
    let nl = bytes.iter().position(|&b| b == b'\n')?;
    let header = std::str::from_utf8(&bytes[..nl]).ok()?;
    let parts: Vec<&str> = header.trim_end_matches('\r').split(' ').collect();
    if parts.len() < 2 || parts.iter().take(2).any(|p| p.len() != 64) {
        return None;
    }
    let third = parts.get(2).copied().unwrap_or_default().to_string();
    Some((
        [parts[0].to_string(), parts[1].to_string(), third],
        &bytes[nl + 1..],
    ))
}

/// Build valid journal bytes (used by the fake host in tests).
pub fn build_journal(body: &[u8], config_bytes: &[u8]) -> Vec<u8> {
    let h_body = sha256_bytes(body);
    let h_cfg = sha256_bytes(config_bytes);
    let h3 = sha256_bytes(format!("{h_body}{h_cfg}").as_bytes());
    let mut out = format!("{h_body} {h_cfg} {h3}\n").into_bytes();
    out.extend_from_slice(body);
    out
}

fn parse_object(bytes: &[u8], what: &str) -> Result<JsonMap, VaultError> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(VaultError::Config(format!("{what} bukan objek JSON"))),
        Err(e) => Err(VaultError::Config(format!("{what}: {e}"))),
    }
}

/// Read the effective config from `data_dir`.
pub fn read_effective(
    data_dir: &Path,
    layout: &MinimalLayout,
) -> Result<EffectiveConfig, VaultError> {
    let cfg_path = join_rel(data_dir, &layout.config_file);
    let jr_path = join_rel(data_dir, &layout.config_journal);

    let cfg_bytes = match std::fs::read(&cfg_path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(VaultError::io(&cfg_path, e)),
    };
    let jr_bytes = match std::fs::read(&jr_path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(VaultError::io(&jr_path, e)),
    };

    let mut journal = JournalStatus::Absent;
    if let Some(jb) = &jr_bytes {
        match parse_journal(jb) {
            None => journal = JournalStatus::Malformed,
            Some(([h_body, h_cfg, _], body)) => {
                let cfg_ok = cfg_bytes.as_ref().is_some_and(|c| sha256_bytes(c) == h_cfg);
                if sha256_bytes(body) == h_body && cfg_ok {
                    match parse_object(body, &layout.config_journal) {
                        Ok(map) => {
                            return Ok(EffectiveConfig {
                                map,
                                source: ConfigSource::Journal,
                                journal: JournalStatus::Valid,
                                digest: sha256_bytes(jb),
                            });
                        }
                        Err(_) => journal = JournalStatus::Malformed,
                    }
                } else {
                    journal = JournalStatus::HashMismatch;
                }
            }
        }
        tracing::warn!(status = ?journal, "config.json.journal is inconsistent → using config.json");
    }

    match cfg_bytes {
        Some(b) => Ok(EffectiveConfig {
            map: parse_object(&b, &layout.config_file)?,
            source: ConfigSource::ConfigJson,
            journal,
            digest: sha256_bytes(&b),
        }),
        None => Ok(EffectiveConfig {
            map: JsonMap::new(),
            source: ConfigSource::Empty,
            journal,
            digest: String::new(),
        }),
    }
}

/// Combined digest of config + journal (changes when Claude writes either one).
pub fn live_digest(data_dir: &Path, layout: &MinimalLayout) -> String {
    let a = std::fs::read(join_rel(data_dir, &layout.config_file)).unwrap_or_default();
    let b = std::fs::read(join_rel(data_dir, &layout.config_journal)).unwrap_or_default();
    sha256_bytes(&[sha256_bytes(&a).as_bytes(), sha256_bytes(&b).as_bytes()].concat())
}

pub fn identity(map: &JsonMap, key: &str) -> Option<AccountUuid> {
    map.get(key)
        .and_then(Value::as_str)
        .and_then(AccountUuid::parse)
}

/// Get values via a dotted path ("bootSideSessions.accountUuid"). Arrays are traversed per element.
pub fn lookup<'a>(map: &'a JsonMap, path: &str) -> Vec<&'a Value> {
    let mut parts = path.split('.');
    let Some(first) = parts.next() else {
        return vec![];
    };
    let mut current: Vec<&Value> = map.get(first).into_iter().collect();
    for part in parts {
        let mut next = Vec::new();
        for v in current {
            match v {
                Value::Object(o) => next.extend(o.get(part)),
                Value::Array(a) => {
                    for item in a {
                        if let Value::Object(o) = item {
                            next.extend(o.get(part));
                        }
                    }
                }
                _ => {}
            }
        }
        current = next;
    }
    // Array at the end of the path: return its elements.
    current
        .into_iter()
        .flat_map(|v| match v {
            Value::Array(a) => a.iter().collect::<Vec<_>>(),
            other => vec![other],
        })
        .collect()
}

/// Account UUIDs that Claude itself wrote in the verification fields.
pub fn verify_uuids(map: &JsonMap, fields: &[String]) -> Vec<AccountUuid> {
    fields
        .iter()
        .flat_map(|f| lookup(map, f))
        .filter_map(Value::as_str)
        .filter_map(AccountUuid::parse)
        .collect()
}

/// Claude's quit record (`lastQuitCleanup`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuitCleanup {
    pub completed: Option<bool>,
    pub for_update: bool,
    pub quit_epoch_ms: Option<i64>,
    pub app_version: Option<String>,
}

pub fn quit_cleanup(map: &JsonMap, field: &str) -> Option<QuitCleanup> {
    let o = map.get(field)?.as_object()?;
    Some(QuitCleanup {
        completed: o.get("completed").and_then(Value::as_bool),
        for_update: o
            .get("for_update")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        quit_epoch_ms: o.get("quit_epoch_ms").and_then(Value::as_i64),
        app_version: o
            .get("quit_app_version")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// Extract the auth keys (opaque values, as is) from the config.
pub fn extract_auth(map: &JsonMap, keys: &[String]) -> JsonMap {
    let mut out = JsonMap::new();
    for k in keys {
        if let Some(v) = map.get(k) {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

/// Apply auth keys to `base`: keys present in `auth` are set (keeping their old position),
/// auth keys missing from `auth` are removed. Other keys are left untouched.
pub fn apply_auth(base: &mut JsonMap, keys: &[String], auth: &JsonMap) {
    for k in keys {
        match auth.get(k) {
            Some(v) => {
                base.insert(k.clone(), v.clone());
            }
            None => {
                base.shift_remove(k);
            }
        }
    }
}

/// Serialize like Claude does: tab indentation, no trailing newline.
pub fn to_claude_json(map: &JsonMap) -> Vec<u8> {
    let mut out = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    let mut ser = serde_json::Serializer::with_formatter(&mut out, fmt);
    serde::Serialize::serialize(map, &mut ser).expect("serializing a JSON map cannot fail");
    out
}

/// Write `config.json` atomically.
pub fn write_config(
    data_dir: &Path,
    layout: &MinimalLayout,
    map: &JsonMap,
) -> Result<(), VaultError> {
    let path = join_rel(data_dir, &layout.config_file);
    fsutil::write_atomic(&path, &to_claude_json(map)).map_err(|e| VaultError::io(&path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::AuthManifest;
    use serde_json::json;

    fn layout() -> MinimalLayout {
        AuthManifest::embedded().layouts[0].minimal.clone()
    }

    fn obj(v: Value) -> JsonMap {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn journal_valid_wins() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = to_claude_json(&obj(
            json!({"lastKnownAccountUuid": "11111111-1111-4111-8111-111111111111", "oauth:tokenCacheV2": "v10-old"}),
        ));
        std::fs::write(dir.path().join("config.json"), &cfg).unwrap();
        let body = to_claude_json(&obj(
            json!({"lastKnownAccountUuid": "11111111-1111-4111-8111-111111111111", "oauth:tokenCacheV2": "v10-new"}),
        ));
        std::fs::write(
            dir.path().join("config.json.journal"),
            build_journal(&body, &cfg),
        )
        .unwrap();

        let eff = read_effective(dir.path(), &layout()).unwrap();
        assert_eq!(eff.source, ConfigSource::Journal);
        assert_eq!(eff.journal, JournalStatus::Valid);
        assert_eq!(eff.map["oauth:tokenCacheV2"], "v10-new");
    }

    #[test]
    fn journal_mismatch_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = to_claude_json(&obj(json!({"oauth:tokenCacheV2": "v10-old"})));
        std::fs::write(dir.path().join("config.json"), &cfg).unwrap();
        let body = to_claude_json(&obj(json!({"oauth:tokenCacheV2": "v10-new"})));
        // wrong config hash: the journal was built for a different config
        std::fs::write(
            dir.path().join("config.json.journal"),
            build_journal(&body, b"lain"),
        )
        .unwrap();
        let eff = read_effective(dir.path(), &layout()).unwrap();
        assert_eq!(eff.source, ConfigSource::ConfigJson);
        assert_eq!(eff.journal, JournalStatus::HashMismatch);
        assert_eq!(eff.map["oauth:tokenCacheV2"], "v10-old");

        // body modified after the hash was computed
        let mut j = build_journal(&body, &cfg);
        j.push(b' ');
        std::fs::write(dir.path().join("config.json.journal"), j).unwrap();
        let eff = read_effective(dir.path(), &layout()).unwrap();
        assert_eq!(eff.journal, JournalStatus::HashMismatch);

        std::fs::write(
            dir.path().join("config.json.journal"),
            b"rusak tanpa newline",
        )
        .unwrap();
        let eff = read_effective(dir.path(), &layout()).unwrap();
        assert_eq!(eff.journal, JournalStatus::Malformed);
    }

    #[test]
    fn apply_auth_preserves_order_and_removes_missing() {
        let mut base = obj(json!({
            "a": 1,
            "oauth:tokenCache": "lama",
            "lastKnownAccountUuid": "u-lama",
            "z": 2,
            "oauth:tokenCacheV2": "lama2"
        }));
        let auth = obj(json!({"oauth:tokenCacheV2": "baru2", "lastKnownAccountUuid": "u-baru"}));
        apply_auth(&mut base, &layout().config_keys, &auth);
        let keys: Vec<_> = base.keys().cloned().collect();
        assert_eq!(
            keys,
            vec!["a", "lastKnownAccountUuid", "z", "oauth:tokenCacheV2"]
        );
        assert_eq!(base["lastKnownAccountUuid"], "u-baru");
    }

    #[test]
    fn lookup_and_verify() {
        let m = obj(json!({
            "bootSideSessions": {"accountUuid": "22222222-2222-4222-8222-222222222222", "supported": true},
            "list": [{"x": "a"}, {"x": "b"}]
        }));
        assert_eq!(lookup(&m, "list.x").len(), 2);
        let v = verify_uuids(&m, &["bootSideSessions.accountUuid".into()]);
        assert_eq!(v[0].as_str(), "22222222-2222-4222-8222-222222222222");
    }

    #[test]
    fn claude_json_format_uses_tabs_without_trailing_newline() {
        let bytes = to_claude_json(&obj(json!({"a": {"b": 1}})));
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "{\n\t\"a\": {\n\t\t\"b\": 1\n\t}\n}"
        );
    }

    #[test]
    fn quit_cleanup_parses() {
        let m = obj(
            json!({"lastQuitCleanup": {"completed": false, "for_update": true, "quit_epoch_ms": 5, "quit_app_version": "6.1.0"}}),
        );
        let q = quit_cleanup(&m, "lastQuitCleanup").unwrap();
        assert!(q.for_update);
        assert_eq!(q.completed, Some(false));
        assert_eq!(q.quit_epoch_ms, Some(5));
    }
}
