//! Single instance + IPC app ↔ CLI lewat local socket (`interprocess`).
//! Named pipe di Windows, unix socket di macOS. Nama unik per user.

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

/// Server IPC milik GUI. `None` bila instance lain sudah memegang nama ini.
pub struct IpcServer {
    listener: Listener,
}

impl IpcServer {
    /// `overwrite`: hapus socket basi (unix) — hanya bila `send` sudah memastikan
    /// tidak ada instance yang mendengarkan.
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

    /// Layani koneksi di thread pemanggil (blocking). `handle` menerima request dan
    /// fungsi untuk mengirim respons (boleh dipanggil berkali-kali untuk progres).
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

/// Kirim request ke GUI yang sedang berjalan. `Ok(None)` bila GUI tidak berjalan.
/// `on_response` dipanggil untuk setiap baris respons sampai koneksi ditutup.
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
