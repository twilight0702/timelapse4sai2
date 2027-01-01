fn main() {
    println!("cargo:rerun-if-changed=resources/windows.manifest");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("resources/windows.manifest");
        for (feature, bin) in [("GUI", "timelapse4sai2-gui"), ("TUI", "sai2-launcher")] {
            if std::env::var_os(format!("CARGO_FEATURE_{feature}")).is_some() {
                println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:EMBED");
                println!(
                    "cargo:rustc-link-arg-bin={bin}=/MANIFESTINPUT:{}",
                    manifest.display()
                );
            }
        }
    }
}
