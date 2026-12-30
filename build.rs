fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let host = std::env::var("HOST").unwrap_or_default();
    // Embed the app icon into both microphone-utilities.exe and mu-setup.exe.
    // Windows release builds run on a Windows host with the resource compiler
    // available; cross-target source checks from Linux skip resource linking.
    if target_os == "windows" && host.contains("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        let version = env!("CARGO_PKG_VERSION");
        res.set("ProductName", "Microphone Utilities");
        res.set("FileDescription", "Microphone Utilities");
        res.set("CompanyName", "VarishVJ");
        res.set("LegalCopyright", "Copyright (C) 2026 VarishVJ");
        res.set("FileVersion", version);
        res.set("ProductVersion", version);
        res.compile().expect("failed to compile Windows icon resource");
    }
}
