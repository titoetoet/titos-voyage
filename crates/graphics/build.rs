use std::env;

// Titos only links two C libraries, FreeType and HarfBuzz (see `font/freetype_sys.rs`
// and `font/harfbuzz_sys.rs`). Images are decoded in Rust.
fn main() {
    let target = env::var("TARGET").unwrap();

    // Cross-compiling for the Kindle: hard-float firmware (>= 5.16.3) uses the prebuilt armhf
    // libraries from the repository's `libs/`; the Oasis 2's soft-float firmware (5.16.2.1.1)
    // those of `libs-softfloat/` (deploy/build-softfloat-libs.sh). Cargo passes this search path
    // on to every binary that depends on this crate (Titos and all the apps), so they need no
    // build script of their own.
    let dir = if target.starts_with("arm-unknown-linux-gnueabihf") {
        Some("../../libs")
    } else if target.starts_with("armv7-unknown-linux-gnueabi") {
        Some("../../libs-softfloat")
    } else {
        None
    };
    if let Some(dir) = dir {
        let libs = std::path::Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join(dir);
        println!("cargo:rustc-link-search={}", libs.display());
    }
    // On the host (tests, emulator), the system libraries are used.

    println!("cargo:rerun-if-changed=build.rs");
}
