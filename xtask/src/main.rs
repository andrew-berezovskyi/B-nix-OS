use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod desktop_preview;
mod installer_gpt;
#[cfg(target_os = "linux")]
mod root_check;
mod vm;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const LIMINE_REF: &str = "e0e61c946933696453f591da525ab1f8a66a553d";
const LIMINE_HASHES: &str = include_str!("../../boot/limine.sha256");

fn main() -> ExitCode {
    if let Err(error) = dispatch() {
        eprintln!("xtask: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn dispatch() -> Result {
    let args: Vec<_> = env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["doctor"] => doctor(),
        ["fetch"] => verify_limine(true),
        ["build"] => vm::build(vm::Profile::Normal).map(|_| ()),
        ["image"] => vm::image(vm::Profile::Normal).map(|_| ()),
        ["desktop-preview", output] => desktop_preview::run(Path::new(output)),
        ["desktop-live"] => desktop_preview::live::serve(0, "720p", "en"),
        ["desktop-live", port] => desktop_preview::live::serve(port.parse()?, "720p", "en"),
        ["desktop-live", port, size, language] => {
            desktop_preview::live::serve(port.parse()?, size, language)
        }
        ["desktop-capture", output] | ["desktop-capture", output, "en"] => {
            desktop_preview::live::capture(Path::new(output), false)
        }
        ["desktop-capture", output, "uk"] => desktop_preview::live::capture(Path::new(output), true),
        ["installer-preview", output] => desktop_preview::live::installer::capture(Path::new(output)),
        ["uefi-disk-smoke", disk, output] => {
            vm::production::disk_smoke(Path::new(disk), Path::new(output))
        }
        ["sdk-cli-smoke", executable, output] => {
            vm::production::sdk_smoke(
                Path::new(executable),
                Path::new(output),
                vm::production::SdkExample::Cli,
            )
        }
        ["sdk-ui-smoke", executable, output] => {
            vm::production::sdk_smoke(
                Path::new(executable),
                Path::new(output),
                vm::production::SdkExample::Ui,
            )
        }
        ["installer-gpt-fixture", image] => {
            installer_gpt::export(Path::new(image), installer_gpt::Profile::Reference)
        }
        ["installer-gpt-fixture", image, "boot"] => {
            installer_gpt::export(Path::new(image), installer_gpt::Profile::Boot)
        }
        ["store-preview", output, theme, language, query, manifests @ ..] => {
            desktop_preview::store::run(Path::new(output), theme, language, query, manifests)
        }
        #[cfg(target_os = "linux")]
        ["root-check", image, sector, partition_id, volume_id] => {
            root_check::run(Path::new(image), sector.parse()?, partition_id, volume_id)
        }
        ["run"] => vm::run_kernel(1024, 1),
        ["run", "--memory", memory, "--cpus", cpus] => vm::run_kernel(memory.parse()?, cpus.parse()?),
        ["test"] => {
            vm::test(true, true)?;
            vm::test_memory(&[256, 1024])?;
            vm::test_paging()?;
            vm::test_heap()?;
            vm::test_userspace()?;
            vm::test_syscalls()?;
            vm::test_elf()?;
            vm::test_initramfs()?;
            vm::test_extended_state()?;
            vm::test_nested_syscall()?;
            vm::test_pci()?;
            vm::test_pci_hotplug()?;
            vm::test_pci_assign()?;
            vm::test_scoped_mmio()?;
            vm::test_display()?;
            vm::test_virtio_mmio()?;
            vm::test_virtio_read()?;
            vm::test_virtio_gpt()?;
            vm::test_virtio_fat32()?;
            vm::test_virtio_flush()?;
            vm::test_virtio_write()?;
            vm::test_virtio_root()?;
            vm::test_virtio_root_commit()?;
            vm::test_virtio_volume()?;
            vm::test_virtio_inventory()?;
            vm::test_virtio_replacement()?;
            vm::test_virtio_namespace_edit()?;
            vm::test_virtio_write_at()?;
            vm::test_virtio_file()?;
            vm::test_smp()?;
            vm::test_smp_lock()?;
            vm::test_smp_allocator()?;
            vm::test_smp_ipc()?;
            vm::test_apic_ipi()?;
            vm::test_apic_tlb()?;
            vm::test_apic_tlb_range()?;
            vm::test_ap_ring3()?;
            vm::test_ap_queue()?;
            vm::test_ap_stress()?;
            vm::test_ap_wake()?;
            vm::test_ap_owner()?;
            vm::test_ap_syscall()?;
            vm::test_ap_elf(vm::ApElfMode::Single)?;
            vm::test_ap_elf(vm::ApElfMode::Wake)?;
            vm::test_ap_elf(vm::ApElfMode::Fault)?;
            vm::test_ap_elf(vm::ApElfMode::Timer)?;
            vm::test_ap_elf(vm::ApElfMode::Detach)?;
            vm::test_ap_elf(vm::ApElfMode::Interleave)?;
            vm::test_ap_elf(vm::ApElfMode::Concurrent)?;
            vm::test_ap_elf(vm::ApElfMode::IpcReceive)?;
            vm::test_ap_elf(vm::ApElfMode::NativeContext)?;
            vm::test_ap_elf(vm::ApElfMode::NativeInvalidOpcode)?;
            vm::test_ap_elf(vm::ApElfMode::NativePageFault)?;
            vm::test_shell()?;
            vm::test_scheduler()?;
            vm::test_wakeup()?;
            vm::test_sleep()?;
            vm::production::smoke()?;
            vm::production::apic_refusal()?;
            vm::production::supervision()?;
            vm::production::native_sleep()?;
            vm::production::native_sleep_cancel()?;
            vm::production::native_yield()?;
            vm::production::native_ipc_wake()?;
            vm::test_lifecycle()?;
            vm::test_wait()?;
            vm::test_console_read()?;
            vm::test_ipc()?;
            vm::test_spawn()?;
            vm::test_spawn_args()?;
            vm::test_vfs()
        }
        ["test", "--suite", "boot"] => vm::test(true, false),
        ["test", "--suite", "exceptions"] => vm::test(false, true),
        ["test", "--suite", "memory"] => vm::test_memory(&[256, 1024, 6144]),
        ["test", "--suite", "memory-high"] => vm::test_memory(&[6144]),
        ["test", "--suite", "paging"] => vm::test_paging(),
        ["test", "--suite", "heap"] => vm::test_heap(),
        ["test", "--suite", "userspace"] => vm::test_userspace(),
        ["test", "--suite", "syscalls"] => vm::test_syscalls(),
        ["test", "--suite", "elf"] => vm::test_elf(),
        ["test", "--suite", "initramfs"] => vm::test_initramfs(),
        ["test", "--suite", "extended-state"] => vm::test_extended_state(),
        ["test", "--suite", "nested-syscall"] => vm::test_nested_syscall(),
        ["test", "--suite", "smp"] => vm::test_smp(),
        ["test", "--suite", "smp-lock"] => vm::test_smp_lock(),
        ["test", "--suite", "smp-alloc"] => vm::test_smp_allocator(),
        ["test", "--suite", "smp-ipc"] => vm::test_smp_ipc(),
        ["test", "--suite", "apic-ipi"] => vm::test_apic_ipi(),
        ["test", "--suite", "apic-tlb"] => vm::test_apic_tlb(),
        ["test", "--suite", "apic-tlb-range"] => vm::test_apic_tlb_range(),
        ["test", "--suite", "ap-ring3"] => vm::test_ap_ring3(),
        ["test", "--suite", "ap-queue"] => vm::test_ap_queue(),
        ["test", "--suite", "ap-stress"] => vm::test_ap_stress(),
        ["test", "--suite", "ap-wake"] => vm::test_ap_wake(),
        ["test", "--suite", "ap-owner"] => vm::test_ap_owner(),
        ["test", "--suite", "ap-syscall"] => vm::test_ap_syscall(),
        ["test", "--suite", "ap-elf"] => vm::test_ap_elf(vm::ApElfMode::Single),
        ["test", "--suite", "ap-elf-wake"] => vm::test_ap_elf(vm::ApElfMode::Wake),
        ["test", "--suite", "ap-elf-fault"] => vm::test_ap_elf(vm::ApElfMode::Fault),
        ["test", "--suite", "ap-elf-timer"] => vm::test_ap_elf(vm::ApElfMode::Timer),
        ["test", "--suite", "ap-elf-detach"] => vm::test_ap_elf(vm::ApElfMode::Detach),
        ["test", "--suite", "ap-elf-interleave"] => vm::test_ap_elf(vm::ApElfMode::Interleave),
        ["test", "--suite", "ap-elf-concurrent"] => vm::test_ap_elf(vm::ApElfMode::Concurrent),
        ["test", "--suite", "ap-elf-ipc"] => vm::test_ap_elf(vm::ApElfMode::IpcReceive),
        ["test", "--suite", "ap-native-context"] => vm::test_ap_elf(vm::ApElfMode::NativeContext),
        ["test", "--suite", "ap-native-ud"] => vm::test_ap_elf(vm::ApElfMode::NativeInvalidOpcode),
        ["test", "--suite", "ap-native-pf"] => vm::test_ap_elf(vm::ApElfMode::NativePageFault),
        ["test", "--suite", "vfs"] => vm::test_vfs(),
        ["test", "--suite", "pci"] => vm::test_pci(),
        ["test", "--suite", "pci-hotplug"] => vm::test_pci_hotplug(),
        ["test", "--suite", "pci-assign"] => vm::test_pci_assign(),
        ["test", "--suite", "virtio-mmio"] => vm::test_virtio_mmio(),
        ["test", "--suite", "virtio-read"] => vm::test_virtio_read(),
        ["test", "--suite", "virtio-gpt"] => vm::test_virtio_gpt(),
        ["test", "--suite", "virtio-fat32"] => vm::test_virtio_fat32(),
        ["test", "--suite", "virtio-flush"] => vm::test_virtio_flush(),
        ["test", "--suite", "virtio-write"] => vm::test_virtio_write(),
        ["test", "--suite", "virtio-root"] => vm::test_virtio_root(),
        ["test", "--suite", "virtio-root-commit"] => vm::test_virtio_root_commit(),
        ["test", "--suite", "virtio-volume"] => vm::test_virtio_volume(),
        ["test", "--suite", "virtio-inventory"] => vm::test_virtio_inventory(),
        ["test", "--suite", "virtio-replacement"] => vm::test_virtio_replacement(),
        ["test", "--suite", "virtio-namespace-edit"] => vm::test_virtio_namespace_edit(),
        ["test", "--suite", "virtio-write-at"] => vm::test_virtio_write_at(),
        ["test", "--suite", "virtio-streaming-write"] => vm::test_virtio_streaming(),
        ["test", "--suite", "virtio-file"] => vm::test_virtio_file(),
        ["test", "--suite", "scoped-mmio"] => vm::test_scoped_mmio(),
        ["test", "--suite", "display"] => vm::test_display(),
        ["test", "--suite", "shell"] => vm::test_shell(),
        ["test", "--suite", "scheduler"] => vm::test_scheduler(),
        ["test", "--suite", "wakeup"] => vm::test_wakeup(),
        ["test", "--suite", "sleep"] => vm::test_sleep(),
        ["test", "--suite", "production"] => vm::production::smoke(),
        ["test", "--suite", "supervision"] => vm::production::supervision(),
        ["test", "--suite", "native-sleep"] => vm::production::native_sleep(),
        ["test", "--suite", "native-sleep-cancel"] => vm::production::native_sleep_cancel(),
        ["test", "--suite", "native-yield"] => vm::production::native_yield(),
        ["test", "--suite", "native-ipc-wake"] => vm::production::native_ipc_wake(),
        ["test", "--suite", "apic-refusal"] => vm::production::apic_refusal(),
        ["test", "--suite", "storage-inventory-service"] => vm::production::storage_inventory_service(),
        ["test", "--suite", "storage-combined-guard"] => vm::production::storage_combined_guard(),
        ["test", "--suite", "storage-combined-service"] => vm::production::storage_combined_service(),
        ["test", "--suite", "storage-service"] => vm::production::storage_service(),
        ["test", "--suite", "storage-lifecycle"] => vm::production::storage_lifecycle(),
        ["test", "--suite", "storage-write-service"] => vm::production::storage_write_service(),
        ["test", "--suite", "storage-rename-service"] => vm::production::storage_rename_service(),
        ["test", "--suite", "storage-unlink-service"] => vm::production::storage_unlink_service(),
        ["test", "--suite", "storage-create-service"] => vm::production::storage_create_service(),
        ["test", "--suite", "storage-rmdir-service"] => vm::production::storage_rmdir_service(),
        ["test", "--suite", "storage-native-service"] => vm::production::storage_native_service(),
        ["test", "--suite", "storage-native-full-service"] => vm::production::storage_full_volume(),
        ["test", "--suite", "storage-second-recovery"] => vm::production::storage_second_recovery(),
        ["test", "--suite", "storage-seventh-recovery"] => vm::production::storage_seventh_recovery(),
        ["test", "--suite", "storage-native-restarts"] => vm::production::storage_native_restarts(),
        ["test", "--suite", "storage-nested-service"] => vm::production::storage_nested_service(),
        ["test", "--suite", "storage-nested-create-service"] => vm::production::storage_nested_create_service(),
        ["test", "--suite", "storage-nested-fixed-range-service"] => vm::production::storage_nested_fixed_range_service(),
        ["test", "--suite", "storage-nested-large-fixed-range-service"] => vm::production::storage_nested_large_fixed_range_service(),
        ["test", "--suite", "storage-native-nested-service"] => vm::production::storage_native_nested_service(),
        ["test", "--suite", "storage-native-nested-dir-service"] => vm::production::storage_native_nested_directory_service(),
        ["test", "--suite", "storage-native-nested-rename-service"] => vm::production::storage_native_nested_rename_service(),
        ["test", "--suite", "lifecycle"] => vm::test_lifecycle(),
        ["test", "--suite", "wait"] => vm::test_wait(),
        ["test", "--suite", "console-read"] => vm::test_console_read(),
        ["test", "--suite", "ipc"] => vm::test_ipc(),
        ["test", "--suite", "spawn"] => vm::test_spawn(),
        ["test", "--suite", "spawn-args"] => vm::test_spawn_args(),
        _ => Err("usage: cargo xtask <doctor|fetch|build|image|desktop-preview OUTPUT|desktop-live [PORT [720p|1080p en|uk]]|desktop-capture OUTPUT [en|uk]|installer-preview OUTPUT|installer-gpt-fixture NEW_RAW [boot]|uefi-disk-smoke RAW NEW_EVIDENCE_DIR|sdk-cli-smoke ELF NEW_EVIDENCE_DIR|sdk-ui-smoke ELF NEW_EVIDENCE_DIR|store-preview OUTPUT THEME LANGUAGE QUERY MANIFEST...|root-check RAW SECTOR PARTITION_ID VOLUME_ID|run [--memory MIB --cpus COUNT]|test [--suite boot|exceptions|memory|memory-high|paging|heap|userspace|syscalls|elf|initramfs|extended-state|nested-syscall|smp|smp-lock|smp-alloc|smp-ipc|apic-ipi|apic-tlb|apic-tlb-range|ap-ring3|ap-queue|ap-stress|ap-wake|ap-owner|ap-syscall|ap-elf|ap-elf-wake|ap-elf-fault|ap-elf-timer|ap-elf-detach|ap-elf-interleave|ap-elf-concurrent|ap-elf-ipc|ap-native-context|ap-native-ud|ap-native-pf|scoped-mmio|display|pci|pci-hotplug|pci-assign|virtio-mmio|virtio-read|virtio-gpt|virtio-fat32|virtio-flush|virtio-write|virtio-root|virtio-root-commit|virtio-file|virtio-volume|virtio-inventory|virtio-replacement|virtio-namespace-edit|virtio-write-at|virtio-streaming-write|shell|scheduler|wakeup|sleep|production|apic-refusal|supervision|native-sleep|native-sleep-cancel|native-yield|native-ipc-wake|storage-service|storage-inventory-service|storage-combined-service|storage-combined-guard|storage-lifecycle|storage-write-service|storage-rename-service|storage-unlink-service|storage-create-service|storage-rmdir-service|storage-native-service|storage-native-full-service|storage-native-restarts|storage-second-recovery|storage-seventh-recovery|storage-nested-service|storage-nested-create-service|storage-nested-fixed-range-service|storage-nested-large-fixed-range-service|storage-native-nested-service|storage-native-nested-rename-service|storage-native-nested-dir-service|lifecycle|wait|console-read|ipc|spawn|spawn-args|vfs]>".into()),
    }
}

fn run(command: &mut Command) -> Result {
    let status = command
        .status()
        .map_err(|error| format!("{command:?}: {error}"))?;
    if !status.success() {
        return Err(format!("{command:?} returned {status}").into());
    }
    Ok(())
}

fn firmware(name: &str) -> PathBuf {
    let directory = env::var_os("BNIX_OVMF_DIR")
        .map_or_else(|| PathBuf::from("/usr/share/OVMF"), PathBuf::from);
    directory.join(name)
}

fn doctor() -> Result {
    for program in [
        "rustc",
        "cargo",
        "readelf",
        "qemu-system-x86_64",
        "xorriso",
        "sha256sum",
    ] {
        run(Command::new(program).arg("--version"))?;
    }
    for name in ["OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"] {
        let path = firmware(name);
        if !path.is_file() {
            return Err(format!("missing OVMF firmware: {}", path.display()).into());
        }
        println!("OVMF {}", path.display());
    }
    verify_limine(false)
}

fn verify_limine(download: bool) -> Result {
    let directory = limine_directory();
    if download {
        fs::create_dir_all(&directory)?;
    }
    for line in LIMINE_HASHES.lines() {
        let (hash, name) = line
            .split_once("  ")
            .ok_or("invalid Limine checksum manifest")?;
        let path = directory.join(name);
        if matches_hash(&path, hash)? {
            continue;
        }
        if !download {
            return Err(format!(
                "missing or invalid {}; run cargo xtask fetch",
                path.display()
            )
            .into());
        }
        let url = format!(
            "https://raw.githubusercontent.com/limine-bootloader/limine/{LIMINE_REF}/{name}"
        );
        let partial = path.with_extension("part");
        run(Command::new("curl")
            .args(["-fsSL", "--proto", "=https", "--max-time", "60", "-o"])
            .arg(&partial)
            .arg(url))?;
        if !matches_hash(&partial, hash)? {
            return Err(format!("Limine checksum mismatch for {name}").into());
        }
        fs::rename(partial, path)?;
    }
    println!("Limine {LIMINE_REF} verified");
    Ok(())
}

fn limine_directory() -> PathBuf {
    Path::new("target/boot-deps").join(LIMINE_REF)
}

fn matches_hash(path: &Path, hash: &str) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let output = Command::new("sha256sum").arg(path).output()?;
    if !output.status.success() {
        return Err(format!("sha256sum failed for {}", path.display()).into());
    }
    Ok(std::str::from_utf8(&output.stdout)?
        .split_whitespace()
        .next()
        == Some(hash))
}
