//! Khusus Windows:
//! - Stack main thread 8 MB. GPUI menata pohon elemen secara rekursif di main thread,
//!   dan build debug bisa melewati stack bawaan MSVC (1 MB) saat editor akun dan
//!   bagian lanjutannya terbuka.
//! - Ikon aplikasi dan info versi ditanam di `mca-app.exe` (Explorer, Start menu,
//!   taskbar, jendela).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.ends_with("windows-msvc") {
        return;
    }
    println!("cargo:rustc-link-arg-bins=/STACK:8388608");

    let icon = "../../assets/icons/app.ico";
    println!("cargo:rerun-if-changed={icon}");
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon)
        .set("ProductName", "Multi Account Claude")
        .set("FileDescription", "Multi Account Claude")
        .set("CompanyName", "Okky Roy Dirgantara")
        .set(
            "LegalCopyright",
            "Aplikasi tidak resmi, tidak berafiliasi dengan Anthropic.",
        );
    if let Err(e) = res.compile() {
        panic!("gagal menanam ikon Windows ({icon}): {e}");
    }
}
