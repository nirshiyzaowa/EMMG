//! Build script for embedding Windows application icon and metadata resources.
//!
//! `winresource` is declared under `[target.'cfg(target_os = "windows")'.build-dependencies]`
//! to match `gpui`'s native-build convention, so resource embedding runs on native Windows builds.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/windows/AppIcon.ico");

    #[cfg(target_os = "windows")]
    embed_windows_resources();
}

#[cfg(target_os = "windows")]
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // GPUI loads the window/taskbar icon from integer resource ID 1
        // (`LoadImageW(..., PCWSTR(1 as _), IMAGE_ICON, ...)`).
        res.set_icon_with_id("assets/windows/AppIcon.ico", "1");
        res.set("ProductName", "Even More Music Games");
        res.set("FileDescription", "Even More Music Games (EMMG)");
        if let Err(err) = res.compile() {
            panic!("Failed to compile Windows icon resource: {err}");
        }
    }
}
