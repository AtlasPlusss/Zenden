fn main() {
    // Android 15+ devices may use 16 KB memory pages; NDK 27 links for 4 KB by default.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-z,max-page-size=16384");
    }
    tauri_build::build();
}
