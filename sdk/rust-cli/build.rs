use std::path::Path;

fn main() {
    if std::env::var("TARGET").as_deref() != Ok("x86_64-unknown-none") {
        return;
    }
    let linker = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../userspace/linker.ld");
    println!("cargo:rerun-if-changed={}", linker.display());
    println!("cargo:rustc-link-arg-bin=hello-bnix=-T{}", linker.display());
    println!("cargo:rustc-link-arg-bin=hello-bnix=--build-id=none");
    println!("cargo:rustc-link-arg-bin=hello-bnix=--strip-all");
}
