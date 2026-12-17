fn main() {
    // Android 15+ devices may use 16 KiB memory pages. Link the native library
    // with a matching page size so it loads on both 4 KiB and 16 KiB kernels.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        println!("cargo:rustc-link-arg=-Wl,-z,common-page-size=16384");
    }
    tauri_build::build()
}
