//! Protokol IPC app ↔ CLI (§15): JSON lines berversi. Tidak ada perintah yang menerima path bebas.

use serde::{Deserialize, Serialize};

use crate::model::ProfileId;

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// Tampilkan jendela utama (instance kedua GUI).
    Show,
    /// Tampilkan quick switcher.
    QuickSwitcher,
    /// Switch ke profil; progres dikirim sebagai `Progress` lalu `Done`/`Error`.
    Switch {
        profile_id: ProfileId,
    },
    Status,
    /// Muat ulang profil/settings dari disk (setelah CLI mengubahnya).
    Reload,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Progress {
        step: String,
    },
    Warning {
        message: String,
    },
    Done {
        message: String,
    },
    Error {
        message: String,
    },
    Status {
        active: Option<ProfileId>,
        running: bool,
        busy: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope<T> {
    pub v: u32,
    #[serde(flatten)]
    pub body: T,
}

impl<T: Serialize> Envelope<T> {
    pub fn new(body: T) -> Self {
        Envelope {
            v: PROTOCOL_VERSION,
            body,
        }
    }

    pub fn to_line(&self) -> String {
        let mut s = serde_json::to_string(self).expect("IPC serialisasi");
        s.push('\n');
        s
    }
}

pub fn parse_request(line: &str) -> Result<Request, String> {
    let env: Envelope<Request> = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
    if env.v != PROTOCOL_VERSION {
        return Err(format!("versi protokol {} tidak didukung", env.v));
    }
    Ok(env.body)
}

pub fn parse_response(line: &str) -> Result<Response, String> {
    let env: Envelope<Response> = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
    Ok(env.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let id = ProfileId::new();
        let line = Envelope::new(Request::Switch { profile_id: id }).to_line();
        assert!(line.starts_with("{\"v\":1,\"cmd\":\"switch\""));
        assert_eq!(
            parse_request(&line).unwrap(),
            Request::Switch { profile_id: id }
        );
        assert!(parse_request("{\"v\":2,\"cmd\":\"show\"}").is_err());
        let r = Envelope::new(Response::Done {
            message: "ok".into(),
        })
        .to_line();
        assert_eq!(
            parse_response(&r).unwrap(),
            Response::Done {
                message: "ok".into()
            }
        );
    }
}
