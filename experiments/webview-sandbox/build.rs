fn main() {
    // Generate a tiny test-only icon in Cargo's build directory.
    let icon: [u8; 70] = [
        0, 0, 1, 0, 1, 0,
        1, 1, 0, 0, 1, 0, 32, 0, 48, 0, 0, 0, 22, 0, 0, 0,
        40, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 32, 0,
        0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0,
        0, 128, 255, 255, 0, 0, 0, 0,
    ];
    let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("probe.ico");
    std::fs::write(&path, icon).expect("write test icon");
    let attributes = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new().window_icon_path(path));
    tauri_build::try_build(attributes).expect("prepare Tauri experiment");
}
