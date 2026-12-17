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
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_elf_fault)");
    build_probe("elf-probe", "bnix_elf_probe");
    if env::var_os("BNIX_AP_ELF_FAULT_TEST").as_deref() == Some(std::ffi::OsStr::new("1")) {
        println!("cargo:rustc-cfg=bnix_ap_elf_fault");
        build_probe("ap-fault-probe", "bnix_ap_fault_probe");
    }
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_FAULT_TEST");
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_elf_timer)");
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_TIMER_TEST");
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_DETACH_TEST");
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_INTERLEAVE_TEST");
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_CONCURRENT_TEST");
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_elf_ipc)");
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_IPC_TEST");
    if env::var_os("BNIX_AP_ELF_IPC_TEST").as_deref() == Some(std::ffi::OsStr::new("1")) {
        println!("cargo:rustc-cfg=bnix_ap_elf_ipc");
        build_probe("ap-ipc-probe", "bnix_ap_ipc_probe");
    }
    if [
        "BNIX_AP_ELF_TIMER_TEST",
        "BNIX_AP_ELF_DETACH_TEST",
        "BNIX_AP_ELF_INTERLEAVE_TEST",
        "BNIX_AP_ELF_CONCURRENT_TEST",
    ]
    .iter()
    .any(|key| env::var_os(key).as_deref() == Some(std::ffi::OsStr::new("1")))
    {
        println!("cargo:rustc-cfg=bnix_ap_elf_timer");
        build_probe("ap-timer-probe", "bnix_ap_timer_probe");
    }
}

fn build_probe(program: &str, crate_name: &str) {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../userspace")
        .join(program);
    for file in ["main.rs", "../linker.ld"] {
        println!("cargo:rerun-if-changed={}", source.join(file).display());
    }
    let executable =
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join(format!("{program}.elf"));
    let status = Command::new(env::var_os("RUSTC").expect("RUSTC"))
        .current_dir(source)
        .args([
            "--edition=2024",
            "--crate-name",
            crate_name,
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
