use std::path::Path;

fn main() {
    if std::env::var("TARGET").as_deref() != Ok("x86_64-unknown-none")
        || std::env::var_os("CARGO_FEATURE_NATIVE").is_none()
    {
        return;
    }
    let linker = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../userspace/linker.ld");
    println!("cargo:rerun-if-changed={}", linker.display());
    println!(
        "cargo:rustc-link-arg-bin=bnix-sdk-ui-native=-T{}",
        linker.display()
    );
    println!("cargo:rustc-link-arg-bin=bnix-sdk-ui-native=--build-id=none");
    println!("cargo:rustc-link-arg-bin=bnix-sdk-ui-native=--strip-all");
}
