use std::fmt::Write;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=ZENDEN_DISPLAY_DRIVER");
    println!("cargo:rerun-if-env-changed=ZENDEN_TEST_DRIVER");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Hybrid laptops expose NVENC only to processes that opt in to the NVIDIA GPU.
        for bin in ["zenden", "zenden-hwcodec"] {
            println!("cargo:rustc-link-arg-bin={bin}=/EXPORT:NvOptimusEnablement,DATA");
            println!("cargo:rustc-link-arg-bin={bin}=/NOEXP");
            println!("cargo:rustc-link-arg-bin={bin}=/NOIMPLIB");
        }
    }
    let path = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"))
        .join("test_driver.rs");
    let mut files = String::from("pub(super) static DRIVER: &[(&str, &[u8])] = &[\n");
    let package = std::env::var_os("ZENDEN_DISPLAY_DRIVER")
        .or_else(|| std::env::var_os("ZENDEN_TEST_DRIVER"));
    if let Some(directory) = package {
        let directory = PathBuf::from(directory);
        for name in [
            "IddSampleDriver.inf",
            "IddSampleDriver.dll",
            "iddsampledriver.cat",
            "LICENSE",
        ] {
            let file = directory
                .join(name)
                .canonicalize()
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            println!("cargo:rerun-if-changed={}", file.display());
            writeln!(
                files,
                "    ({name:?}, include_bytes!({:?})),",
                file.to_str().expect("Unicode driver path")
            )
            .expect("write driver entry");
        }
    }
    files.push_str("];\n");
    std::fs::write(path, files).expect("write test driver metadata");
}
