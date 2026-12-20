use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=linker.ld");
    println!(
        "cargo:rustc-link-arg-bin=bnix-kernel=-T{}/linker.ld",
        env!("CARGO_MANIFEST_DIR"),
    );

    println!("cargo:rustc-check-cfg=cfg(bnix_ap_native_deferred_write)");
    if env::var_os("CARGO_FEATURE_VM_TEST").is_none() {
        return;
    }
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_elf_fault)");
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_native_fault_ud)");
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_native_fault_pf)");
    println!("cargo:rerun-if-env-changed=BNIX_AP_ELF_FAULT_TEST");
    println!("cargo:rerun-if-env-changed=BNIX_AP_NATIVE_FAULT_TEST");
    build_probe("elf-probe", "bnix_elf_probe");
    let private_fault =
        env::var_os("BNIX_AP_ELF_FAULT_TEST").as_deref() == Some(std::ffi::OsStr::new("1"));
    if private_fault {
        println!("cargo:rustc-cfg=bnix_ap_elf_fault");
    }
    let native_fault = env::var("BNIX_AP_NATIVE_FAULT_TEST").ok();
    match native_fault.as_deref() {
        Some("ud") => println!("cargo:rustc-cfg=bnix_ap_native_fault_ud"),
        Some("pf") => {
            println!("cargo:rustc-cfg=bnix_ap_native_fault_pf");
            build_probe(
                "ap-native-page-fault-probe",
                "bnix_ap_native_page_fault_probe",
            );
        }
        None => {}
        Some(_) => panic!("unsupported ordinary AP fault profile"),
    }
    if private_fault || native_fault.as_deref() == Some("ud") {
        build_probe("ap-fault-probe", "bnix_ap_fault_probe");
    }
    println!("cargo:rustc-check-cfg=cfg(bnix_ap_native_timer)");
    println!("cargo:rerun-if-env-changed=BNIX_AP_NATIVE_TIMER_TEST");
    if env::var_os("BNIX_AP_NATIVE_TIMER_TEST").as_deref() == Some(std::ffi::OsStr::new("1")) {
        println!("cargo:rustc-cfg=bnix_ap_native_timer");
        build_probe("ap-native-timer-probe", "bnix_ap_native_timer_probe");
    }
    println!("cargo:rerun-if-env-changed=BNIX_AP_NATIVE_DEFERRED_WRITE_TEST");
    match env::var("BNIX_AP_NATIVE_DEFERRED_WRITE_TEST")
        .ok()
        .as_deref()
    {
        Some("valid" | "bad-address" | "bad-handle" | "cancel" | "multi") => {
            println!("cargo:rustc-cfg=bnix_ap_native_deferred_write");
            build_probe(
                "ap-native-deferred-write-probe",
                "bnix_ap_native_deferred_write_probe",
            );
        }
        None => {}
        Some(_) => panic!("unsupported ordinary AP deferred WRITE profile"),
    }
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
