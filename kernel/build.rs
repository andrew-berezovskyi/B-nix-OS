fn main() {
    println!("cargo:rerun-if-changed=linker.ld");
    println!(
        "cargo:rustc-link-arg-bin=bnix-kernel=-T{}/linker.ld",
        env!("CARGO_MANIFEST_DIR"),
    );
}
