fn main() {
    println!("cargo:rerun-if-changed=artwork/opaca-ink-ribbon-green.png");
    println!("cargo:rerun-if-changed=tools/icons.py");
    let result = std::process::Command::new("python3")
        .arg("tools/icons.py")
        .arg(std::env::var_os("OUT_DIR").unwrap())
        .status()
        .expect("Python 3 is required to build the icons");
    assert!(result.success(), "Could not build Opaca icons");

    println!("cargo:rerun-if-changed=src/jpeg_check.c");
    println!("cargo:rerun-if-env-changed=U");
    let mut build = cc::Build::new();
    // In the prepared workspace the Ubuntu development headers are unpacked locally.
    if let Some(root) = std::env::var_os("U") {
        let include = std::path::PathBuf::from(root).join("include");
        build
            .include(include.join("x86_64-linux-gnu"))
            .include(include);
    }
    build.file("src/jpeg_check.c").compile("jpeg_check");
    println!("cargo:rustc-link-lib=jpeg");
}
