fn main() {
    println!("cargo:rerun-if-changed=pipmenu.ico");
    println!("cargo:rerun-if-changed=pipmenu.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("pipmenu.ico");
        res.set_manifest_file("pipmenu.manifest");
        res.set("ProductName", "PIP MENU");
        res.set("FileDescription", "PIP MENU - Liquid Glass desktop right-click menu");
        res.set("LegalCopyright", "GPL-3.0");
        // Fail hard: shipping without icon/manifest breaks DPI + tray icon.
        res.compile().expect("resource embedding (icon/manifest) failed");
    }
}
