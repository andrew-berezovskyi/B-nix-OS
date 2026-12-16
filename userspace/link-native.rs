fn main() {
    let binary = env!("CARGO_PKG_NAME");
    println!("cargo:rerun-if-changed=../linker.ld");
    println!(
        "cargo:rustc-link-arg-bin={binary}=-T{}/../linker.ld",
        env!("CARGO_MANIFEST_DIR")
    );
    println!("cargo:rustc-link-arg-bin={binary}=--build-id=none");
    println!("cargo:rustc-link-arg-bin={binary}=--strip-all");
}
