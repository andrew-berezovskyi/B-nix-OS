fn main() {
    println!("cargo:rerun-if-changed=../linker.ld");
    println!(
        "cargo:rustc-link-arg-bin=bnix-init=-T{}/../linker.ld",
        env!("CARGO_MANIFEST_DIR")
    );
    println!("cargo:rustc-link-arg-bin=bnix-init=--build-id=none");
    println!("cargo:rustc-link-arg-bin=bnix-init=--strip-all");
}
