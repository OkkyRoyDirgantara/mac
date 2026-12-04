//! Utilitas file: penulisan atomik, salin dengan fsync, hash.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Tulis file secara atomik: temp di folder yang sama → fsync → rename → fsync folder.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = parent_dir(path)?;
    fs::create_dir_all(&dir)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".mca-tmp-")
        .tempfile_in(&dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    sync_dir(&dir);
    Ok(())
}

/// Salin file secara atomik (streaming) ke `dst`.
pub fn copy_atomic(src: &Path, dst: &Path) -> io::Result<u64> {
    let dir = parent_dir(dst)?;
    fs::create_dir_all(&dir)?;
    let mut input = File::open(src)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".mca-tmp-")
        .tempfile_in(&dir)?;
    let n = io::copy(&mut input, tmp.as_file_mut())?;
    tmp.as_file().sync_all()?;
    tmp.persist(dst).map_err(|e| e.error)?;
    sync_dir(&dir);
    Ok(n)
}

/// Salin folder secara rekursif (file disalin dengan fsync). `dst` dibuat bila belum ada.
pub fn copy_dir(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir(&from, &to)?;
        } else if ty.is_file() {
            copy_atomic(&from, &to)?;
        }
        // symlink & lainnya diabaikan: data dir Claude tidak memakainya.
    }
    Ok(())
}

/// Ganti isi folder `dst` dengan salinan `src` (hapus dulu yang lama).
pub fn replace_dir(src: &Path, dst: &Path) -> io::Result<()> {
    remove_dir_if_exists(dst)?;
    copy_dir(src, dst)
}

pub fn remove_file_if_exists(path: &Path) -> io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn remove_dir_if_exists(path: &Path) -> io::Result<bool> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// SHA-256 isi file (hex).
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Ukuran file; `None` bila tidak ada.
pub fn file_len(path: &Path) -> io::Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(m) => Ok(Some(m.len())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Gabungkan path relatif bergaya manifest ("Network/Cookies") ke folder dasar.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        p.push(part);
    }
    p
}

/// Bandingkan dua path secara longgar (case-insensitive di Windows, separator dinormalisasi).
pub fn same_path(a: &Path, b: &Path) -> bool {
    normalize_for_compare(a) == normalize_for_compare(b)
}

pub fn normalize_for_compare(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

fn parent_dir(path: &Path) -> io::Result<PathBuf> {
    path.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path tanpa folder induk"))
}

/// fsync folder agar rename tahan crash (POSIX). Di Windows tidak tersedia; NTFS
/// men-journal metadata sendiri.
pub fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(f) = File::open(dir) {
            let _ = f.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
}

/// Batasi izin folder app ke user saat ini (macOS/Linux: 0700). Di Windows,
/// `%LOCALAPPDATA%` sudah hanya bisa diakses user + SYSTEM + Administrators.
pub fn restrict_to_user(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_existing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        // tidak ada file temp tersisa
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn join_rel_uses_native_separator() {
        let p = join_rel(Path::new("base"), "Network/Cookies");
        assert_eq!(p, Path::new("base").join("Network").join("Cookies"));
    }

    #[test]
    fn same_path_is_lenient() {
        assert!(same_path(Path::new("C:/A/b/"), Path::new("C:/A/b")));
        #[cfg(windows)]
        assert!(same_path(Path::new(r"C:\Users\X"), Path::new("c:/users/x")));
    }
}
