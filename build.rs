//! Build script for embedding Windows application icon and metadata resources.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/windows/AppIcon.ico");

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
