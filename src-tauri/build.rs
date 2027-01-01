fn main() {
    // whisper.cpp は、古い macOS に無い機能を使う前に OS の版を確かめる。その判定に使う clang の部品をつなぐ
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        if let Ok(out) = std::process::Command::new("clang").arg("--print-runtime-dir").output() {
            let lib = std::path::Path::new(String::from_utf8_lossy(&out.stdout).trim()).join("libclang_rt.osx.a");
            if lib.exists() {
                println!("cargo:rustc-link-arg-bins={}", lib.display());
            }
        }
    }
    tauri_build::build()
}
