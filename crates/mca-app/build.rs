//! Windows only:
//! - 8 MB main thread stack. GPUI lays out the element tree recursively on the main thread,
//!   and a debug build can exceed MSVC's default stack (1 MB) when the account editor and
//!   its advanced section are open.
//! - The app icon and version info are embedded in `mca-app.exe` (Explorer, Start menu,
//!   taskbar, window).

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
            "Unofficial app, not affiliated with Anthropic.",
        );
    if let Err(e) = res.compile() {
        panic!("failed to embed the Windows icon ({icon}): {e}");
    }
}
