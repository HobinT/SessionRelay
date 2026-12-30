use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");

    #[cfg(windows)]
    {
        // GNU windres (used by the GNU Rust toolchain) cannot open resources from
        // a path containing non-ASCII characters. The workspace path is often
        // Chinese, so stage the ICO under OUT_DIR (normally an ASCII build path)
        // and give that path to tauri-build for the Windows resource step.
        if let Ok(out_dir) = std::env::var("OUT_DIR") {
            if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
                let icon = PathBuf::from(manifest_dir).join("icons").join("icon.ico");
                let staged = PathBuf::from(out_dir).join("sessionrelay-icon.ico");
                if staged.to_string_lossy().is_ascii() && std::fs::copy(&icon, &staged).is_ok() {
                    let attributes = tauri_build::Attributes::new().windows_attributes(
                        tauri_build::WindowsAttributes::new().window_icon_path(staged),
                    );
                    tauri_build::try_build(attributes).expect("failed to run tauri-build");
                    return;
                }
            }
        }
    }

    tauri_build::build()
}
