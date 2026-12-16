use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=linker.ld");
    println!(
        "cargo:rustc-link-arg-bin=bnix-kernel=-T{}/linker.ld",
        env!("CARGO_MANIFEST_DIR"),
    );

    if env::var_os("CARGO_FEATURE_VM_TEST").is_none() {
        return;
    }
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../userspace/elf-probe");
    for file in ["main.rs", "../linker.ld"] {
        println!("cargo:rerun-if-changed={}", source.join(file).display());
    }
    let executable = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("elf-probe.elf");
    let status = Command::new(env::var_os("RUSTC").expect("RUSTC"))
        .current_dir(source)
        .args([
            "--edition=2024",
            "--crate-name=bnix_elf_probe",
            "--target=x86_64-unknown-none",
            "-Cpanic=abort",
            "-Copt-level=s",
            "-Crelocation-model=static",
            "-Cstrip=symbols",
            "-Clink-arg=-T../linker.ld",
            "-Clink-arg=--build-id=none",
            "main.rs",
            "-o",
        ])
        .arg(executable)
        .status()
        .expect("launch pinned rustc for native ELF probe");
    assert!(status.success(), "link native ELF probe");
}
