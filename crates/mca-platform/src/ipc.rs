//! Single instance + app ↔ CLI IPC over a local socket (`interprocess`).
//! Named pipe on Windows, unix socket on macOS. The name is unique per user.

use std::io::{BufRead, BufReader, Write};

use interprocess::local_socket::{
    GenericNamespaced, Listener, ListenerOptions, Stream, prelude::*,
};
use mca_core::ipc::{Envelope, Request, Response, parse_response};
use sha2::Digest;

fn socket_name() -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let root = crate::paths::app_paths().root;
    let h = sha2::Sha256::digest(format!("{user}|{}", root.display()).as_bytes());
    format!("mca-{}.sock", &hex::encode(h)[..12])
}

/// The GUI's IPC server. `None` if another instance already holds this name.
pub struct IpcServer {
    listener: Listener,
}

impl IpcServer {
    /// `overwrite`: remove a stale socket (unix) — only when `send` has already confirmed
    /// that no instance is listening.
    pub fn bind(overwrite: bool) -> std::io::Result<Option<Self>> {
        let name = socket_name().to_ns_name::<GenericNamespaced>()?;
        match ListenerOptions::new()
            .name(name)
            .try_overwrite(overwrite)
            .create_sync()
        {
            Ok(listener) => Ok(Some(IpcServer { listener })),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Serve connections on the calling thread (blocking). `handle` receives the request and
    /// a function for sending responses (may be called repeatedly for progress).
    pub fn serve(self, mut handle: impl FnMut(Request, &mut dyn FnMut(Response))) {
        for conn in self.listener.incoming().filter_map(Result::ok) {
            let mut reader = BufReader::new(conn);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let stream = reader.get_mut();
            let mut send = |r: Response| {
                let _ = stream.write_all(Envelope::new(r).to_line().as_bytes());
                let _ = stream.flush();
            };
            match mca_core::ipc::parse_request(&line) {
                Ok(req) => handle(req, &mut send),
                Err(e) => send(Response::Error { message: e }),
            }
        }
    }
}

/// Send a request to the running GUI. `Ok(None)` if the GUI is not running.
/// `on_response` is called for every response line until the connection is closed.
pub fn send(req: Request, mut on_response: impl FnMut(Response)) -> std::io::Result<Option<()>> {
    let name = socket_name().to_ns_name::<GenericNamespaced>()?;
    let mut stream = match Stream::connect(name) {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    stream.write_all(Envelope::new(req).to_line().as_bytes())?;
    stream.flush()?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        match parse_response(&line) {
            Ok(r) => {
                let done = matches!(
                    r,
                    Response::Done { .. }
                        | Response::Error { .. }
                        | Response::Ok
                        | Response::Status { .. }
                );
                on_response(r);
                if done {
                    break;
                }
            }
            Err(e) => on_response(Response::Error { message: e }),
        }
    }
    Ok(Some(()))
}
