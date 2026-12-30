fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=tauri.conf.json");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        let windows =
            tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
        let attrs = tauri_build::Attributes::new().windows_attributes(windows);
        if let Err(err) = tauri_build::try_build(attrs) {
            panic!("failed to run tauri_build for Windows target: {err}");
        }
    } else if let Err(err) = tauri_build::try_build(tauri_build::Attributes::new()) {
        panic!("failed to run tauri_build: {err}");
    }
}
