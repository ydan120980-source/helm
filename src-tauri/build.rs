fn main() {
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    let icon_path = std::env::var_os("OUT_DIR")
        .map(std::path::PathBuf::from)
        .map(|out| out.join("icon.ico"))
        .and_then(|staged| {
            std::fs::copy("../assets/icon.ico", &staged)
                .ok()
                .map(|_| staged)
        })
        .unwrap_or_else(|| std::path::PathBuf::from("../assets/icon.ico"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(
        tauri_build::WindowsAttributes::new().window_icon_path(icon_path),
    ))
    .unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });
}
