use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Result, firmware, limine_directory, run, verify_limine};

mod console_input;
mod initramfs;
mod ipc;
mod lifecycle;
mod nested_syscall;
mod parked_handoff;
mod pci_assignment;
mod pci_hotplug;
pub(crate) mod production;
mod sleep;
mod spawn;
mod spawn_args;
mod virtio_fat32;
mod virtio_file;
mod virtio_gpt;
mod virtio_namespace;
mod virtio_root;
mod virtio_root_commit;
mod virtio_volume;
mod virtio_write;
mod wait;
mod wakeup;

const TARGET: &str = "x86_64-unknown-none";
const READY: &str = "BNIX_BOOT_OK";
const TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy)]
pub enum Profile {
    Normal,
    StorageService,
    StorageInventoryService,
    StorageCombinedService,
    StorageCombinedGuard,
    StorageWriteService,
    StorageReopenService,
    StorageRenameService,
    StorageRenameReopenService,
    StorageUnlinkService,
    StorageUnlinkReopenService,
    StorageCreateService,
    StorageCreateReopenService,
    StorageMkdirService,
    StorageMkdirReopenService,
    StorageRmdirService,
    StorageRmdirReopenService,
    StorageNativeService,
    StorageNativeReopenService,
    StorageNestedService,
    StorageNestedReopenService,
    StorageNestedCreateService,
    StorageNestedCreateReopenService,
    StorageNestedFixedRangeService,
    StorageNestedFixedRangeReopenService,
    StorageNestedLargeFixedRangeService,
    StorageNestedLargeFixedRangeReopenService,
    StorageNativeNestedService,
    StorageNativeNestedReopenService,
    StorageNativeNestedDirectoryService,
    StorageNativeNestedDirectoryReopenService,
    Boot,
    Fault(&'static str, u8),
    Memory,
    Paging(&'static str, Option<u8>),
    Heap,
    User(&'static str, Option<(u8, u8)>),
    Native,
    Elf,
    Initramfs,
    ExtendedState {
        fsgsbase: bool,
    },
    Shell,
    Scheduler,
    Wakeup {
        idle: bool,
    },
    Sleep,
    NativeSleep,
    NativeSleepCancel,
    NativeYield,
    NativeIpcWake,
    Lifecycle {
        hardened: bool,
        syscall: bool,
    },
    ConsoleRead {
        hardened: bool,
    },
    Ipc {
        hardened: bool,
    },
    Spawn {
        hardened: bool,
        args: bool,
    },
    Vfs {
        hardened: bool,
    },
    NestedSyscall {
        hardened: bool,
    },
    Smp {
        hardened: bool,
    },
    ApicIpi {
        hardened: bool,
    },
    ApicTlb {
        hardened: bool,
    },
    ApicTlbRange {
        hardened: bool,
    },
    ApRing3 {
        hardened: bool,
    },
    ApQueue {
        hardened: bool,
    },
    ApStress {
        hardened: bool,
    },
    ApWake {
        hardened: bool,
    },
    ApOwner {
        hardened: bool,
    },
    ApSyscall {
        hardened: bool,
    },
    ApElf {
        hardened: bool,
        mode: ApElfMode,
    },
    SmpLock {
        hardened: bool,
    },
    SmpAllocator {
        hardened: bool,
    },
    SmpIpc {
        hardened: bool,
    },
    Pci {
        attached: bool,
    },
    PciHotplug {
        attached: bool,
    },
    PciAssign {
        open: bool,
    },
    VirtioMmio,
    VirtioRead {
        attached: bool,
    },
    VirtioGpt(virtio_gpt::Copies),
    VirtioFat32 {
        corrupt: bool,
    },
    VirtioFlush {
        readonly: bool,
    },
    VirtioWrite {
        reopen: bool,
    },
    VirtioRoot(virtio_root::Copies),
    VirtioRootCommit {
        reopen: bool,
    },
    VirtioFile,
    VirtioVolume {
        alias: bool,
    },
    VirtioInventory {
        alias: bool,
    },
    VirtioReplacement(virtio_namespace::replacement::Phase),
    VirtioNamespaceEdit(virtio_namespace::edit::Phase),
    VirtioWriteAt(virtio_namespace::write_at::Phase),
    VirtioStreaming {
        reopen: bool,
    },
    ScopedMmio {
        hardened: bool,
    },
    Display {
        mode: Option<(u16, u16)>,
        hardened: bool,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum ApElfMode {
    Single,
    Wake,
    Fault,
    Timer,
    Detach,
    Interleave,
    Concurrent,
    IpcReceive,
    NativeContext,
    NativeInvalidOpcode,
    NativePageFault,
}

impl ApElfMode {
    fn name(self) -> &'static str {
        match self {
            Self::Single => "ap-elf",
            Self::Wake => "ap-elf-wake",
            Self::Fault => "ap-elf-fault",
            Self::Timer => "ap-elf-timer",
            Self::Detach => "ap-elf-detach",
            Self::Interleave => "ap-elf-interleave",
            Self::Concurrent => "ap-elf-concurrent",
            Self::IpcReceive => "ap-elf-ipc",
            Self::NativeContext => "ap-native-context",
            Self::NativeInvalidOpcode => "ap-native-ud",
            Self::NativePageFault => "ap-native-pf",
        }
    }
}

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::StorageService => "storage-service",
            Self::StorageInventoryService => "storage-inventory-service",
            Self::StorageCombinedService => "storage-combined-service",
            Self::StorageCombinedGuard => "storage-combined-guard",
            Self::StorageWriteService => "storage-write-service",
            Self::StorageReopenService => "storage-reopen-service",
            Self::StorageRenameService => "storage-rename-service",
            Self::StorageRenameReopenService => "storage-rename-reopen-service",
            Self::StorageUnlinkService => "storage-unlink-service",
            Self::StorageUnlinkReopenService => "storage-unlink-reopen-service",
            Self::StorageCreateService => "storage-create-service",
            Self::StorageCreateReopenService => "storage-create-reopen-service",
            Self::StorageMkdirService => "storage-mkdir-service",
            Self::StorageMkdirReopenService => "storage-mkdir-reopen-service",
            Self::StorageRmdirService => "storage-rmdir-service",
            Self::StorageRmdirReopenService => "storage-rmdir-reopen-service",
            Self::StorageNativeService => "storage-native-service",
            Self::StorageNativeReopenService => "storage-native-reopen-service",
            Self::StorageNestedService => "storage-nested-service",
            Self::StorageNestedReopenService => "storage-nested-reopen-service",
            Self::StorageNestedCreateService => "storage-nested-create-service",
            Self::StorageNestedCreateReopenService => "storage-nested-create-reopen-service",
            Self::StorageNestedFixedRangeService => "storage-nested-fixed-range-service",
            Self::StorageNestedFixedRangeReopenService => {
                "storage-nested-fixed-range-reopen-service"
            }
            Self::StorageNestedLargeFixedRangeService => "storage-nested-large-fixed-range-service",
            Self::StorageNestedLargeFixedRangeReopenService => {
                "storage-nested-large-fixed-range-reopen-service"
            }
            Self::StorageNativeNestedService => "storage-native-nested-service",
            Self::StorageNativeNestedReopenService => "storage-native-nested-reopen-service",
            Self::StorageNativeNestedDirectoryService => "storage-native-nested-dir-service",
            Self::StorageNativeNestedDirectoryReopenService => {
                "storage-native-nested-dir-reopen-service"
            }
            Self::Boot => "boot",
            Self::Fault(name, _) => name,
            Self::Memory => "memory",
            Self::Paging(name, _) => name,
            Self::Heap => "heap",
            Self::User(name, _) => name,
            Self::Native => "syscalls",
            Self::Elf => "elf",
            Self::Initramfs => "initramfs",
            Self::ExtendedState { .. } => "extended-state",
            Self::Shell => "shell",
            Self::Scheduler => "scheduler",
            Self::Wakeup { idle: false } => "deadline",
            Self::Wakeup { idle: true } => "idle-wake",
            Self::Sleep => "sleep",
            Self::NativeSleep => "native-sleep",
            Self::NativeSleepCancel => "native-sleep-cancel",
            Self::NativeYield => "native-yield",
            Self::NativeIpcWake => "native-ipc-wake",
            Self::Lifecycle { syscall: false, .. } => "lifecycle",
            Self::Lifecycle { syscall: true, .. } => "wait",
            Self::ConsoleRead { .. } => "console-read",
            Self::Ipc { .. } => "ipc",
            Self::Spawn { args: false, .. } => "spawn",
            Self::Spawn { args: true, .. } => "spawn-args",
            Self::Vfs { .. } => "vfs",
            Self::NestedSyscall { .. } => "nested-syscall",
            Self::Smp { .. } => "smp",
            Self::ApicIpi { .. } => "apic-ipi",
            Self::ApicTlb { .. } => "apic-tlb",
            Self::ApicTlbRange { .. } => "apic-tlb-range",
            Self::ApRing3 { .. } => "ap-ring3",
            Self::ApQueue { .. } => "ap-queue",
            Self::ApStress { .. } => "ap-stress",
            Self::ApWake { .. } => "ap-wake",
            Self::ApOwner { .. } => "ap-owner",
            Self::ApSyscall { .. } => "ap-syscall",
            Self::ApElf { mode, .. } => mode.name(),
            Self::SmpLock { .. } => "smp-lock",
            Self::SmpAllocator { .. } => "smp-alloc",
            Self::SmpIpc { .. } => "smp-ipc",
            Self::Pci { .. } => "pci",
            Self::PciHotplug { .. } => "pci-hotplug",
            Self::PciAssign { .. } => "pci-assign",
            Self::VirtioMmio => "virtio-mmio",
            Self::VirtioRead { .. } => "virtio-read",
            Self::VirtioGpt(_) => "virtio-gpt",
            Self::VirtioFat32 { .. } => "virtio-fat32",
            Self::VirtioFlush { .. } => "virtio-flush",
            Self::VirtioWrite { .. } => "virtio-write",
            Self::VirtioRoot(_) => "virtio-root",
            Self::VirtioRootCommit { .. } => "virtio-root-commit",
            Self::VirtioFile => "virtio-file",
            Self::VirtioVolume { .. } => "virtio-volume",
            Self::VirtioInventory { .. } => "virtio-inventory",
            Self::VirtioReplacement(_) => "virtio-replacement",
            Self::VirtioNamespaceEdit(phase) => phase.operation.directory(),
            Self::VirtioWriteAt(phase) => phase.operation.directory(),
            Self::VirtioStreaming { .. } => "virtio-streaming-write",
            Self::ScopedMmio { .. } => "scoped-mmio",
            Self::Display { .. } => "display",
        }
    }

    fn output(self) -> PathBuf {
        Path::new("target/bnix").join(self.name())
    }
}

pub fn build(profile: Profile) -> Result<PathBuf> {
    let target_dir = profile.output().join("cargo");
    let workspace = std::env::current_dir()?;
    let remap = format!("--remap-path-prefix={}=/bnix", workspace.display());
    // This target setting applies to the kernel and its freestanding crates.
    let rustflags = format!("target.{TARGET}.rustflags=[{remap:?}]");
    let mut cargo = Command::new("cargo");
    cargo
        .args(["--config", &rustflags])
        .args([
            "build",
            "--locked",
            "--release",
            "-p",
            "bnix-kernel",
            "-p",
            "bnix-init",
            "-p",
            "bnix-shell",
            "--target",
            TARGET,
            "--target-dir",
        ])
        .arg(&target_dir)
        .env_remove("BNIX_FAULT")
        .env_remove("BNIX_MEMORY_TEST")
        .env_remove("BNIX_PAGING_TEST")
        .env_remove("BNIX_USER_TEST")
        .env_remove("BNIX_PROCESS_TEST")
        .env_remove("BNIX_ELF_TEST")
        .env_remove("BNIX_EXTENDED_TEST")
        .env_remove("BNIX_SHELL_TEST")
        .env_remove("BNIX_SCHEDULER_TEST")
        .env_remove("BNIX_DEADLINE_TEST")
        .env_remove("BNIX_IDLE_WAKE_TEST")
        .env_remove("BNIX_SLEEP_TEST")
        .env_remove("BNIX_NATIVE_SLEEP_TRACE")
        .env_remove("BNIX_NATIVE_SLEEP_CANCEL_TRACE")
        .env_remove("BNIX_NATIVE_YIELD_TRACE")
        .env_remove("BNIX_NATIVE_IPC_WAKE_TRACE")
        .env_remove("BNIX_LIFECYCLE_TEST")
        .env_remove("BNIX_WAIT_TEST")
        .env_remove("BNIX_CONSOLE_READ_TEST")
        .env_remove("BNIX_IPC_TEST")
        .env_remove("BNIX_SPAWN_TEST")
        .env_remove("BNIX_SPAWN_ARGS_TEST")
        .env_remove("BNIX_NESTED_SYSCALL_TEST")
        .env_remove("BNIX_PCI_TEST")
        .env_remove("BNIX_PCI_HOTPLUG_TEST")
        .env_remove("BNIX_PCI_ASSIGN_TEST")
        .env_remove("BNIX_VIRTIO_MMIO_TEST")
        .env_remove("BNIX_VIRTIO_READ_TEST")
        .env_remove("BNIX_VIRTIO_GPT_TEST")
        .env_remove("BNIX_VIRTIO_FAT32_TEST")
        .env_remove("BNIX_VIRTIO_FLUSH_TEST")
        .env_remove("BNIX_VIRTIO_WRITE_TEST")
        .env_remove("BNIX_VIRTIO_ROOT_TEST")
        .env_remove("BNIX_VIRTIO_ROOT_COMMIT_TEST")
        .env_remove("BNIX_VIRTIO_VOLUME_TEST")
        .env_remove("BNIX_VIRTIO_INVENTORY_TEST")
        .env_remove("BNIX_VIRTIO_REPLACEMENT_TEST")
        .env_remove("BNIX_VIRTIO_NAMESPACE_EDIT_TEST")
        .env_remove("BNIX_VIRTIO_WRITE_AT_TEST")
        .env_remove("BNIX_VIRTIO_STREAMING_TEST")
        .env_remove("BNIX_VIRTIO_FILE_TEST")
        .env_remove("BNIX_VFS_TEST")
        .env_remove("BNIX_SCOPED_MMIO_TEST")
        .env_remove("BNIX_DISPLAY_TEST")
        .env_remove("BNIX_APIC_IPI_TEST")
        .env_remove("BNIX_APIC_TLB_TEST")
        .env_remove("BNIX_AP_TLB_RANGE_TEST")
        .env_remove("BNIX_AP_RING3_TEST")
        .env_remove("BNIX_AP_QUEUE_TEST")
        .env_remove("BNIX_AP_STRESS_TEST")
        .env_remove("BNIX_AP_WAKE_TEST")
        .env_remove("BNIX_AP_OWNERS_TEST")
        .env_remove("BNIX_AP_SYSCALL_TEST")
        .env_remove("BNIX_AP_ELF_TEST")
        .env_remove("BNIX_AP_ELF_WAKE_TEST")
        .env_remove("BNIX_AP_ELF_FAULT_TEST")
        .env_remove("BNIX_AP_ELF_TIMER_TEST")
        .env_remove("BNIX_AP_ELF_DETACH_TEST")
        .env_remove("BNIX_AP_ELF_INTERLEAVE_TEST")
        .env_remove("BNIX_AP_ELF_CONCURRENT_TEST")
        .env_remove("BNIX_AP_ELF_IPC_TEST")
        .env_remove("BNIX_AP_NATIVE_CONTEXT_TEST")
        .env_remove("BNIX_AP_NATIVE_FAULT_TEST")
        .env_remove("BNIX_SMP_ALLOC_TEST")
        .env_remove("BNIX_SMP_IPC_TEST")
        .env_remove("BNIX_SMP_LOCK_TEST")
        .env_remove("BNIX_HEAP_TEST")
        .env_remove("BNIX_STORAGE_SERVICE_PROFILE");
    cargo.env_remove("BNIX_STORAGE_WRITE_SERVICE_PROFILE");
    if !matches!(
        profile,
        Profile::Normal
            | Profile::NativeSleep
            | Profile::NativeSleepCancel
            | Profile::NativeYield
            | Profile::NativeIpcWake
            | Profile::StorageService
            | Profile::StorageInventoryService
            | Profile::StorageCombinedService
            | Profile::StorageCombinedGuard
            | Profile::StorageWriteService
            | Profile::StorageReopenService
            | Profile::StorageRenameService
            | Profile::StorageRenameReopenService
            | Profile::StorageUnlinkService
            | Profile::StorageUnlinkReopenService
            | Profile::StorageCreateService
            | Profile::StorageCreateReopenService
            | Profile::StorageMkdirService
            | Profile::StorageMkdirReopenService
            | Profile::StorageRmdirService
            | Profile::StorageRmdirReopenService
            | Profile::StorageNativeService
            | Profile::StorageNativeReopenService
            | Profile::StorageNestedService
            | Profile::StorageNestedReopenService
            | Profile::StorageNestedCreateService
            | Profile::StorageNestedCreateReopenService
            | Profile::StorageNestedFixedRangeService
            | Profile::StorageNestedFixedRangeReopenService
            | Profile::StorageNestedLargeFixedRangeService
            | Profile::StorageNestedLargeFixedRangeReopenService
            | Profile::StorageNativeNestedService
            | Profile::StorageNativeNestedReopenService
            | Profile::StorageNativeNestedDirectoryService
            | Profile::StorageNativeNestedDirectoryReopenService
    ) {
        cargo.args(["--features", "bnix-kernel/vm-test"]);
    } else if matches!(profile, Profile::NativeIpcWake) {
        cargo
            .args(["--features", "bnix-init/ipc-wake-probe"])
            .env("BNIX_NATIVE_IPC_WAKE_TRACE", "1");
    } else if matches!(profile, Profile::NativeYield) {
        cargo
            .args(["--features", "bnix-init/yield-probe,bnix-shell/yield-probe"])
            .env("BNIX_NATIVE_YIELD_TRACE", "1");
    } else if matches!(profile, Profile::NativeSleepCancel) {
        cargo
            .args([
                "--features",
                "bnix-init/sleep-cancel-probe,bnix-shell/sleep-probe",
            ])
            .env("BNIX_NATIVE_SLEEP_TRACE", "1")
            .env("BNIX_NATIVE_SLEEP_CANCEL_TRACE", "1");
    } else if matches!(profile, Profile::NativeSleep) {
        cargo
            .args(["--features", "bnix-init/sleep-probe,bnix-shell/sleep-probe"])
            .env("BNIX_NATIVE_SLEEP_TRACE", "1");
    } else {
        cargo.args(["--features", "bnix-init/supervisor"]);
    }
    if matches!(
        profile,
        Profile::StorageCombinedService | Profile::StorageCombinedGuard
    ) {
        let feature = if matches!(profile, Profile::StorageCombinedGuard) {
            "bnix-kernel/storage-read-guard"
        } else {
            "bnix-kernel/storage-service"
        };
        cargo.args(["--features", feature]).env(
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-combined-readonly-v1",
        );
    }
    if matches!(profile, Profile::StorageInventoryService) {
        cargo
            .args(["--features", "bnix-kernel/storage-service"])
            .env("BNIX_STORAGE_SERVICE_PROFILE", "q35-rootfs-inventory-ro-v1");
    }
    if matches!(profile, Profile::StorageService) {
        cargo
            .args(["--features", "bnix-kernel/storage-service"])
            .env("BNIX_STORAGE_SERVICE_PROFILE", "q35-rootfs-ro-v1");
    }
    if matches!(profile, Profile::StorageWriteService) {
        cargo
            .args(["--features", "bnix-kernel/storage-write-service"])
            .env("BNIX_STORAGE_WRITE_SERVICE_PROFILE", "q35-rootfs-rw-v1");
    }
    if matches!(profile, Profile::StorageReopenService) {
        cargo
            .args(["--features", "bnix-kernel/storage-service"])
            .env("BNIX_STORAGE_SERVICE_PROFILE", "q35-rootfs-ro-reopen-v1");
    }
    if matches!(profile, Profile::StorageRenameService) {
        cargo
            .args(["--features", "bnix-kernel/storage-write-service"])
            .env("BNIX_STORAGE_WRITE_SERVICE_PROFILE", "q35-rootfs-rename-v1");
    }
    if matches!(profile, Profile::StorageRenameReopenService) {
        cargo
            .args(["--features", "bnix-kernel/storage-service"])
            .env(
                "BNIX_STORAGE_SERVICE_PROFILE",
                "q35-rootfs-rename-reopen-v1",
            );
    }
    if matches!(profile, Profile::StorageUnlinkService) {
        cargo
            .args(["--features", "bnix-kernel/storage-write-service"])
            .env("BNIX_STORAGE_WRITE_SERVICE_PROFILE", "q35-rootfs-unlink-v1");
    }
    if matches!(profile, Profile::StorageUnlinkReopenService) {
        cargo
            .args(["--features", "bnix-kernel/storage-service"])
            .env(
                "BNIX_STORAGE_SERVICE_PROFILE",
                "q35-rootfs-unlink-reopen-v1",
            );
    }
    if let Some((feature, variable, value)) = match profile {
        Profile::StorageCreateService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-create-v1",
        )),
        Profile::StorageCreateReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-create-reopen-v1",
        )),
        Profile::StorageMkdirService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-mkdir-v1",
        )),
        Profile::StorageMkdirReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-mkdir-reopen-v1",
        )),
        Profile::StorageRmdirService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-rmdir-v1",
        )),
        Profile::StorageRmdirReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-rmdir-reopen-v1",
        )),
        Profile::StorageNativeService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-native-v1",
        )),
        Profile::StorageNativeReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-native-reopen-v1",
        )),
        Profile::StorageNestedService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-nested-v1",
        )),
        Profile::StorageNestedReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-nested-reopen-v1",
        )),
        Profile::StorageNestedCreateService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-nested-create-v1",
        )),
        Profile::StorageNestedCreateReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-nested-create-reopen-v1",
        )),
        Profile::StorageNestedFixedRangeService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-nested-fixed-range-v1",
        )),
        Profile::StorageNestedFixedRangeReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-nested-fixed-range-reopen-v1",
        )),
        Profile::StorageNestedLargeFixedRangeService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-nested-large-fixed-range-v1",
        )),
        Profile::StorageNestedLargeFixedRangeReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-nested-large-fixed-range-reopen-v1",
        )),
        Profile::StorageNativeNestedService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-native-nested-v1",
        )),
        Profile::StorageNativeNestedDirectoryService => Some((
            "bnix-kernel/storage-write-service",
            "BNIX_STORAGE_WRITE_SERVICE_PROFILE",
            "q35-rootfs-native-nested-dir-v1",
        )),
        Profile::StorageNativeNestedDirectoryReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-native-nested-dir-reopen-v1",
        )),
        Profile::StorageNativeNestedReopenService => Some((
            "bnix-kernel/storage-service",
            "BNIX_STORAGE_SERVICE_PROFILE",
            "q35-rootfs-native-nested-reopen-v1",
        )),
        _ => None,
    } {
        cargo.args(["--features", feature]).env(variable, value);
    }
    if let Profile::Fault(name, _) = profile {
        cargo.env("BNIX_FAULT", name);
    }
    if matches!(profile, Profile::Memory) {
        cargo.env("BNIX_MEMORY_TEST", "1");
    }
    if let Profile::Paging(name, _) = profile {
        cargo.env("BNIX_PAGING_TEST", name);
    }
    if matches!(profile, Profile::Heap) {
        cargo.env("BNIX_HEAP_TEST", "1");
    }
    if let Profile::User(name, _) = profile {
        cargo.env("BNIX_USER_TEST", name);
    }
    if matches!(profile, Profile::Native) {
        cargo.env("BNIX_PROCESS_TEST", "1");
    }
    if matches!(profile, Profile::Elf) {
        cargo.env("BNIX_ELF_TEST", "1");
    }
    if matches!(profile, Profile::ExtendedState { .. }) {
        cargo.env("BNIX_EXTENDED_TEST", "1");
    }
    if matches!(profile, Profile::Shell) {
        cargo.env("BNIX_SHELL_TEST", "1");
    }
    if matches!(profile, Profile::Scheduler) {
        cargo.env("BNIX_SCHEDULER_TEST", "1");
    }
    if let Profile::Wakeup { idle } = profile {
        cargo.env(
            if idle {
                "BNIX_IDLE_WAKE_TEST"
            } else {
                "BNIX_DEADLINE_TEST"
            },
            "1",
        );
    }
    if matches!(profile, Profile::Sleep) {
        cargo.env("BNIX_SLEEP_TEST", "1");
    }
    if matches!(profile, Profile::NestedSyscall { .. }) {
        cargo.env("BNIX_NESTED_SYSCALL_TEST", "1");
    }
    if matches!(profile, Profile::Vfs { .. }) {
        cargo.env("BNIX_VFS_TEST", "1");
    }
    if matches!(profile, Profile::Pci { .. }) {
        cargo.env("BNIX_PCI_TEST", "1");
    }
    if matches!(profile, Profile::PciHotplug { .. }) {
        cargo.env("BNIX_PCI_HOTPLUG_TEST", "1");
    }
    if matches!(profile, Profile::PciAssign { .. }) {
        cargo.env("BNIX_PCI_ASSIGN_TEST", "1");
    }
    if matches!(profile, Profile::VirtioMmio) {
        cargo.env("BNIX_VIRTIO_MMIO_TEST", "1");
    }
    if matches!(profile, Profile::VirtioRead { .. }) {
        cargo.env("BNIX_VIRTIO_READ_TEST", "1");
    }
    if let Profile::VirtioGpt(copies) = profile {
        cargo.env("BNIX_VIRTIO_GPT_TEST", copies.name());
    }
    if let Profile::VirtioFat32 { corrupt } = profile {
        cargo.env(
            "BNIX_VIRTIO_FAT32_TEST",
            if corrupt { "corrupt" } else { "valid" },
        );
    }
    if let Profile::VirtioFlush { readonly } = profile {
        cargo.env(
            "BNIX_VIRTIO_FLUSH_TEST",
            if readonly { "readonly" } else { "valid" },
        );
    }
    if let Profile::VirtioWrite { reopen } = profile {
        cargo.env(
            "BNIX_VIRTIO_WRITE_TEST",
            if reopen { "reopen" } else { "commit" },
        );
    }
    if let Profile::VirtioRoot(copies) = profile {
        cargo.env("BNIX_VIRTIO_ROOT_TEST", copies.name());
    }
    if let Profile::VirtioRootCommit { reopen } = profile {
        cargo.env(
            "BNIX_VIRTIO_ROOT_COMMIT_TEST",
            if reopen { "reopen" } else { "commit" },
        );
    }
    if matches!(profile, Profile::VirtioFile) {
        cargo.env("BNIX_VIRTIO_FILE_TEST", "1");
    }
    if let Profile::VirtioVolume { alias } = profile {
        cargo.env(
            "BNIX_VIRTIO_VOLUME_TEST",
            if alias { "alias" } else { "matched" },
        );
    }
    if let Profile::VirtioInventory { alias } = profile {
        cargo.env(
            "BNIX_VIRTIO_INVENTORY_TEST",
            if alias { "alias" } else { "matched" },
        );
    }
    if let Profile::VirtioReplacement(phase) = profile {
        cargo.env("BNIX_VIRTIO_REPLACEMENT_TEST", phase.name());
    }
    if let Profile::VirtioNamespaceEdit(phase) = profile {
        cargo.env("BNIX_VIRTIO_NAMESPACE_EDIT_TEST", phase.name());
    }
    if let Profile::VirtioWriteAt(phase) = profile {
        cargo.env("BNIX_VIRTIO_WRITE_AT_TEST", phase.name());
    }
    if let Profile::VirtioStreaming { reopen } = profile {
        cargo.env(
            "BNIX_VIRTIO_STREAMING_TEST",
            if reopen { "reopen" } else { "commit" },
        );
    }
    if matches!(profile, Profile::ScopedMmio { .. }) {
        cargo.env("BNIX_SCOPED_MMIO_TEST", "1");
    }
    if matches!(profile, Profile::Display { .. }) {
        cargo.env("BNIX_DISPLAY_TEST", "1");
    }
    if matches!(profile, Profile::ApicIpi { .. }) {
        cargo.env("BNIX_APIC_IPI_TEST", "1");
    }
    if matches!(profile, Profile::ApicTlb { .. }) {
        cargo.env("BNIX_APIC_TLB_TEST", "1");
    }
    if matches!(profile, Profile::ApicTlbRange { .. }) {
        cargo.env("BNIX_AP_TLB_RANGE_TEST", "1");
    }
    if matches!(profile, Profile::ApRing3 { .. }) {
        cargo.env("BNIX_AP_RING3_TEST", "1");
    }
    if matches!(profile, Profile::ApQueue { .. }) {
        cargo.env("BNIX_AP_QUEUE_TEST", "1");
    }
    if matches!(profile, Profile::ApStress { .. }) {
        cargo.env("BNIX_AP_STRESS_TEST", "1");
    }
    if matches!(profile, Profile::ApWake { .. }) {
        cargo.env("BNIX_AP_WAKE_TEST", "1");
    }
    if matches!(profile, Profile::ApOwner { .. }) {
        cargo.env("BNIX_AP_OWNERS_TEST", "1");
    }
    if matches!(profile, Profile::ApSyscall { .. }) {
        cargo.env("BNIX_AP_SYSCALL_TEST", "1");
    }
    if let Profile::ApElf { mode, .. } = profile {
        let key = match mode {
            ApElfMode::Single => "BNIX_AP_ELF_TEST",
            ApElfMode::Wake => "BNIX_AP_ELF_WAKE_TEST",
            ApElfMode::Fault => "BNIX_AP_ELF_FAULT_TEST",
            ApElfMode::Timer => "BNIX_AP_ELF_TIMER_TEST",
            ApElfMode::Detach => "BNIX_AP_ELF_DETACH_TEST",
            ApElfMode::Interleave => "BNIX_AP_ELF_INTERLEAVE_TEST",
            ApElfMode::Concurrent => "BNIX_AP_ELF_CONCURRENT_TEST",
            ApElfMode::IpcReceive => "BNIX_AP_ELF_IPC_TEST",
            ApElfMode::NativeContext => "BNIX_AP_NATIVE_CONTEXT_TEST",
            ApElfMode::NativeInvalidOpcode | ApElfMode::NativePageFault => {
                "BNIX_AP_NATIVE_FAULT_TEST"
            }
        };
        let value = match mode {
            ApElfMode::NativeInvalidOpcode => "ud",
            ApElfMode::NativePageFault => "pf",
            _ => "1",
        };
        cargo.env(key, value);
    }
    if matches!(profile, Profile::SmpAllocator { .. }) {
        cargo.env("BNIX_SMP_ALLOC_TEST", "1");
    }
    if matches!(profile, Profile::SmpIpc { .. }) {
        cargo.env("BNIX_SMP_IPC_TEST", "1");
    }
    if matches!(profile, Profile::SmpLock { .. }) {
        cargo.env("BNIX_SMP_LOCK_TEST", "1");
    }
    if let Profile::Lifecycle { syscall, .. } = profile {
        cargo.env(
            if syscall {
                "BNIX_WAIT_TEST"
            } else {
                "BNIX_LIFECYCLE_TEST"
            },
            "1",
        );
    }
    if matches!(profile, Profile::ConsoleRead { .. }) {
        cargo.env("BNIX_CONSOLE_READ_TEST", "1");
    }
    if matches!(profile, Profile::Ipc { .. }) {
        cargo.env("BNIX_IPC_TEST", "1");
    }
    if let Profile::Spawn { args, .. } = profile {
        cargo.env(
            if args {
                "BNIX_SPAWN_ARGS_TEST"
            } else {
                "BNIX_SPAWN_TEST"
            },
            "1",
        );
    }
    run(&mut cargo)?;
    let programs = target_dir.join(TARGET).join("release");
    let elf = programs.join("bnix-kernel");
    let init = fs::read(programs.join("bnix-init"))?;
    let shell = fs::read(programs.join("bnix-shell"))?;
    let archive = initramfs::pack(&[
        (b"bin/shell", &shell),
        (b"etc/motd", b"B-nix OS archive file ready\n"),
        (b"sbin/init", &init),
    ])?;
    fs::write(profile.output().join("initramfs.bnix"), archive)?;
    let header = Command::new("readelf")
        .args(["-h", "-l", "-W"])
        .arg(&elf)
        .env("LC_ALL", "C")
        .output()?;
    if !header.status.success() {
        return Err(format!(
            "cannot inspect {}: {}",
            elf.display(),
            String::from_utf8_lossy(&header.stderr)
        )
        .into());
    }
    let report = std::str::from_utf8(&header.stdout)?;
    if !report
        .lines()
        .any(|line| line.starts_with("  Class:") && line.ends_with("ELF64"))
        || !report
            .lines()
            .any(|line| line.starts_with("  Machine:") && line.ends_with("X86-64"))
        || !report
            .lines()
            .any(|line| line.starts_with("  Type:") && line.contains("EXEC"))
    {
        return Err("expected a statically linked x86-64 ELF executable".into());
    }
    for line in report.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["INTERP" | "DYNAMIC", ..] => {
                return Err("kernel ELF depends on a dynamic loader".into());
            }
            ["LOAD", _, _, _, _, _, flags @ .., _] => {
                if flags.iter().any(|flag| flag.contains('W'))
                    && flags.iter().any(|flag| flag.contains('E'))
                {
                    return Err("kernel ELF contains a writable executable segment".into());
                }
            }
            _ => {}
        }
    }
    fs::write(profile.output().join("readelf.txt"), report)?;
    Ok(elf)
}

pub fn image(profile: Profile) -> Result<PathBuf> {
    verify_limine(false)?;
    let elf = build(profile)?;
    let output = profile.output();
    let archive = fs::read(output.join("initramfs.bnix"))?;
    let mode = match profile {
        Profile::Display { mode, .. } => mode,
        _ => None,
    };
    image_with_archive_mode(&elf, &output, &archive, mode)
}

fn image_with_archive(elf: &Path, output: &Path, archive: &[u8]) -> Result<PathBuf> {
    image_with_archive_mode(elf, output, archive, None)
}

fn image_with_archive_mode(
    elf: &Path,
    output: &Path,
    archive: &[u8],
    mode: Option<(u16, u16)>,
) -> Result<PathBuf> {
    let directory = output.join("iso");
    fs::create_dir_all(directory.join("boot/limine"))?;
    fs::create_dir_all(directory.join("EFI/BOOT"))?;
    fs::copy(elf, directory.join("boot/bnix-kernel"))?;
    fs::write(directory.join("boot/initramfs.bnix"), archive)?;
    let config_path = directory.join("boot/limine/limine.conf");
    if let Some((width, height)) = mode {
        use std::fmt::Write;
        let mut config = fs::read_to_string("boot/limine.conf")?;
        writeln!(config, "    resolution: {width}x{height}x32")?;
        fs::write(config_path, config)?;
    } else {
        fs::copy("boot/limine.conf", config_path)?;
    }
    let limine = limine_directory();
    fs::copy(
        limine.join("BOOTX64.EFI"),
        directory.join("EFI/BOOT/BOOTX64.EFI"),
    )?;
    fs::copy(
        limine.join("limine-uefi-cd.bin"),
        directory.join("boot/limine/limine-uefi-cd.bin"),
    )?;
    fs::copy(limine.join("LICENSE"), directory.join("LIMINE-LICENSE.txt"))?;
    let iso = output.join("bnix.iso");
    let pending_iso = output.join("bnix.iso.part");
    run(Command::new("xorriso")
        .args([
            "-as",
            "mkisofs",
            "-R",
            "-V",
            "BNIX_OS",
            "--modification-date=2026010100000000",
            "--gpt_disk_guid",
            "modification-date",
            "--set_all_file_dates",
            "2026010100000000",
            "-uid",
            "0",
            "-gid",
            "0",
            "-dir-mode",
            "0755",
            "-file-mode",
            "0644",
            "--efi-boot",
            "boot/limine/limine-uefi-cd.bin",
            "-no-emul-boot",
            "-efi-boot-part",
            "--efi-boot-image",
            "--protective-msdos-label",
            "-o",
        ])
        .arg(&pending_iso)
        .arg(&directory))?;
    fs::rename(pending_iso, &iso)?;
    run(Command::new("sha256sum").arg(&iso))?;
    Ok(iso)
}

pub fn run_kernel(memory: u32, cpus: u8) -> Result {
    if !(128..=8192).contains(&memory) || !(1..=8).contains(&cpus) {
        return Err(
            "QEMU run accepts 128Р Р†Р вЂљРІР‚Сљ8192 MiB and 1Р Р†Р вЂљРІР‚Сљ8 vCPUs".into(),
        );
    }
    let iso = image(Profile::Normal)?;
    let output = Profile::Normal.output();
    let vars = copy_vars(&output, "run")?;
    run(qemu(&iso, &vars, memory, cpus, true, "qemu64").args(["-serial", "stdio"]))
}

fn copy_vars(directory: &Path, id: &str) -> Result<PathBuf> {
    let path = directory.join(format!("{id}.ovmf-vars.fd"));
    fs::copy(firmware("OVMF_VARS_4M.fd"), &path)?;
    Ok(path)
}

fn drive(path: &Path, unit: u8, read_only: bool) -> String {
    let path = path.to_string_lossy().replace(',', ",,");
    format!(
        "if=pflash,format=raw,unit={unit},readonly={},file={path}",
        if read_only { "on" } else { "off" }
    )
}

fn qemu(iso: &Path, vars: &Path, memory: u32, cpus: u8, vga: bool, cpu: &str) -> Command {
    let mut command = qemu_firmware(vars, memory, cpus, vga, cpu);
    command.arg("-cdrom").arg(iso);
    command
}

fn qemu_firmware(vars: &Path, memory: u32, cpus: u8, vga: bool, cpu: &str) -> Command {
    let mut command = Command::new("qemu-system-x86_64");
    command.args([
        "-machine",
        "q35",
        "-accel",
        "tcg",
        "-cpu",
        cpu,
        "-m",
        &memory.to_string(),
        "-smp",
        &cpus.to_string(),
        "-nic",
        "none",
        "-display",
        "none",
        "-monitor",
        "none",
        "-no-reboot",
        "-vga",
        if vga { "std" } else { "none" },
        "-drive",
        &drive(&firmware("OVMF_CODE_4M.fd"), 0, true),
        "-drive",
        &drive(vars, 1, false),
    ]);
    command
}

pub fn test(boot: bool, exceptions: bool) -> Result {
    if boot {
        let profile = Profile::Boot;
        let iso = image(profile)?;
        for index in 1..=10 {
            let cpus = if index <= 5 { 1 } else { 2 };
            test_case(
                profile,
                &iso,
                &format!("boot-{index:02}-vcpu{cpus}"),
                cpus,
                true,
                1024,
            )?;
        }
        test_case(profile, &iso, "boot-no-vga", 1, false, 1024)?;
    }
    if exceptions {
        for (name, vector) in [("ud", 6), ("de", 0), ("df", 8), ("stack-guard", 8)] {
            let profile = Profile::Fault(name, vector);
            let iso = image(profile)?;
            test_case(profile, &iso, name, 1, true, 1024)?;
        }
    }
    Ok(())
}

pub fn test_memory(sizes: &[u32]) -> Result {
    let profile = Profile::Memory;
    let iso = image(profile)?;
    for &memory in sizes {
        test_case(profile, &iso, &format!("memory-{memory}m"), 1, true, memory)?;
    }
    Ok(())
}

pub fn test_paging() -> Result {
    for (name, error) in [
        ("paging", None),
        ("paging-nx", Some(0x11)),
        ("paging-wp", Some(0x03)),
        ("paging-unmap", Some(0x00)),
        ("paging-alias", Some(0x02)),
    ] {
        let profile = Profile::Paging(name, error);
        let iso = image(profile)?;
        test_case(profile, &iso, name, 1, true, 1024)?;
    }
    Ok(())
}

pub fn test_heap() -> Result {
    let profile = Profile::Heap;
    let iso = image(profile)?;
    test_case(profile, &iso, "heap-256m", 1, true, 256)
}

pub fn test_userspace() -> Result {
    for (name, fault) in [
        ("ring3", None),
        ("ring3-supervisor", Some((14, 0x05))),
        ("ring3-supervisor-write", Some((14, 0x07))),
        ("ring3-nx", Some((14, 0x15))),
        ("ring3-cli", Some((13, 0))),
        ("ring3-foreign", Some((14, 0x04))),
        ("address-spaces", None),
    ] {
        let profile = Profile::User(name, fault);
        let iso = image(profile)?;
        test_case(profile, &iso, name, 1, true, 256)?;
    }
    Ok(())
}

pub fn test_syscalls() -> Result {
    let profile = Profile::Native;
    let iso = image(profile)?;
    test_case(profile, &iso, "syscalls-256m", 1, true, 256)
}

pub fn test_elf() -> Result {
    let profile = Profile::Elf;
    let iso = image(profile)?;
    test_case(profile, &iso, "elf-256m", 1, true, 256)
}

pub fn test_initramfs() -> Result {
    let profile = Profile::Initramfs;
    let iso = image(profile)?;
    test_case(profile, &iso, "initramfs-256m", 1, true, 256)?;
    initramfs::test_rejections(profile)
}

pub fn test_extended_state() -> Result {
    let baseline = Profile::ExtendedState { fsgsbase: false };
    let modern = Profile::ExtendedState { fsgsbase: true };
    let iso = image(baseline)?;
    test_case(baseline, &iso, "extended-state-qemu64", 1, true, 256)?;
    test_case(modern, &iso, "extended-state-max", 1, true, 256)
}

pub fn test_shell() -> Result {
    let profile = Profile::Shell;
    let iso = image(profile)?;
    test_case(profile, &iso, "shell-256m", 1, true, 256)
}

pub fn test_scheduler() -> Result {
    let profile = Profile::Scheduler;
    let iso = image(profile)?;
    test_case(profile, &iso, "scheduler-256m", 1, true, 256)
}

pub fn test_wakeup() -> Result {
    for idle in [false, true] {
        let profile = Profile::Wakeup { idle };
        let iso = image(profile)?;
        test_case(
            profile,
            &iso,
            &format!("{}-256m", profile.name()),
            1,
            true,
            256,
        )?;
    }
    Ok(())
}

pub fn test_sleep() -> Result {
    let profile = Profile::Sleep;
    let iso = image(profile)?;
    test_case(profile, &iso, "sleep-256m", 1, true, 256)
}

pub fn test_lifecycle() -> Result {
    test_parent_profiles(false)
}

pub fn test_wait() -> Result {
    test_parent_profiles(true)
}

fn test_parent_profiles(syscall: bool) -> Result {
    let baseline = Profile::Lifecycle {
        hardened: false,
        syscall,
    };
    let hardened = Profile::Lifecycle {
        hardened: true,
        syscall,
    };
    let iso = image(baseline)?;
    test_case(
        baseline,
        &iso,
        &format!("{}-qemu64", baseline.name()),
        1,
        true,
        256,
    )?;
    test_case(
        hardened,
        &iso,
        &format!("{}-max", hardened.name()),
        1,
        true,
        256,
    )
}

pub fn test_console_read() -> Result {
    test_cpu_pair(
        Profile::ConsoleRead { hardened: false },
        Profile::ConsoleRead { hardened: true },
    )
}

pub fn test_ipc() -> Result {
    test_cpu_pair(
        Profile::Ipc { hardened: false },
        Profile::Ipc { hardened: true },
    )
}

pub fn test_spawn() -> Result {
    test_spawn_profiles(false)
}

pub fn test_spawn_args() -> Result {
    test_spawn_profiles(true)
}

pub fn test_nested_syscall() -> Result {
    test_cpu_pair(
        Profile::NestedSyscall { hardened: false },
        Profile::NestedSyscall { hardened: true },
    )
}

pub fn test_smp() -> Result {
    let iso = image(Profile::Smp { hardened: false })?;
    for (cpu, hardened) in [("qemu64", false), ("max", true)] {
        let profile = Profile::Smp { hardened };
        for cpus in [1, 2, 4, 8] {
            let id = format!("smp-{cpu}-{cpus}vcpu");
            test_case(profile, &iso, &id, cpus, true, 256)?;
            let serial = fs::read_to_string(profile.output().join(format!("{id}.serial.log")))?;
            topology_for(&serial, cpus, EntryRoute::VmTest)?;
        }
    }
    Ok(())
}

pub(super) fn madt_verdict(serial: &str, cpus: u8) -> Result {
    let expected = format!(
        "BNIX_ACPI_MADT cpus={cpus} ioapics=1 lapic=0xfee00000 pic=1 ro=1 nx=1 denied=2 routes=unchanged"
    );
    let mut evidence = serial.lines().filter(|line| line.starts_with("BNIX_ACPI_"));
    if evidence.next() != Some(expected.as_str()) || evidence.next().is_some() {
        return Err(format!("missing or conflicting ACPI MADT evidence {expected:?}").into());
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum EntryRoute {
    Ordinary,
    VmTest,
}

/// The ordinary boot probe revokes the scratch mapping and its old direct
/// alias before frame reuse. This only attests the fixed boot epoch.
fn boot_translation_verdict(serial: &str, cpus: u8) -> Result {
    let aps = cpus.checked_sub(1).ok_or("empty boot TLB target set")?;
    let expected = format!(
        "BNIX_BOOT_TLB_BARRIER_OK cpus={cpus} aps={aps} pages=1 aliases=2 generation=1 acknowledgments={aps} irq=masked"
    );
    let mut observed = serial.lines().filter(|line| {
        line.starts_with("BNIX_STACKS_READY")
            || line.starts_with("BNIX_BOOT_TLB")
            || line.starts_with("BNIX_HEAP_READY")
    });
    if observed.next() != Some("BNIX_STACKS_READY guards=5 limine=unmapped")
        || observed.next() != Some(expected.as_str())
        || observed.next() != Some("BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144")
        || observed.next().is_some()
    {
        return Err(
            format!("missing unique boot TLB receipt before heap admission: {expected}").into(),
        );
    }
    Ok(())
}

#[test]
fn boot_translation_requires_exact_delivery_before_frame_reuse() {
    let stacks = "BNIX_STACKS_READY guards=5 limine=unmapped";
    let heap = "BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144";
    let barrier = "BNIX_BOOT_TLB_BARRIER_OK cpus=4 aps=3 pages=1 aliases=2 generation=1 acknowledgments=3 irq=masked";
    let ok = format!("{stacks}\r\n{barrier}\r\n{heap}\r\n");
    assert!(boot_translation_verdict(&ok, 4).is_ok());
    assert!(boot_translation_verdict(&ok, 0).is_err());
    assert!(boot_translation_verdict(&ok, 8).is_err());
    for (from, to) in [
        ("cpus=4", "cpus=3"),
        ("aps=3", "aps=2"),
        ("pages=1", "pages=0"),
        ("aliases=2", "aliases=1"),
        ("generation=1", "generation=2"),
        ("acknowledgments=3", "acknowledgments=2"),
        ("irq=masked", "irq=enabled"),
    ] {
        assert!(boot_translation_verdict(&ok.replace(from, to), 4).is_err());
    }
    for rejected in [
        format!("{stacks}\n{heap}"),
        format!("{stacks}\n{heap}\n{barrier}"),
        format!("{barrier}\n{ok}"),
        format!("{ok}BNIX_BOOT_TLB_FAILED"),
        format!("{ok}{heap}"),
    ] {
        assert!(boot_translation_verdict(&rejected, 4).is_err());
    }
    let one = ok
        .replace("cpus=4 aps=3", "cpus=1 aps=0")
        .replace("acknowledgments=3", "acknowledgments=0");
    assert!(boot_translation_verdict(&one, 1).is_ok());
    assert!(boot_translation_verdict(&ok, 1).is_err());
}

pub(super) fn ap_entry_registry_verdict(serial: &str, cpus: u8) -> Result {
    entry_for(serial, cpus, EntryRoute::Ordinary)
}

fn entry_for(serial: &str, cpus: u8, route: EntryRoute) -> Result {
    if matches!(route, EntryRoute::Ordinary) {
        boot_translation_verdict(serial, cpus)?;
    }
    let aps = cpus.checked_sub(1).ok_or("invalid CPU count")?;
    let jobs = u16::from(aps) * 2;
    let generations = if aps == 0 { 0 } else { 2 };
    let policy = match route {
        EntryRoute::Ordinary if aps > 0 => {
            format!(
                " fxsave={aps} tls=clear policy=matched protection_readbacks={aps} dormant_msrs={aps}"
            )
        }
        _ => String::new(),
    };
    let expected = format!(
        "BNIX_AP_ENTRY_REGISTRY_OK cpus={cpus} aps={aps} registered={aps} jobs={jobs} generations={generations} retired={jobs} native_owners=1 irq=masked{policy}"
    );
    let mut markers = serial
        .lines()
        .filter(|line| line.starts_with("BNIX_AP_ENTRY_REGISTRY_OK"));
    if markers.next() != Some(expected.as_str()) || markers.next().is_some() {
        return Err(format!("missing exact registered AP control evidence {expected:?}").into());
    }
    Ok(())
}

pub(super) fn native_topology_verdict(serial: &str, cpus: u8) -> Result {
    topology_for(serial, cpus, EntryRoute::Ordinary)
}

fn topology_for(serial: &str, cpus: u8, route: EntryRoute) -> Result {
    madt_verdict(serial, cpus)?;
    entry_for(serial, cpus, route)?;
    let expected = format!(
        "BNIX_LAPIC_AUTHORITY cpus={cpus} base=0xfee00000 mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement={cpus} routes=unchanged"
    );
    let mut markers = serial
        .lines()
        .filter(|line| line.starts_with("BNIX_LAPIC_AUTHORITY"));
    if markers.next() != Some(expected.as_str()) || markers.next().is_some() {
        return Err(format!("missing exact local APIC mapping authority {expected:?}").into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn madt_verdict_requires_one_matching_topology() {
    let evidence = "BNIX_ACPI_MADT cpus=4 ioapics=1 lapic=0xfee00000 pic=1 ro=1 nx=1 denied=2 routes=unchanged";
    assert!(madt_verdict(evidence, 4).is_ok());
    assert!(madt_verdict(evidence, 2).is_err());
    assert!(madt_verdict("BNIX_ACPI_UNAVAILABLE RSDP outside reclaimable ACPI RAM", 4).is_err());
    assert!(madt_verdict(&format!("{evidence}\n{evidence}"), 4).is_err());
}

#[cfg(test)]
#[test]
fn native_topology_verdict_requires_unique_agreement_and_ap_retirement() {
    let madt = "BNIX_ACPI_MADT cpus=4 ioapics=1 lapic=0xfee00000 pic=1 ro=1 nx=1 denied=2 routes=unchanged";
    let registry = "BNIX_AP_ENTRY_REGISTRY_OK cpus=4 aps=3 registered=3 jobs=6 generations=2 retired=6 native_owners=1 irq=masked";
    let authority = "BNIX_LAPIC_AUTHORITY cpus=4 base=0xfee00000 mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement=4 routes=unchanged";
    let isolated = format!("{madt}\n{registry}\n{authority}");
    assert!(topology_for(&isolated, 4, EntryRoute::VmTest).is_ok());
    assert!(native_topology_verdict(&isolated, 4).is_err());
    let valid = format!(
        "{registry} fxsave=3 tls=clear policy=matched protection_readbacks=3 dormant_msrs=3\n\
         BNIX_STACKS_READY guards=5 limine=unmapped\n\
         BNIX_BOOT_TLB_BARRIER_OK cpus=4 aps=3 pages=1 aliases=2 generation=1 acknowledgments=3 irq=masked\n\
         BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144\n{madt}\n{authority}"
    );
    assert!(topology_for(&valid, 4, EntryRoute::VmTest).is_err());
    for (field, wrong) in [
        ("fxsave=3", "fxsave=2"),
        ("tls=clear", "tls=stale"),
        ("policy=matched", "policy=unknown"),
        ("protection_readbacks=3", "protection_readbacks=2"),
        ("dormant_msrs=3", "dormant_msrs=2"),
        (" dormant_msrs=3", ""),
        ("native_owners=1", "native_owners=4"),
    ] {
        assert!(native_topology_verdict(&valid.replace(field, wrong), 4).is_err());
    }
    assert!(native_topology_verdict(&valid, 4).is_ok());
    assert!(native_topology_verdict(&format!("{valid}\nBNIX_AP_ENTRY_REGISTRY_OK"), 4).is_err());
    assert!(native_topology_verdict(&valid, 2).is_err());
    assert!(native_topology_verdict(&format!("{madt}\n{authority}"), 4).is_err());
    assert!(native_topology_verdict(&valid.replace("retired=6", "retired=5"), 4).is_err());
    assert!(native_topology_verdict(&valid.replace("alias=0", "alias=1"), 4).is_err());
    assert!(native_topology_verdict(&format!("{valid}\n{authority}"), 4).is_err());
}

pub fn test_pci() -> Result {
    let present = Profile::Pci { attached: true };
    let absent = Profile::Pci { attached: false };
    let iso = image(present)?;
    test_case(present, &iso, "pci-virtio-present", 1, true, 256)?;
    test_case(absent, &iso, "pci-virtio-absent", 1, true, 256)
}

pub fn test_pci_hotplug() -> Result {
    let present = Profile::PciHotplug { attached: true };
    let absent = Profile::PciHotplug { attached: false };
    let iso = image(present)?;
    test_case(present, &iso, "pci-hotplug-present", 1, true, 256)?;
    test_case(absent, &iso, "pci-hotplug-absent", 1, true, 256)
}

pub fn test_pci_assign() -> Result {
    let open = Profile::PciAssign { open: true };
    let closed = Profile::PciAssign { open: false };
    let iso = image(open)?;
    test_case(open, &iso, "pci-assign-open", 1, true, 256)?;
    test_case(closed, &iso, "pci-assign-closed", 1, true, 256)
}

pub fn test_virtio_mmio() -> Result {
    let profile = Profile::VirtioMmio;
    let iso = image(profile)?;
    test_case(profile, &iso, "virtio-mmio", 1, true, 256)
}

pub fn test_virtio_read() -> Result {
    let present = Profile::VirtioRead { attached: true };
    let absent = Profile::VirtioRead { attached: false };
    let iso = image(present)?;
    test_case(present, &iso, "virtio-read-present", 1, true, 256)?;
    test_case(absent, &iso, "virtio-read-absent", 1, true, 256)
}

pub fn test_virtio_gpt() -> Result {
    use virtio_gpt::Copies;

    for copies in [Copies::Matched, Copies::Backup, Copies::Reject] {
        let profile = Profile::VirtioGpt(copies);
        let iso = image(profile)?;
        test_case(
            profile,
            &iso,
            &format!("virtio-gpt-{}", copies.name()),
            1,
            true,
            256,
        )?;
    }
    Ok(())
}

pub fn test_virtio_fat32() -> Result {
    for (corrupt, name) in [
        (false, "virtio-fat32-valid"),
        (true, "virtio-fat32-corrupt"),
    ] {
        let profile = Profile::VirtioFat32 { corrupt };
        let iso = image(profile)?;
        test_case(profile, &iso, name, 1, true, 256)?;
    }
    Ok(())
}

pub fn test_virtio_flush() -> Result {
    for (readonly, name) in [
        (false, "virtio-flush-valid"),
        (true, "virtio-flush-readonly"),
    ] {
        let profile = Profile::VirtioFlush { readonly };
        let iso = image(profile)?;
        test_case(profile, &iso, name, 1, true, 256)?;
    }
    Ok(())
}

pub fn test_virtio_write() -> Result {
    test_disk_restart(
        Profile::VirtioWrite { reopen: false },
        Profile::VirtioWrite { reopen: true },
        virtio_write::Disk::create,
    )
}

pub fn test_virtio_root_commit() -> Result {
    test_disk_restart(
        Profile::VirtioRootCommit { reopen: false },
        Profile::VirtioRootCommit { reopen: true },
        virtio_root_commit::create_disk,
    )
}

fn test_disk_restart(
    commit: Profile,
    reopen: Profile,
    create_disk: impl FnOnce(&Path) -> Result<virtio_write::Disk>,
) -> Result {
    let commit_iso = image(commit)?;
    let disk = create_disk(&commit.output())?;
    test_case_with_disk(
        commit,
        &commit_iso,
        &format!("{}-commit", commit.name()),
        1,
        true,
        256,
        Some(&disk),
    )?;
    disk.verify_committed()?;

    let reopen_iso = image(reopen)?;
    test_case_with_disk(
        reopen,
        &reopen_iso,
        &format!("{}-reopen", reopen.name()),
        1,
        true,
        256,
        Some(&disk),
    )?;
    disk.verify_committed()
}

pub fn test_virtio_root() -> Result {
    use virtio_root::Copies;
    for copies in [
        Copies::Matched,
        Copies::Fallback,
        Copies::TypedFallback,
        Copies::Reject,
        Copies::Legacy,
    ] {
        let profile = Profile::VirtioRoot(copies);
        let iso = image(profile)?;
        test_case(
            profile,
            &iso,
            &format!("virtio-root-{}", copies.name()),
            1,
            true,
            256,
        )?;
    }
    Ok(())
}

pub fn test_virtio_file() -> Result {
    let profile = Profile::VirtioFile;
    let iso = image(profile)?;
    test_case(profile, &iso, "virtio-file", 1, true, 256)
}

pub fn test_virtio_volume() -> Result {
    for (alias, id) in [
        (false, "virtio-volume-matched"),
        (true, "virtio-volume-alias"),
    ] {
        let profile = Profile::VirtioVolume { alias };
        let iso = image(profile)?;
        let disk = virtio_volume::create_disk(&profile.output(), alias)?;
        test_case_with_disk(profile, &iso, id, 1, true, 256, Some(&disk))?;
        disk.verify_committed()?;
    }
    Ok(())
}

pub fn test_virtio_inventory() -> Result {
    for (alias, id) in [
        (false, "virtio-inventory-matched"),
        (true, "virtio-inventory-alias"),
    ] {
        let profile = Profile::VirtioInventory { alias };
        let iso = image(profile)?;
        let disk = virtio_namespace::inventory::create_disk(&profile.output(), alias)?;
        test_case_with_disk(profile, &iso, id, 1, true, 256, Some(&disk))?;
        disk.verify_committed()?;
    }
    Ok(())
}

pub fn test_virtio_namespace_edit() -> Result {
    use virtio_namespace::edit::{Operation, Phase, create_disk};
    for operation in [
        Operation::Rename,
        Operation::Unlink,
        Operation::Create,
        Operation::Mkdir,
        Operation::Rmdir,
    ] {
        test_disk_restart(
            Profile::VirtioNamespaceEdit(Phase {
                operation,
                reopen: false,
            }),
            Profile::VirtioNamespaceEdit(Phase {
                operation,
                reopen: true,
            }),
            |output| create_disk(output, operation),
        )?;
    }
    Ok(())
}

pub fn test_virtio_write_at() -> Result {
    use virtio_namespace::write_at::{Operation, Phase, create_disk};
    for operation in [Operation::Partial, Operation::Gap] {
        test_disk_restart(
            Profile::VirtioWriteAt(Phase {
                operation,
                reopen: false,
            }),
            Profile::VirtioWriteAt(Phase {
                operation,
                reopen: true,
            }),
            |output| create_disk(output, operation),
        )?;
    }
    Ok(())
}

pub fn test_virtio_streaming() -> Result {
    test_disk_restart(
        Profile::VirtioStreaming { reopen: false },
        Profile::VirtioStreaming { reopen: true },
        virtio_namespace::streaming::create_disk,
    )
}

pub fn test_virtio_replacement() -> Result {
    use virtio_namespace::replacement::{Phase, create_disk};
    test_disk_restart(
        Profile::VirtioReplacement(Phase::Commit),
        Profile::VirtioReplacement(Phase::Reopen),
        |output| create_disk(output, false),
    )?;
    let profile = Profile::VirtioReplacement(Phase::Full);
    let iso = image(profile)?;
    let disk = create_disk(&profile.output(), true)?;
    test_case_with_disk(
        profile,
        &iso,
        "virtio-replacement-full",
        1,
        true,
        256,
        Some(&disk),
    )?;
    disk.verify_committed()
}

pub fn test_scoped_mmio() -> Result {
    test_cpu_pair(
        Profile::ScopedMmio { hardened: false },
        Profile::ScopedMmio { hardened: true },
    )
}

pub fn test_display() -> Result {
    for (id, mode) in [
        ("display-720p", Some((1280, 720))),
        ("display-1080p", Some((1920, 1080))),
        ("display-headless", None),
    ] {
        let profile = Profile::Display {
            mode,
            hardened: false,
        };
        let iso = image(profile)?;
        test_case(
            profile,
            &iso,
            &format!("{id}-qemu64"),
            1,
            mode.is_some(),
            256,
        )?;
        test_case(
            Profile::Display {
                mode,
                hardened: true,
            },
            &iso,
            &format!("{id}-max"),
            1,
            mode.is_some(),
            256,
        )?;
    }
    Ok(())
}

pub fn test_apic_ipi() -> Result {
    test_apic_pair(
        Profile::ApicIpi { hardened: false },
        Profile::ApicIpi { hardened: true },
    )
}

pub fn test_apic_tlb() -> Result {
    test_apic_pair(
        Profile::ApicTlb { hardened: false },
        Profile::ApicTlb { hardened: true },
    )
}

pub fn test_apic_tlb_range() -> Result {
    test_apic_pair(
        Profile::ApicTlbRange { hardened: false },
        Profile::ApicTlbRange { hardened: true },
    )
}

pub fn test_ap_ring3() -> Result {
    test_apic_pair(
        Profile::ApRing3 { hardened: false },
        Profile::ApRing3 { hardened: true },
    )
}

pub fn test_ap_queue() -> Result {
    test_apic_pair(
        Profile::ApQueue { hardened: false },
        Profile::ApQueue { hardened: true },
    )
}

pub fn test_ap_stress() -> Result {
    test_apic_pair(
        Profile::ApStress { hardened: false },
        Profile::ApStress { hardened: true },
    )
}

pub fn test_ap_wake() -> Result {
    test_apic_pair(
        Profile::ApWake { hardened: false },
        Profile::ApWake { hardened: true },
    )
}

pub fn test_ap_owner() -> Result {
    test_apic_pair(
        Profile::ApOwner { hardened: false },
        Profile::ApOwner { hardened: true },
    )
}

pub fn test_ap_syscall() -> Result {
    test_apic_pair(
        Profile::ApSyscall { hardened: false },
        Profile::ApSyscall { hardened: true },
    )
}

pub(crate) fn test_ap_elf(mode: ApElfMode) -> Result {
    test_apic_pair(
        Profile::ApElf {
            hardened: false,
            mode,
        },
        Profile::ApElf {
            hardened: true,
            mode,
        },
    )
}

pub fn test_vfs() -> Result {
    test_cpu_pair(
        Profile::Vfs { hardened: false },
        Profile::Vfs { hardened: true },
    )
}

pub fn test_smp_lock() -> Result {
    test_apic_pair(
        Profile::SmpLock { hardened: false },
        Profile::SmpLock { hardened: true },
    )
}

pub fn test_smp_allocator() -> Result {
    test_apic_pair(
        Profile::SmpAllocator { hardened: false },
        Profile::SmpAllocator { hardened: true },
    )
}

pub fn test_smp_ipc() -> Result {
    test_apic_pair(
        Profile::SmpIpc { hardened: false },
        Profile::SmpIpc { hardened: true },
    )
}

fn test_apic_pair(baseline: Profile, hardened: Profile) -> Result {
    let iso = image(baseline)?;
    let cpu_counts: &[u8] = if matches!(
        baseline,
        Profile::ApStress { .. }
            | Profile::ApWake { .. }
            | Profile::ApOwner { .. }
            | Profile::ApicTlbRange { .. }
            | Profile::ApElf {
                mode: ApElfMode::NativeContext
                    | ApElfMode::NativeInvalidOpcode
                    | ApElfMode::NativePageFault,
                ..
            }
    ) {
        &[2, 4, 8]
    } else {
        &[2, 4]
    };
    for (cpu, profile) in [("qemu64", baseline), ("max", hardened)] {
        for &cpus in cpu_counts {
            test_case(
                profile,
                &iso,
                &format!("{}-{cpu}-{cpus}vcpu", profile.name()),
                cpus,
                true,
                256,
            )?;
        }
    }
    Ok(())
}

fn test_spawn_profiles(args: bool) -> Result {
    test_cpu_pair(
        Profile::Spawn {
            hardened: false,
            args,
        },
        Profile::Spawn {
            hardened: true,
            args,
        },
    )
}

fn test_cpu_pair(baseline: Profile, hardened: Profile) -> Result {
    let iso = image(baseline)?;
    test_case(
        baseline,
        &iso,
        &format!("{}-qemu64", baseline.name()),
        1,
        true,
        256,
    )?;
    test_case(
        hardened,
        &iso,
        &format!("{}-max", hardened.name()),
        1,
        true,
        256,
    )
}

fn test_case(profile: Profile, iso: &Path, id: &str, cpus: u8, vga: bool, memory: u32) -> Result {
    test_case_with_disk(profile, iso, id, cpus, vga, memory, None)
}

enum TraceSource {
    Hotplug,
    Fixture(Profile),
}

fn storage_trace(
    command: &mut Command,
    output: &Path,
    id: &str,
    source: TraceSource,
    enabled: Option<&std::ffi::OsStr>,
) -> Result {
    if enabled != Some(std::ffi::OsStr::new("1")) {
        return Ok(());
    }
    let trace_uart = match source {
        TraceSource::Fixture(Profile::VirtioStreaming { reopen }) => !reopen,
        TraceSource::Fixture(Profile::VirtioNamespaceEdit(phase)) => !phase.reopen,
        TraceSource::Fixture(_) => return Ok(()),
        TraceSource::Hotplug => {
            let name = id
                .strip_suffix("-max")
                .or_else(|| id.strip_suffix("-qemu64"));
            matches!(name, Some("native-multi" | "native-rename"))
                || name
                    .and_then(|s| s.strip_prefix("native-restart-"))
                    .and_then(|s| s.strip_suffix("-commit"))
                    .is_some_and(|s| matches!(s.as_bytes(), [b'1'..=b'8']))
        }
    };
    // Record notifications, file backend activity and used-ring publication
    // without changing the storage device, guest deadline or verdict.
    let events_path = output.join(format!("{id}.qemu.trace.events"));
    let events = concat!(
        "virtio_queue_notify\nvirtio_blk_handle_read\nvirtio_blk_handle_write\n",
        "virtio_blk_req_complete\nvirtqueue_fill\nvirtqueue_flush\n",
        "file_paio_submit\nthread_pool_submit\nthread_pool_complete\n",
        "file_flush_fdatasync_failed\n",
    );
    // Interleave UART output with backend events on the isolated streaming
    // and namespace writers, direct writers and their per-operation restart
    // commits. The guest reports a timeout after the final acquire. An
    // earlier backend trace alone cannot establish delivery.
    let uart = if trace_uart { "serial_write\n" } else { "" };
    fs::write(&events_path, [events, uart].concat())?;
    let trace_path = output.join(format!("{id}.qemu.trace.log"));
    let events = events_path.to_string_lossy().replace(',', ",,");
    let trace = trace_path.to_string_lossy().replace(',', ",,");
    // QEMU's log backend can timestamp events in the host wall clock.
    // Limit this to diagnostic, single-publication writers. No guest clock
    // conversion or change to the FLUSH deadline is implied.
    if trace_uart && id.starts_with("native-restart-") && matches!(source, TraceSource::Hotplug) {
        command.args(["-msg", "timestamp=on"]);
    }
    command.args(["-trace", &format!("events={events},file={trace}")]);
    Ok(())
}

fn test_case_with_disk(
    profile: Profile,
    iso: &Path,
    id: &str,
    cpus: u8,
    vga: bool,
    memory: u32,
    write_disk: Option<&virtio_write::Disk>,
) -> Result {
    let output = profile.output();
    let vars = copy_vars(&output, id)?;
    let serial_path = output.join(format!("{id}.serial.log"));
    let stderr_path = output.join(format!("{id}.qemu.log"));
    let cpu = match profile {
        Profile::ExtendedState { fsgsbase: true }
        | Profile::Scheduler
        | Profile::Wakeup { .. }
        | Profile::Sleep
        | Profile::Lifecycle { hardened: true, .. }
        | Profile::ConsoleRead { hardened: true }
        | Profile::Ipc { hardened: true }
        | Profile::Spawn { hardened: true, .. }
        | Profile::NestedSyscall { hardened: true }
        | Profile::Smp { hardened: true }
        | Profile::ApicIpi { hardened: true }
        | Profile::ApicTlb { hardened: true }
        | Profile::ApicTlbRange { hardened: true }
        | Profile::ApRing3 { hardened: true }
        | Profile::ApQueue { hardened: true }
        | Profile::ApStress { hardened: true }
        | Profile::ApWake { hardened: true }
        | Profile::Display { hardened: true, .. }
        | Profile::ApOwner { hardened: true }
        | Profile::ApSyscall { hardened: true }
        | Profile::ApElf { hardened: true, .. }
        | Profile::Vfs { hardened: true }
        | Profile::SmpLock { hardened: true }
        | Profile::SmpAllocator { hardened: true }
        | Profile::SmpIpc { hardened: true }
        | Profile::ScopedMmio { hardened: true } => "max",
        Profile::User("address-spaces", _)
        | Profile::Native
        | Profile::Elf
        | Profile::Shell
        | Profile::Initramfs => "qemu64,+smep,+smap",
        _ => "qemu64",
    };
    let console_read = matches!(profile, Profile::ConsoleRead { .. });
    let mut unchanged_disk = None;
    let mut qemu = qemu(iso, &vars, memory, cpus, vga, cpu);
    if matches!(
        profile,
        Profile::PciHotplug { .. }
            | Profile::PciAssign { .. }
            | Profile::VirtioMmio
            | Profile::VirtioRead { .. }
            | Profile::VirtioGpt(_)
            | Profile::VirtioFat32 { .. }
            | Profile::VirtioFlush { .. }
            | Profile::VirtioWrite { .. }
            | Profile::VirtioRoot(_)
            | Profile::VirtioRootCommit { .. }
            | Profile::VirtioFile
            | Profile::VirtioVolume { .. }
            | Profile::VirtioInventory { .. }
            | Profile::VirtioReplacement(_)
            | Profile::VirtioNamespaceEdit(_)
            | Profile::VirtioWriteAt(_)
            | Profile::VirtioStreaming { .. }
    ) {
        let reserve = match profile {
            Profile::PciAssign { open: true }
            | Profile::VirtioMmio
            | Profile::VirtioRead { .. }
            | Profile::VirtioGpt(_)
            | Profile::VirtioFat32 { .. }
            | Profile::VirtioFlush { .. }
            | Profile::VirtioWrite { .. }
            | Profile::VirtioRoot(_)
            | Profile::VirtioRootCommit { .. }
            | Profile::VirtioFile
            | Profile::VirtioVolume { .. }
            | Profile::VirtioInventory { .. }
            | Profile::VirtioReplacement(_)
            | Profile::VirtioNamespaceEdit(_)
            | Profile::VirtioWriteAt(_)
            | Profile::VirtioStreaming { .. } => ",mem-reserve=1M,pref64-reserve=1M",
            Profile::PciAssign { open: false } => ",mem-reserve=0,pref64-reserve=0",
            _ => "",
        };
        qemu.args(["-device", &format!("pcie-root-port,id=p416rp,bus=pcie.0,addr=0x6,slot=6,chassis=6,bus-reserve=1{reserve}")]);
    }
    if matches!(
        profile,
        Profile::Pci { attached: true }
            | Profile::PciHotplug { attached: true }
            | Profile::PciAssign { .. }
            | Profile::VirtioMmio
            | Profile::VirtioRead { attached: true }
            | Profile::VirtioGpt(_)
            | Profile::VirtioFat32 { .. }
            | Profile::VirtioFlush { .. }
            | Profile::VirtioRoot(_)
            | Profile::VirtioFile
    ) {
        let disk = output.join("virtio-probe.raw");
        if matches!(profile, Profile::VirtioFile) {
            virtio_file::write_image(&disk)?;
        } else if let Profile::VirtioRoot(copies) = profile {
            virtio_root::write_image(&disk, copies)?;
        } else if let Profile::VirtioFat32 { corrupt } = profile {
            virtio_fat32::write_image(&disk, corrupt)?;
        } else if let Profile::VirtioGpt(copies) = profile {
            virtio_gpt::write_image(&disk, copies)?;
        } else if matches!(
            profile,
            Profile::VirtioRead { .. } | Profile::VirtioFlush { .. }
        ) {
            pci_hotplug::write_readonly_probe_image(&disk)?;
        } else {
            File::create(&disk)?.set_len(512)?;
        }
        if matches!(
            profile,
            Profile::VirtioFlush { .. } | Profile::VirtioRoot(_) | Profile::VirtioFile
        ) {
            unchanged_disk = Some((disk.clone(), fs::read(&disk)?));
        }
        let path = disk.to_string_lossy().replace(',', ",,");
        let media = match profile {
            Profile::VirtioFlush { readonly: false } => {
                "cache=writeback,werror=report,rerror=report"
            }
            Profile::VirtioFlush { readonly: true } => {
                "readonly=on,cache=writeback,werror=report,rerror=report"
            }
            _ => "readonly=on",
        };
        qemu.args([
            "-drive",
            &format!("if=none,id=pci-probe,format=raw,{media},file={path}"),
        ]);
    }
    if matches!(profile, Profile::Pci { attached: true }) {
        qemu.args([
            "-device",
            "virtio-blk-pci,bus=pcie.0,addr=0x6,drive=pci-probe,disable-legacy=on",
        ]);
    }
    const WRITEBACK: &str = "cache=writeback,werror=report,rerror=report";
    const READONLY_WRITEBACK: &str = "readonly=on,cache=writeback,werror=report,rerror=report";
    let media = match profile {
        Profile::VirtioWrite { reopen } | Profile::VirtioRootCommit { reopen } => Some(if reopen {
            READONLY_WRITEBACK
        } else {
            WRITEBACK
        }),
        Profile::VirtioNamespaceEdit(phase) => Some(if phase.reopen {
            READONLY_WRITEBACK
        } else {
            WRITEBACK
        }),
        Profile::VirtioWriteAt(phase) => Some(if phase.reopen {
            READONLY_WRITEBACK
        } else {
            WRITEBACK
        }),
        Profile::VirtioStreaming { reopen } => Some(if reopen {
            READONLY_WRITEBACK
        } else {
            WRITEBACK
        }),
        Profile::VirtioReplacement(phase) => Some(if phase.readonly() {
            READONLY_WRITEBACK
        } else {
            WRITEBACK
        }),
        Profile::VirtioVolume { .. } | Profile::VirtioInventory { .. } => Some("readonly=on"),
        _ => None,
    };
    if let Some(media) = media {
        let disk = write_disk.ok_or("missing disposable VirtIO disk")?;
        let path = disk.path().to_string_lossy().replace(',', ",,");
        qemu.args([
            "-drive",
            &format!("if=none,id=pci-probe,format=raw,{media},file={path}"),
        ]);
    }
    let qmp = if matches!(
        profile,
        Profile::PciHotplug { attached: true }
            | Profile::PciAssign { .. }
            | Profile::VirtioMmio
            | Profile::VirtioRead { attached: true }
            | Profile::VirtioGpt(_)
            | Profile::VirtioFat32 { .. }
            | Profile::VirtioFlush { .. }
            | Profile::VirtioWrite { .. }
            | Profile::VirtioRoot(_)
            | Profile::VirtioRootCommit { .. }
            | Profile::VirtioFile
            | Profile::VirtioVolume { .. }
            | Profile::VirtioInventory { .. }
            | Profile::VirtioReplacement(_)
            | Profile::VirtioNamespaceEdit(_)
            | Profile::VirtioWriteAt(_)
            | Profile::VirtioStreaming { .. }
    ) {
        let endpoint = pci_hotplug::Endpoint::create()?;
        qemu.args(["-qmp", &endpoint.qemu_argument()]);
        Some(endpoint)
    } else {
        None
    };
    storage_trace(
        &mut qemu,
        &output,
        id,
        TraceSource::Fixture(profile),
        std::env::var_os("BNIX_STORAGE_QEMU_TRACE").as_deref(),
    )?;
    let mut child = qemu
        .args([
            "-serial",
            "stdio",
            "-device",
            "isa-debug-exit,iobase=0xf4,iosize=4",
        ])
        .stdin(if console_read {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(File::create(&serial_path)?)
        .stderr(File::create(&stderr_path)?)
        .spawn()?;
    let start = Instant::now();
    let mut device_reply_lost = false;
    if let Some(endpoint) = &qmp {
        match endpoint.attach(
            &serial_path,
            matches!(
                profile,
                Profile::VirtioMmio
                    | Profile::VirtioRead { .. }
                    | Profile::VirtioGpt(_)
                    | Profile::VirtioFat32 { .. }
                    | Profile::VirtioFlush { .. }
                    | Profile::VirtioWrite { .. }
                    | Profile::VirtioRoot(_)
                    | Profile::VirtioRootCommit { .. }
                    | Profile::VirtioFile
                    | Profile::VirtioVolume { .. }
                    | Profile::VirtioInventory { .. }
                    | Profile::VirtioReplacement(_)
                    | Profile::VirtioNamespaceEdit(_)
                    | Profile::VirtioWriteAt(_)
                    | Profile::VirtioStreaming { .. }
            ),
        ) {
            Ok(pci_hotplug::AttachReply::Confirmed) => {}
            Ok(pci_hotplug::AttachReply::LostAfterDeviceAdd) => device_reply_lost = true,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{id}: {error}; see {} and {}",
                    serial_path.display(),
                    stderr_path.display()
                )
                .into());
            }
        }
    }
    // The 32 MiB case performs 65,536 data-sector writes and rereads both
    // complete trees. The initial 120-second measurement allowance applies
    // only to this distinct host workload; all guest I/O deadlines stay fixed.
    let timeout = if matches!(profile, Profile::VirtioStreaming { .. }) {
        Duration::from_secs(120)
    } else {
        TIMEOUT
    };
    let mut input_sent = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => {
                if console_read && !input_sent {
                    let input = child.stdin.as_mut().expect("piped guest input");
                    match console_input::respond_when_armed(&serial_path, input) {
                        Ok(sent) => input_sent = sent,
                        Err(error) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err(format!("{id}: serial input failed: {error}").into());
                        }
                    }
                }
                thread::sleep(Duration::from_millis(50));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                let report = format!("timeout after {timeout:?}");
                fs::write(output.join(format!("{id}.result.txt")), &report)?;
                return Err(format!("{id}: {report}, see {}", serial_path.display()).into());
            }
        }
    };
    if let Some((disk, before)) = unchanged_disk {
        if fs::read(&disk)? != before {
            return Err(format!("{id}: the disposable block fixture changed").into());
        }
    }
    let serial = String::from_utf8_lossy(&fs::read(&serial_path)?).into_owned();
    let verdict = match initramfs::expected_rejection(id) {
        Some(expected) => initramfs::rejection_verdict(&serial, status.code(), expected),
        None => verdict(profile, &serial, status.code(), vga, memory)
            .and_then(|()| hardware_bootstrap_verdict(profile, &serial, cpus)),
    };
    if device_reply_lost && verdict.is_ok() {
        // The device was observed in the exact profile's serial verdict and
        // QEMU exited on its own with the expected debug exit status.
        println!("{id}: guest confirmed device attachment after the QMP reply was lost");
    }
    let report = format!(
        "{} {id} {status} {:.2?}\n",
        if verdict.is_ok() { "PASS" } else { "FAIL" },
        start.elapsed()
    );
    fs::write(output.join(format!("{id}.result.txt")), &report)?;
    print!("{report}");
    verdict.map_err(|error| {
        format!(
            "{id}: {error}; see {} and {}",
            serial_path.display(),
            stderr_path.display()
        )
        .into()
    })
}

fn hardware_bootstrap_verdict(profile: Profile, serial: &str, cpus: u8) -> Result {
    let (prefix, expected, before_ready) = match profile {
        Profile::Smp { .. } => {
            let aps = cpus.checked_sub(1).ok_or("invalid SMP profile CPU count")?;
            const REGISTRY: &str = "BNIX_CPU_REGISTRY_OK ";
            let expected = format!(
                "{REGISTRY}cpus={cpus} bsp_slot=0 registered={cpus} ap_rsp0={aps} native_owners=1"
            );
            let mut registered = serial.lines().filter(|line| line.starts_with(REGISTRY));
            let (before_online, _) = serial
                .split_once("BNIX_SMP_ONLINE ")
                .ok_or("missing SMP online evidence")?;
            if registered.next() != Some(expected.as_str())
                || registered.next().is_some()
                || !before_online.lines().any(|line| line == expected)
            {
                return Err(format!("missing ordered CPU registry evidence {expected:?}").into());
            }
            (
                "BNIX_SMP_ONLINE ",
                format!("BNIX_SMP_ONLINE cpus={cpus} aps={aps} work={aps} guards={cpus}"),
                true,
            )
        }
        Profile::ApicIpi { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let aps = cpus - 1;
            (
                "BNIX_APIC_IPI_OK ",
                format!("BNIX_APIC_IPI_OK cpus={cpus} sent={aps} ack={aps} eoi={aps} if=masked"),
                false,
            )
        }
        Profile::ApicTlb { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let aps = cpus - 1;
            (
                "BNIX_APIC_TLB_OK ",
                format!(
                    "BNIX_APIC_TLB_OK cpus={cpus} warm={aps} stale={aps} invalidated={aps} updated={aps} frames=restored"
                ),
                false,
            )
        }
        Profile::ApicTlbRange { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let aps = cpus - 1;
            let ipis = aps * 2;
            let values = aps * 4;
            (
                "BNIX_AP_TLB_RANGE_OK ",
                format!("BNIX_AP_TLB_RANGE_OK cpus={cpus} aps={aps} pages=2 epochs=2 ipis={ipis} stale={values} updated={values} stale_rejected={aps} frames=restored"),
                false,
            )
        }
        Profile::ApRing3 { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            (
                "BNIX_AP_RING3_OK ",
                format!("BNIX_AP_RING3_OK cpus={cpus} ap=1 cpl=3 gates=1 rsp0=guarded roots=restored frames=restored"),
                false,
            )
        }
        Profile::ApQueue { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            (
                "BNIX_AP_QUEUE_OK ",
                format!("BNIX_AP_QUEUE_OK cpus={cpus} ap=1 ipis=1 jobs=2 roots=2 returns=2 isolated=1 frames=restored"),
                false,
            )
        }
        Profile::ApStress { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let aps = cpus - 1;
            let jobs = aps * 2;
            (
                "BNIX_AP_STRESS_OK ",
                format!("BNIX_AP_STRESS_OK cpus={cpus} aps={aps} ipis={aps} jobs={jobs} tls=isolated fpu=isolated roots=restored frames=restored"),
                false,
            )
        }
        Profile::ApWake { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let aps = cpus - 1;
            let requests = aps * 2;
            (
                "BNIX_AP_WAKE_OK ",
                format!("BNIX_AP_WAKE_OK cpus={cpus} aps={aps} rounds=2 requests={requests} wakes={requests} acks={requests} if=masked"),
                false,
            )
        }
        Profile::ApOwner { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let wrong_ap = u8::from(cpus > 2);
            (
                "BNIX_AP_OWNER_OK ",
                format!("BNIX_AP_OWNER_OK cpus={cpus} ap=1 grants=2 claims=2 wrong=2 wrong_ap={wrong_ap} duplicate=2 runs=2 retained=1 frames=restored"),
                false,
            )
        }
        Profile::ApSyscall { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let aps = (cpus - 1).min(2);
            let calls = aps * 2;
            let overlap = u8::from(aps == 2);
            (
                "BNIX_AP_SYSCALL_OK ",
                format!("BNIX_AP_SYSCALL_OK cpus={cpus} aps={aps} calls={calls} returns={aps} overlap={overlap} fs=preserved gs=preserved xmm=preserved roots=restored frames=restored"),
                false,
            )
        }
        Profile::ApElf { hardened, mode } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            match mode {
                ApElfMode::Wake => (
                    "BNIX_AP_ELF_WAKE_OK ",
                    format!("BNIX_AP_ELF_WAKE_OK cpus={cpus} ap_slot=1 jobs=2 wakes=2 stale=1 exits=23,29 if=masked roots=restored frames=restored"),
                    false,
                ),
                ApElfMode::Single => (
                    "BNIX_AP_ELF_OK ",
                    format!("BNIX_AP_ELF_OK cpus={cpus} ap_slot=1 elf=/bin/shell exit=23 if=masked root=restored frames=restored"),
                    false,
                ),
                ApElfMode::Fault => (
                    "BNIX_AP_ELF_FAULT_OK ",
                    format!("BNIX_AP_ELF_FAULT_OK cpus={cpus} ap_slot=1 jobs=2 wakes=2 fault=ud exit=29 if=masked roots=restored frames=restored"),
                    false,
                ),
                ApElfMode::Timer => (
                    "BNIX_AP_ELF_TIMER_OK ",
                    format!("BNIX_AP_ELF_TIMER_OK cpus={cpus} ap_slot=1 jobs=2 wakes=2 ticks=2 resumes=2 exits=31,29 eoi=2 roots=restored frames=restored"),
                    false,
                ),
                ApElfMode::Detach => (
                    "BNIX_AP_ELF_DETACH_OK ",
                    format!("BNIX_AP_ELF_DETACH_OK cpus={cpus} ap_slot=1 jobs=2 wakes=2 ticks=2 detached=2 resumes=2 exits=31,29 eoi=2 roots=restored frames=restored"),
                    false,
                ),
                ApElfMode::Interleave => (
                    "BNIX_AP_ELF_INTERLEAVE_OK ",
                    format!("BNIX_AP_ELF_INTERLEAVE_OK cpus={cpus} ap_slot=1 jobs=2 wakes=1 ticks=2 detached=2 peer_between=1 resumes=2 peer_exit=29 origin_exit=31 eoi=2 roots=restored frames=restored"),
                    false,
                ),
                ApElfMode::Concurrent => (
                    "BNIX_AP_ELF_CONCURRENT_OK ",
                    format!("BNIX_AP_ELF_CONCURRENT_OK cpus={cpus} ap_slot=1 tasks=2 bsp_exit=31 ap_exit=31 bsp_preempt=verified ap_progress=verified roots=distinct frames=restored"),
                    false,
                ),
                ApElfMode::IpcReceive => (
                    "BNIX_AP_ELF_IPC_OK ",
                    format!("BNIX_AP_ELF_IPC_OK cpus={cpus} ap_slot=1 wakes=2 parked=1 delivered=24 bad_address=1 exit=37 roots=restored frames=restored"),
                    false,
                ),
                ApElfMode::NativeContext => {
                    if serial.contains("ap-native-forbidden-output") {
                        return Err("ordinary AP fixture emitted denied console output".into());
                    }
                    (
                        "BNIX_AP_NATIVE_CONTEXT_OK ",
                        format!("BNIX_AP_NATIVE_CONTEXT_OK cpus={cpus} aps=1 tasks=2 exits=2 generations=2 denied=1 frames=recovered irq=masked"),
                        false,
                    )
                }
                ApElfMode::NativeInvalidOpcode | ApElfMode::NativePageFault => {
                    let (vector, error) = match mode {
                        ApElfMode::NativeInvalidOpcode => (6, 0),
                        _ => (14, 4),
                    };
                    (
                        "BNIX_AP_NATIVE_FAULT_OK ",
                        format!("BNIX_AP_NATIVE_FAULT_OK cpus={cpus} aps=1 tasks=2 vector={vector} error={error:#x} cr2=0x0 faults=1 healthy=29 generations=2 frames=recovered irq=masked"),
                        false,
                    )
                }
            }
        }
        Profile::SmpAllocator { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let contention = cpus - 1;
            (
                "BNIX_SMP_ALLOC_OK ",
                format!("BNIX_SMP_ALLOC_OK cpus={cpus} workers={cpus} rounds=64 frames=32 allocs=2048 frees=2048 exhausted=64 contention={contention} irq=verified conserved=1"),
                false,
            )
        }
        Profile::SmpIpc { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            (
                "BNIX_SMP_IPC_OK ",
                format!("BNIX_SMP_IPC_OK cpus={cpus} ap_slot=1 generations=2 wakes=2 delivered=1 cancelled=1 stale=2 denied=2 short=1 bytes=24 conserved=1"),
                false,
            )
        }
        Profile::SmpLock { hardened } => {
            hardware_bootstrap_verdict(Profile::Smp { hardened }, serial, cpus)?;
            let cpus = u32::from(cpus);
            let writes = cpus * 256;
            let contention = cpus - 1;
            let checksum = 256 * (cpus * (cpus + 1) / 2) + cpus * 32896;
            (
                "BNIX_SMP_LOCK_OK ",
                format!(
                    "BNIX_SMP_LOCK_OK cpus={cpus} workers={cpus} writes={writes} contention={contention} checksum={checksum} if=restored"
                ),
                false,
            )
        }
        Profile::Display { mode, .. } => (
            "BNIX_DISPLAY_PAGING ",
            match mode {
                Some((width, height)) => format!("BNIX_DISPLAY_PAGING headless=0 width={width} height={height} rw=1 nx=1 uc=1 user=0 guards=2 readback=1"),
                None => "BNIX_DISPLAY_PAGING headless=1 mapped=0".into(),
            },
            true,
        ),
        Profile::ScopedMmio { .. } => (
            "BNIX_SCOPED_MMIO_OK ",
            "BNIX_SCOPED_MMIO_OK physical=0xfee00000 id=0 supervisor=rw-nx cache=uc frames=restored".into(),
            false,
        ),
        Profile::Pci { attached } => (
            "BNIX_PCI_BOOTSTRAP ",
            if attached {
                "BNIX_PCI_BOOTSTRAP bdf=00:06.0 vendor=1af4 device=1042 header=00 caps=1"
            } else {
                "BNIX_PCI_BOOTSTRAP target=absent"
            }
            .to_owned(),
            false,
        ),
        _ => return Ok(()),
    };
    let (before, after) = serial.split_once(READY).ok_or("missing boot readiness")?;
    let (required, unexpected) = if before_ready {
        (before, after)
    } else {
        (after, before)
    };
    let mut diagnostics = required.lines().filter(|line| line.starts_with(prefix));
    if diagnostics.next() != Some(expected.as_str())
        || diagnostics.next().is_some()
        || unexpected.lines().any(|line| line.starts_with(prefix))
    {
        return Err(format!("missing ordered hardware evidence {expected:?}").into());
    }
    Ok(())
}

fn verdict(profile: Profile, serial: &str, status: Option<i32>, vga: bool, memory: u32) -> Result {
    let lines: Vec<&str> = serial.lines().collect();
    let Some(ready) = lines.iter().position(|line| *line == READY) else {
        return Err("missing boot-ready marker".into());
    };
    let before_ready = &lines[..ready];
    let after_ready = &lines[ready + 1..];
    if status != Some(33) || serial.contains("BNIX_PANIC") || after_ready.contains(&READY) {
        return Err("invalid debug exit, panic, or duplicate boot marker".into());
    }
    if !before_ready
        .iter()
        .any(|line| line.ends_with("B-nix OS 2.0.0-dev x86_64"))
        || !before_ready
            .iter()
            .any(|line| line.starts_with("BNIX_METADATA uefi64 "))
        || !before_ready
            .iter()
            .filter_map(|line| line.strip_prefix("BNIX_PIT ticks="))
            .any(|ticks| ticks.parse::<u64>().is_ok_and(|value| value >= 2))
    {
        return Err("missing kernel identity, UEFI metadata, or two timer interrupts".into());
    }
    let framebuffer_ok = if vga {
        before_ready
            .iter()
            .any(|line| line.starts_with("BNIX_FB_OK "))
    } else {
        before_ready.contains(&"BNIX_FB_UNAVAILABLE")
    };
    if !framebuffer_ok {
        return Err("unexpected framebuffer state".into());
    }
    let installed_root = before_ready.iter().find_map(|line| {
        let (root, rest) = line
            .strip_prefix("BNIX_VMM_READY root=0x")?
            .split_once(" previous=0x")?;
        let previous = rest.strip_suffix(" nxe=1 wp=1")?;
        Some((
            u64::from_str_radix(root, 16).ok()?,
            u64::from_str_radix(previous, 16).ok()?,
        ))
    });
    if !installed_root.is_some_and(|(root, previous)| {
        root != 0 && root.is_multiple_of(4096) && previous != 0 && root != previous
    }) {
        return Err("missing independent CR3 root or NX/WP protection".into());
    }
    if !before_ready.contains(&"BNIX_STACKS_READY guards=5 limine=unmapped") {
        return Err("missing guarded-stack verification".into());
    }
    if !before_ready.contains(&"BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144") {
        return Err("missing initialized kernel heap".into());
    }
    let init_evidence: Vec<_> = before_ready
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_INIT") || line.starts_with("init: "))
        .collect();
    if init_evidence
        != [
            "BNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx",
            "init: native userspace started",
            "BNIX_INIT_READY abi=1 exit=0 frames=restored",
        ]
    {
        return Err(
            "missing ordered module lookup, Ring 3 init and frame recovery evidence".into(),
        );
    }
    let exceptions: Vec<_> = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_EXCEPTION "))
        .collect();
    if matches!(
        profile,
        Profile::Native
            | Profile::Initramfs
            | Profile::Shell
            | Profile::Scheduler
            | Profile::Wakeup { .. }
            | Profile::Sleep
            | Profile::Lifecycle { hardened: true, .. }
            | Profile::ConsoleRead { hardened: true }
            | Profile::Ipc { hardened: true }
            | Profile::Spawn { hardened: true, .. }
            | Profile::NestedSyscall { hardened: true }
            | Profile::Smp { hardened: true }
            | Profile::ApicIpi { hardened: true }
            | Profile::ApicTlb { hardened: true }
            | Profile::ApicTlbRange { hardened: true }
            | Profile::ApRing3 { hardened: true }
            | Profile::ApQueue { hardened: true }
            | Profile::ApStress { hardened: true }
            | Profile::ApWake { hardened: true }
            | Profile::ApOwner { hardened: true }
            | Profile::ApSyscall { hardened: true }
            | Profile::ApElf { hardened: true, .. }
            | Profile::Vfs { hardened: true }
            | Profile::SmpLock { hardened: true }
            | Profile::SmpAllocator { hardened: true }
            | Profile::SmpIpc { hardened: true }
            | Profile::ScopedMmio { hardened: true }
    ) && !before_ready.contains(&"BNIX_USER_PROTECTIONS smep=1 smap=1")
    {
        return Err("missing SMEP/SMAP evidence".into());
    }
    if matches!(profile, Profile::Initramfs) && !exceptions.is_empty() {
        return Err("unexpected exception during init startup".into());
    }
    if matches!(profile, Profile::Native) {
        let baseline = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return native_verdict(after_ready, &exceptions, baseline);
    }
    if matches!(profile, Profile::Elf) {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return elf_verdict(after_ready, &exceptions, frames);
    }
    if let Profile::ExtendedState { fsgsbase } = profile {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return extended_state_verdict(after_ready, &exceptions, frames, fsgsbase);
    }
    if matches!(profile, Profile::NestedSyscall { .. }) {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return nested_syscall::verdict(after_ready, &exceptions, frames);
    }
    if let Profile::PciHotplug { attached } = profile {
        return pci_hotplug::verdict(after_ready, &exceptions, attached);
    }
    if let Profile::PciAssign { open } = profile {
        return pci_assignment::verdict(after_ready, &exceptions, open);
    }
    if matches!(profile, Profile::VirtioMmio) {
        return pci_hotplug::virtio_mmio_verdict(after_ready, &exceptions);
    }
    if let Profile::VirtioRead { attached } = profile {
        return pci_hotplug::virtio_read_verdict(after_ready, &exceptions, attached);
    }
    if let Profile::VirtioGpt(copies) = profile {
        return virtio_gpt::verdict(after_ready, &exceptions, copies);
    }
    if let Profile::VirtioFat32 { corrupt } = profile {
        return virtio_fat32::verdict(after_ready, &exceptions, corrupt);
    }
    if let Profile::VirtioFlush { readonly } = profile {
        return pci_hotplug::virtio_flush_verdict(after_ready, &exceptions, readonly);
    }
    if let Profile::VirtioWrite { reopen } = profile {
        return virtio_write::verdict(after_ready, &exceptions, reopen);
    }
    if let Profile::VirtioRoot(copies) = profile {
        return virtio_root::verdict(after_ready, &exceptions, copies);
    }
    if let Profile::VirtioRootCommit { reopen } = profile {
        return virtio_root_commit::verdict(after_ready, &exceptions, reopen);
    }
    if matches!(profile, Profile::VirtioFile) {
        return virtio_file::verdict(after_ready, &exceptions);
    }
    if let Profile::VirtioVolume { alias } = profile {
        return virtio_volume::verdict(after_ready, &exceptions, alias);
    }
    if let Profile::VirtioInventory { alias } = profile {
        return virtio_namespace::inventory::check(after_ready, &exceptions, alias);
    }
    if let Profile::VirtioReplacement(phase) = profile {
        return virtio_namespace::replacement::check(after_ready, &exceptions, phase);
    }
    if let Profile::VirtioNamespaceEdit(phase) = profile {
        return virtio_namespace::edit::check(after_ready, &exceptions, phase);
    }
    if let Profile::VirtioWriteAt(phase) = profile {
        return virtio_namespace::write_at::check(after_ready, &exceptions, phase);
    }
    if let Profile::VirtioStreaming { reopen } = profile {
        return virtio_namespace::streaming::check(after_ready, &exceptions, reopen);
    }
    if matches!(profile, Profile::Vfs { .. }) {
        let mut evidence = after_ready
            .iter()
            .copied()
            .filter(|line| line.starts_with("BNIX_VFS_OK "));
        let expected = "BNIX_VFS_OK processes=2 roots=distinct file_returns=16 fd_isolation=1 bad_destinations=2 cursor=unchanged reads=verified seek=verified eof=verified close=verified frames=restored";
        if exceptions.is_empty() && evidence.next() == Some(expected) && evidence.next().is_none() {
            return Ok(());
        }
        return Err("missing exact native file descriptor and frame recovery evidence".into());
    }
    if matches!(profile, Profile::Shell) {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return shell_verdict(after_ready, &exceptions, frames);
    }
    if matches!(profile, Profile::Scheduler) {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return scheduler_verdict(after_ready, &exceptions, frames);
    }
    if let Profile::Wakeup { idle } = profile {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return if idle {
            wakeup::idle_verdict(after_ready, &exceptions, frames)
        } else {
            wakeup::deadline_verdict(after_ready, &exceptions, frames)
        };
    }
    if matches!(profile, Profile::Sleep) {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return sleep::verdict(after_ready, &exceptions, frames);
    }
    if let Profile::Lifecycle { syscall, .. } = profile {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return if syscall {
            wait::verdict(after_ready, &exceptions, frames)
        } else {
            lifecycle::verdict(after_ready, &exceptions, frames)
        };
    }
    if matches!(profile, Profile::ConsoleRead { .. } | Profile::Ipc { .. }) {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return if matches!(profile, Profile::ConsoleRead { .. }) {
            console_input::verdict(after_ready, &exceptions, frames)
        } else {
            ipc::verdict(after_ready, &exceptions, frames)
        };
    }
    if let Profile::Spawn { args, .. } = profile {
        let frames = before_ready
            .iter()
            .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .and_then(|count| count.parse::<u64>().ok());
        return if args {
            spawn_args::verdict(after_ready, &exceptions, frames)
        } else {
            spawn::verdict(after_ready, &exceptions, frames)
        };
    }
    if let Profile::User(name, fault) = profile {
        if name == "address-spaces" {
            if !before_ready.contains(&"BNIX_USER_PROTECTIONS smep=1 smap=1") {
                return Err("address-space test requires active SMEP and SMAP".into());
            }
            let baseline = before_ready
                .iter()
                .find_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
                .and_then(|count| count.parse::<u64>().ok());
            return address_spaces_verdict(
                after_ready,
                &exceptions,
                installed_root.unwrap().0,
                baseline,
            );
        }
        return user_verdict(name, fault, after_ready, &exceptions);
    }
    if let Profile::Paging(name, expected) = profile {
        if let Some(error) = expected {
            return paging_fault_verdict(name, error, after_ready, &exceptions);
        }
        if !after_ready.contains(
            &"BNIX_VMM_OPS_OK mapped=1 protected=1 unmapped=1 wx_rejected=1 oom_rollback=1 range_rollback=1",
        ) {
            return Err(
                "missing mapping, protection, unmap, W^X, or allocation rollback evidence".into(),
            );
        }
    }
    if let Profile::Fault("stack-guard", _) = profile {
        return stack_guard_verdict(after_ready, &exceptions);
    }
    if let Profile::Fault(_, vector) = profile {
        let details = format!("BNIX_EXCEPTION vector={vector} error=0x0 ");
        let success = format!("BNIX_FAULT_OK vector={vector}");
        if exceptions.len() == 1
            && exceptions[0].starts_with(&details)
            && exceptions[0].contains(if vector == 8 {
                " df_ist=true "
            } else {
                " df_ist=false "
            })
            && after_ready.contains(&success.as_str())
        {
            return Ok(());
        }
        return Err(format!("missing diagnostic for vector {vector}").into());
    }
    if !exceptions.is_empty() {
        return Err("unexpected exception after boot".into());
    }
    if matches!(profile, Profile::Heap)
        && !after_ready.contains(
            &"BNIX_HEAP_OK cycles=10000 live=0 allocations=0 peak=262144 oom=1 coalesced=1",
        )
    {
        return Err("missing heap allocation, coalescing, or OOM evidence".into());
    }
    if matches!(profile, Profile::Memory) {
        let capacity = before_ready
            .iter()
            .filter_map(|line| line.strip_prefix("BNIX_PMM_FREE frames="))
            .find_map(|count| count.parse::<u64>().ok())
            .ok_or("missing PMM capacity")?;
        let requested_pages = u64::from(memory) * 256;
        if capacity <= requested_pages / 2
            || capacity >= requested_pages
            || !after_ready
                .contains(&format!("BNIX_PMM_CYCLES count=10000 available={capacity}").as_str())
            || !after_ready.contains(&"BNIX_PMM_DOUBLE_FREE rejected")
            || !after_ready
                .contains(&format!("BNIX_PMM_OOM frames={capacity} recovered=1").as_str())
        {
            return Err(
                "physical frame count, cycle accounting, double-free, or exhaustion check failed"
                    .into(),
            );
        }
        let high_frame = after_ready.iter().find_map(|line| {
            let (physical, readback) = line
                .strip_prefix("BNIX_PMM_HIGH phys=0x")?
                .split_once(" readback=0x")?;
            (readback == "face4badf00dcafe")
                .then(|| u64::from_str_radix(physical, 16).ok())
                .flatten()
        });
        if memory >= 6144
            && !high_frame.is_some_and(|frame| frame > 1 << 32 && frame.is_multiple_of(4096))
        {
            return Err(
                "missing aligned physical frame and verified write/read above 4 GiB".into(),
            );
        }
    }
    Ok(())
}

fn elf_verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let [
        "elf-probe: argv env bss ok",
        "elf-probe: argv env bss ok",
        result,
    ] = lines
    else {
        return Err("missing linked ELF executions and stack/BSS evidence".into());
    };
    let counts = result
        .strip_prefix("BNIX_ELF_OK executions=2 malformed=11 args=checked oom=rolled-back budget=");
    if exceptions.is_empty()
        && let Some((budget, restored)) = counts.and_then(|counts| counts.split_once(' '))
        && budget == "5"
        && frames.is_some_and(|count| restored == format!("frames={count} restored={count}"))
    {
        return Ok(());
    }
    Err("missing malformed ELF rejection or exact frame recovery".into())
}

fn extended_state_verdict(
    lines: &[&str],
    exceptions: &[&str],
    frames: Option<u64>,
    fsgsbase: bool,
) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing extended state frame baseline")?;
    let enabled = u8::from(fsgsbase);
    let expected = format!(
        "BNIX_EXTENDED_OK x87=isolated sse=isolated tls=isolated fsgsbase={enabled} syscall=preserved exit=0 fault=6 sibling=2 frames={frames} restored={frames}"
    );
    let [fault] = exceptions else {
        return Err("extended state probe must cause exactly one user exception".into());
    };
    if !fault.starts_with("BNIX_EXCEPTION vector=6 error=0x0 ")
        || !fault.split_whitespace().any(|field| field == "cs=0x23")
        || !lines.contains(fault)
        || lines.last() != Some(&expected.as_str())
        || lines
            .iter()
            .filter(|line| line.starts_with("BNIX_EXTENDED_OK "))
            .count()
            != 1
    {
        return Err("missing user fault, extended state isolation, or exact frame recovery".into());
    }
    Ok(())
}

fn shell_verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing native shell frame baseline")?;
    let result =
        format!("BNIX_SHELL_OK cases=5 statuses=0,0,37,127,2 frames={frames} restored={frames}");
    if !exceptions.is_empty()
        || lines
            != [
                "shell: native command executed",
                "commands: help, echo TEXT, cat PATH, exit [STATUS]",
                "shell: unknown command",
                "shell: invalid command",
                &result,
            ]
    {
        return Err("missing shell output, exit statuses or exact resource recovery".into());
    }
    Ok(())
}

fn scheduler_verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing scheduler frame baseline")?;
    let [fault] = exceptions else {
        return Err("scheduler requires exactly one contained user fault".into());
    };
    let Some(result) = lines.last().and_then(|line| {
        line.strip_prefix("BNIX_SCHEDULER_OK tasks=16 exits=15 faults=1 preemptions=")
    }) else {
        return Err("missing scheduler verdict".into());
    };
    let (counts, tail) = result
        .split_once(" registers=preserved fpu=preserved tls=preserved ac=isolated roots=distinct ")
        .ok_or("missing scheduler state-preservation evidence")?;
    let counters = counts.split_once(" min=").and_then(|(total, minimum)| {
        Some((total.parse::<u64>().ok()?, minimum.parse::<u64>().ok()?))
    });
    if !counters.is_some_and(|(total, minimum)| minimum > 0 && minimum <= total / 16)
        || tail != format!("frames={frames} restored={frames}")
        || !fault.starts_with("BNIX_EXCEPTION vector=6 error=0x0 ")
        || !fault.split_whitespace().any(|field| field == "cs=0x23")
        || !lines.contains(fault)
        || lines
            .iter()
            .filter(|line| line.starts_with("BNIX_SCHEDULER_OK "))
            .count()
            != 1
    {
        return Err("missing preemption, contained CPL3 fault or exact frame recovery".into());
    }
    Ok(())
}

fn native_verdict(lines: &[&str], exceptions: &[&str], baseline: Option<u64>) -> Result {
    let [
        "native-console",
        "BNIX_NATIVE_CALLS exit=42 rejected=8 flags=clean",
        pf,
        "BNIX_NATIVE_FAULT vector=14 frames=restored",
        ud,
        "BNIX_NATIVE_FAULT vector=6 frames=restored",
        "BNIX_NATIVE_BAD_RETURN frames=restored",
        "BNIX_NATIVE_SIBLING exit=23 frames=restored",
        done,
    ] = lines
    else {
        return Err("missing ordered syscall and process termination evidence".into());
    };
    if exceptions == [*pf, *ud]
        && pf.starts_with("BNIX_EXCEPTION vector=14 error=0x4 ")
        && pf.contains(" cs=0x23 ")
        && pf.ends_with(" cr2=0x602000")
        && ud.starts_with("BNIX_EXCEPTION vector=6 error=0x0 ")
        && ud.contains(" cs=0x23 ")
        && baseline.is_some_and(|count| {
            *done
                == format!("BNIX_NATIVE_OK cycles=1000 rollback=1 frames={count} restored={count}")
        })
    {
        return Ok(());
    }
    Err("missing user fault evidence or exact frame recovery".into())
}

fn user_verdict(
    name: &str,
    fault: Option<(u8, u8)>,
    lines: &[&str],
    exceptions: &[&str],
) -> Result {
    let armed = format!("BNIX_USER_ARMED case={name} target=");
    let Some((index, target)) = lines.iter().enumerate().find_map(|(index, line)| {
        let target = line.strip_prefix(&armed)?;
        let value = u64::from_str_radix(target.strip_prefix("0x")?, 16).ok()?;
        Some((index, (target, value)))
    }) else {
        return Err("Ring 3 case was not armed".into());
    };
    let (target, address) = target;
    let evidence = &lines[index + 1..];
    if let Some((vector, code)) = fault {
        let details = format!("BNIX_EXCEPTION vector={vector} error={code:#x} ");
        let success = format!(
            "BNIX_USER_FAULT_OK case={name} vector={vector} error={code:#x} stack=rsp0 target={target}"
        );
        let address_valid = match name {
            "ring3-supervisor" | "ring3-supervisor-write" => {
                address >= 0xffff_8000_0000_0000 && address.is_multiple_of(4096)
            }
            "ring3-nx" => address == 0x0040_2000,
            "ring3-cli" => address == 0,
            "ring3-foreign" => {
                address == 0x0060_2000
                    && matches!(&lines[..index], [marker] if foreign_roots(marker).is_some())
            }
            _ => false,
        };
        if let [event, marker] = evidence
            && address_valid
            && exceptions == [*event]
            && event.starts_with(&details)
            && event.contains(" cs=0x23 ")
            && (vector != 14 || event.ends_with(&format!(" cr2={target}")))
            && (name != "ring3-nx" || event.contains(&format!(" rip={target} ")))
            && *marker == success
        {
            return Ok(());
        }
        return Err(format!("missing matching Ring 3 hardware fault for {name}").into());
    }
    if address == 0
        && exceptions.is_empty()
        && evidence
            == [
                "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=reply",
                "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=exit",
                "BNIX_USER_OK return=bsp frames=restored",
            ]
    {
        return Ok(());
    }
    Err("missing ordered Ring 3 round trip and frame cleanup evidence".into())
}

fn root_field(field: &str, label: &str) -> Option<u64> {
    let value = u64::from_str_radix(field.strip_prefix(label)?.strip_prefix("0x")?, 16).ok()?;
    (value != 0 && value.is_multiple_of(4096)).then_some(value)
}

fn foreign_roots(marker: &str) -> Option<()> {
    let roots = marker.strip_prefix("BNIX_SPACE_FOREIGN ")?;
    let (owner, reader) = roots.split_once(' ')?;
    (root_field(owner, "owner=")? != root_field(reader, "reader=")?).then_some(())
}

fn address_spaces_verdict(
    lines: &[&str],
    exceptions: &[&str],
    kernel_root: u64,
    baseline: Option<u64>,
) -> Result {
    let [roots, gates @ .., done] = lines else {
        return Err("missing process roots or teardown evidence".into());
    };
    let valid_roots = || {
        let mut fields = roots.strip_prefix("BNIX_SPACE_ROOTS ")?.split(' ');
        let kernel = root_field(fields.next()?, "kernel=")?;
        let a = root_field(fields.next()?, "a=")?;
        let b = root_field(fields.next()?, "b=")?;
        (fields.next().is_none() && kernel == kernel_root && a != b && a != kernel && b != kernel)
            .then_some(())
    };
    let pair = [
        "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=reply",
        "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=exit",
    ];
    if exceptions.is_empty()
        && valid_roots().is_some()
        && gates.len() == 6
        && gates.chunks_exact(2).all(|gates| gates == pair)
        && baseline.is_some_and(|count| {
            *done
                == format!(
                "BNIX_SPACE_OK runs=3 copy=checked oom=rolled-back cycles=1000 frames={count} restored={count}"
                )
        })
    {
        return Ok(());
    }
    Err("missing distinct CR3 roots, user entries, checked copies, or restored frames".into())
}

fn paging_fault_verdict(name: &str, error: u8, lines: &[&str], exceptions: &[&str]) -> Result {
    let armed = format!("BNIX_VMM_ARMED case={name} addr=");
    let Some(address) = lines.iter().find_map(|line| line.strip_prefix(&armed)) else {
        return Err("paging fault case was not armed".into());
    };
    let parsed = address
        .strip_prefix("0x")
        .and_then(|hex| u64::from_str_radix(hex, 16).ok());
    let details = format!("BNIX_EXCEPTION vector=14 error={error:#x} ");
    let target = format!(" cr2={address}");
    let success = format!("BNIX_VMM_FAULT_OK case={name} error={error:#x} addr={address}");
    if parsed.is_some_and(|value| value >= 0xffff_8000_0000_0000 && value.is_multiple_of(4096))
        && exceptions.len() == 1
        && exceptions[0].starts_with(&details)
        && exceptions[0].ends_with(&target)
        && lines.contains(&success.as_str())
    {
        Ok(())
    } else {
        Err(format!("missing matching processor page fault for {name}").into())
    }
}

fn stack_guard_verdict(lines: &[&str], exceptions: &[&str]) -> Result {
    let armed = lines.iter().find_map(|line| {
        let (start, end) = line
            .strip_prefix("BNIX_STACK_GUARD_ARMED start=0x")?
            .split_once(" end=0x")?;
        Some((
            u64::from_str_radix(start, 16).ok()?,
            u64::from_str_radix(end, 16).ok()?,
        ))
    });
    if let (Some((start, end)), [event]) = (armed, exceptions)
        && start >= 0xffff_8000_0000_0000
        && start.is_multiple_of(4096)
        && start.checked_add(4096) == Some(end)
        && event.starts_with("BNIX_EXCEPTION vector=8 error=0x0 ")
        && event.contains(" df_ist=true ")
        && let Some((_, cr2)) = event.rsplit_once(" cr2=0x")
        && u64::from_str_radix(cr2, 16).is_ok_and(|fault| (start..end).contains(&fault))
        && lines.contains(&format!("BNIX_STACK_GUARD_FAULT cr2=0x{cr2}").as_str())
    {
        return Ok(());
    }
    Err("missing double fault on IST1 with CR2 in the BSP guard page".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_trace_selects_uart_only_for_diagnosed_writer_profiles() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let output =
            std::env::temp_dir().join(format!("bnix,trace-{}-{nonce}", std::process::id()));
        fs::create_dir(&output).unwrap();
        let commit = Profile::VirtioStreaming { reopen: false };
        let reopen = Profile::VirtioStreaming { reopen: true };
        let unlink = |reopen| {
            TraceSource::Fixture(Profile::VirtioNamespaceEdit(
                virtio_namespace::edit::Phase {
                    operation: virtio_namespace::edit::Operation::Unlink,
                    reopen,
                },
            ))
        };
        let base = concat!(
            "virtio_queue_notify\nvirtio_blk_handle_read\nvirtio_blk_handle_write\n",
            "virtio_blk_req_complete\nvirtqueue_fill\nvirtqueue_flush\n",
            "file_paio_submit\nthread_pool_submit\nthread_pool_complete\n",
            "file_flush_fdatasync_failed\n",
        );
        for (id, source, setting, expected) in [
            (
                "commit",
                TraceSource::Fixture(commit),
                Some("1"),
                Some("serial_write\n"),
            ),
            ("reopen", TraceSource::Fixture(reopen), Some("1"), Some("")),
            ("unlink", unlink(false), Some("1"), Some("serial_write\n")),
            ("unlink-reopen", unlink(true), Some("1"), Some("")),
            ("unlink-off", unlink(false), None, None),
            ("hotplug", TraceSource::Hotplug, Some("1"), Some("")),
            (
                "native-restart-7-commit-qemu64",
                TraceSource::Hotplug,
                Some("1"),
                Some("serial_write\n"),
            ),
            (
                "native-restart-8-commit-max",
                TraceSource::Hotplug,
                Some("1"),
                Some("serial_write\n"),
            ),
            (
                "native-restart-7-reopen-max",
                TraceSource::Hotplug,
                Some("1"),
                Some(""),
            ),
            (
                "native-restart-07-commit-max",
                TraceSource::Hotplug,
                Some("1"),
                Some(""),
            ),
            (
                "native-restart-9-commit-max",
                TraceSource::Hotplug,
                Some("1"),
                Some(""),
            ),
            (
                "native-multi-max",
                TraceSource::Hotplug,
                Some("1"),
                Some("serial_write\n"),
            ),
            (
                "native-rename-qemu64",
                TraceSource::Hotplug,
                Some("1"),
                Some("serial_write\n"),
            ),
            (
                "native-multi-reopen-max",
                TraceSource::Hotplug,
                Some("1"),
                Some(""),
            ),
            (
                "native-rename-readonly-refused-max",
                TraceSource::Hotplug,
                Some("1"),
                Some(""),
            ),
            ("native-multi-qemu64", TraceSource::Hotplug, None, None),
            (
                "native-restart-2-commit-max",
                TraceSource::Hotplug,
                None,
                None,
            ),
            (
                "normal",
                TraceSource::Fixture(Profile::Normal),
                Some("1"),
                None,
            ),
            ("unset", TraceSource::Fixture(commit), None, None),
            ("off", TraceSource::Hotplug, Some("0"), None),
        ] {
            let mut command = Command::new("qemu-system-x86_64");
            storage_trace(
                &mut command,
                &output,
                id,
                source,
                setting.map(std::ffi::OsStr::new),
            )
            .unwrap();
            let path = output.join(format!("{id}.qemu.trace.events"));
            let mut args = command.get_args();
            if let Some(extra) = expected {
                assert_eq!(fs::read_to_string(&path).unwrap(), format!("{base}{extra}"));
                let dir = output.to_string_lossy().replace(',', ",,");
                let target =
                    format!("events={dir}/{id}.qemu.trace.events,file={dir}/{id}.qemu.trace.log");
                if matches!(
                    id,
                    "native-restart-7-commit-qemu64" | "native-restart-8-commit-max"
                ) {
                    assert_eq!(args.next(), Some(std::ffi::OsStr::new("-msg")));
                    assert_eq!(args.next(), Some(std::ffi::OsStr::new("timestamp=on")));
                }
                assert_eq!(args.next(), Some(std::ffi::OsStr::new("-trace")));
                assert_eq!(args.next(), Some(std::ffi::OsStr::new(&target)));
                fs::remove_file(path).unwrap();
            } else {
                assert!(!path.exists());
            }
            assert!(args.next().is_none());
        }
        fs::remove_dir(output).unwrap();
    }

    #[test]
    fn hardware_profiles_require_matching_guest_diagnostics() {
        let smp = concat!(
            "BNIX_CPU_REGISTRY_OK cpus=4 bsp_slot=0 registered=4 ap_rsp0=3 native_owners=1\n",
            "BNIX_SMP_ONLINE cpus=4 aps=3 work=3 guards=4\nBNIX_BOOT_OK\n",
        );
        let four_cpus = Profile::Smp { hardened: false };
        assert!(hardware_bootstrap_verdict(four_cpus, smp, 4).is_ok());
        assert!(hardware_bootstrap_verdict(four_cpus, smp, 2).is_err());
        let present = "BNIX_BOOT_OK\nBNIX_PCI_BOOTSTRAP bdf=00:06.0 vendor=1af4 device=1042 header=00 caps=1\n";
        let absent = "BNIX_BOOT_OK\nBNIX_PCI_BOOTSTRAP target=absent\n";
        assert!(hardware_bootstrap_verdict(Profile::Pci { attached: true }, present, 1).is_ok());
        assert!(hardware_bootstrap_verdict(Profile::Pci { attached: false }, present, 1).is_err());
        assert!(hardware_bootstrap_verdict(Profile::Pci { attached: false }, absent, 1).is_ok());
        assert!(hardware_bootstrap_verdict(Profile::Pci { attached: true }, absent, 1).is_err());
    }

    #[test]
    fn restored_smp_profiles_require_exact_ordered_evidence() {
        let bootstrap = concat!(
            "BNIX_CPU_REGISTRY_OK cpus=4 bsp_slot=0 registered=4 ap_rsp0=3 native_owners=1\n",
            "BNIX_SMP_ONLINE cpus=4 aps=3 work=3 guards=4\n",
        );
        let cases = [
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::Detach,
                },
                "BNIX_AP_ELF_DETACH_OK cpus=4 ap_slot=1 jobs=2 wakes=2 ticks=2 detached=2 resumes=2 exits=31,29 eoi=2 roots=restored frames=restored",
            ),
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::Interleave,
                },
                "BNIX_AP_ELF_INTERLEAVE_OK cpus=4 ap_slot=1 jobs=2 wakes=1 ticks=2 detached=2 peer_between=1 resumes=2 peer_exit=29 origin_exit=31 eoi=2 roots=restored frames=restored",
            ),
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::Concurrent,
                },
                "BNIX_AP_ELF_CONCURRENT_OK cpus=4 ap_slot=1 tasks=2 bsp_exit=31 ap_exit=31 bsp_preempt=verified ap_progress=verified roots=distinct frames=restored",
            ),
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::IpcReceive,
                },
                "BNIX_AP_ELF_IPC_OK cpus=4 ap_slot=1 wakes=2 parked=1 delivered=24 bad_address=1 exit=37 roots=restored frames=restored",
            ),
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::NativeContext,
                },
                "BNIX_AP_NATIVE_CONTEXT_OK cpus=4 aps=1 tasks=2 exits=2 generations=2 denied=1 frames=recovered irq=masked",
            ),
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::NativeInvalidOpcode,
                },
                "BNIX_AP_NATIVE_FAULT_OK cpus=4 aps=1 tasks=2 vector=6 error=0x0 cr2=0x0 faults=1 healthy=29 generations=2 frames=recovered irq=masked",
            ),
            (
                Profile::ApElf {
                    hardened: true,
                    mode: ApElfMode::NativePageFault,
                },
                "BNIX_AP_NATIVE_FAULT_OK cpus=4 aps=1 tasks=2 vector=14 error=0x4 cr2=0x0 faults=1 healthy=29 generations=2 frames=recovered irq=masked",
            ),
            (
                Profile::SmpAllocator { hardened: true },
                "BNIX_SMP_ALLOC_OK cpus=4 workers=4 rounds=64 frames=32 allocs=2048 frees=2048 exhausted=64 contention=3 irq=verified conserved=1",
            ),
            (
                Profile::SmpIpc { hardened: true },
                "BNIX_SMP_IPC_OK cpus=4 ap_slot=1 generations=2 wakes=2 delivered=1 cancelled=1 stale=2 denied=2 short=1 bytes=24 conserved=1",
            ),
        ];
        for (profile, marker) in cases {
            let exact = format!("{bootstrap}BNIX_BOOT_OK\n{marker}\n");
            assert!(hardware_bootstrap_verdict(profile, &exact, 4).is_ok());
            let duplicate = format!("{exact}{marker}\n");
            assert!(hardware_bootstrap_verdict(profile, &duplicate, 4).is_err());
            let premature = format!("{bootstrap}{marker}\nBNIX_BOOT_OK\n");
            assert!(hardware_bootstrap_verdict(profile, &premature, 4).is_err());
            assert!(
                hardware_bootstrap_verdict(profile, &exact.replace("cpus=4", "cpus=2"), 4).is_err()
            );
        }
    }

    #[test]
    fn native_ap_context_rejects_denied_console_output() {
        let profile = Profile::ApElf {
            hardened: true,
            mode: ApElfMode::NativeContext,
        };
        let log = concat!(
            "BNIX_CPU_REGISTRY_OK cpus=4 bsp_slot=0 registered=4 ap_rsp0=3 native_owners=1\n",
            "BNIX_SMP_ONLINE cpus=4 aps=3 work=3 guards=4\n",
            "BNIX_BOOT_OK\n",
            "BNIX_AP_NATIVE_CONTEXT_OK cpus=4 aps=1 tasks=2 exits=2 generations=2 denied=1 frames=recovered irq=masked\n",
        );
        assert!(hardware_bootstrap_verdict(profile, log, 4).is_ok());
        assert!(
            hardware_bootstrap_verdict(profile, &format!("{log}ap-native-forbidden-output\n"), 4)
                .is_err()
        );
    }

    const BOOT: &str = "B-nix OS 2.0.0-dev x86_64\nBNIX_METADATA uefi64 fixture\nBNIX_VMM_READY root=0x2000 previous=0x1000 nxe=1 wp=1\nBNIX_STACKS_READY guards=5 limine=unmapped\nBNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144\nBNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx\ninit: native userspace started\nBNIX_INIT_READY abi=1 exit=0 frames=restored\nBNIX_PIT ticks=2\nBNIX_FB_OK 800x600\nBNIX_BOOT_OK\n";

    #[test]
    fn native_verdict_requires_user_faults_and_exact_reclamation() {
        let pf = "BNIX_EXCEPTION vector=14 error=0x4 rip=0x400005 cs=0x23 frame=0xffff800000001000 df_ist=false cr2=0x602000";
        let ud = "BNIX_EXCEPTION vector=6 error=0x0 rip=0x400000 cs=0x23 frame=0xffff800000001000 df_ist=false cr2=0x0";
        let evidence = [
            "native-console",
            "BNIX_NATIVE_CALLS exit=42 rejected=8 flags=clean",
            pf,
            "BNIX_NATIVE_FAULT vector=14 frames=restored",
            ud,
            "BNIX_NATIVE_FAULT vector=6 frames=restored",
            "BNIX_NATIVE_BAD_RETURN frames=restored",
            "BNIX_NATIVE_SIBLING exit=23 frames=restored",
            "BNIX_NATIVE_OK cycles=1000 rollback=1 frames=5000 restored=5000",
        ];
        let exceptions = [pf, ud];
        assert!(native_verdict(&evidence, &exceptions, Some(5000)).is_ok());
        assert!(native_verdict(&evidence, &exceptions, Some(5001)).is_err());
        assert!(native_verdict(&evidence, &[pf], Some(5000)).is_err());
        let mut fault = evidence;
        fault[2] = "BNIX_EXCEPTION vector=14 error=0x4 rip=0x400005 cs=0x8 frame=0xffff800000001000 df_ist=false cr2=0x602000";
        assert!(native_verdict(&fault, &[fault[2], ud], Some(5000)).is_err());
    }

    #[test]
    fn extended_state_requires_expected_features_user_fault_and_frame_recovery() {
        let fault = "BNIX_EXCEPTION vector=6 error=0x0 rip=0x410000 cs=0x23";
        let result = "BNIX_EXTENDED_OK x87=isolated sse=isolated tls=isolated fsgsbase=1 syscall=preserved exit=0 fault=6 sibling=2 frames=5000 restored=5000";
        let lines = [fault, result];
        assert!(extended_state_verdict(&lines, &[fault], Some(5000), true).is_ok());
        assert!(extended_state_verdict(&lines, &[fault], Some(5000), false).is_err());
        assert!(extended_state_verdict(&lines, &[fault], Some(4999), true).is_err());
        assert!(extended_state_verdict(&lines, &[], Some(5000), true).is_err());
        let supervisor_fault = fault.replace("cs=0x23", "cs=0x8");
        let supervisor_lines = [supervisor_fault.as_str(), result];
        assert!(
            extended_state_verdict(&supervisor_lines, &supervisor_lines[..1], Some(5000), true)
                .is_err()
        );
    }

    #[test]
    fn scheduler_verdict_rejects_unproven_preemption_and_flag_isolation() {
        let fault = "BNIX_EXCEPTION vector=6 error=0x0 rip=0x400082 cs=0x23";
        let result = "BNIX_SCHEDULER_OK tasks=16 exits=15 faults=1 preemptions=96 min=6 registers=preserved fpu=preserved tls=preserved ac=isolated roots=distinct frames=5000 restored=5000";
        assert!(scheduler_verdict(&[fault, result], &[fault], Some(5000)).is_ok());
        for malformed in [
            result.replace("min=6", "min=0"),
            result.replace("min=6", "min=7"),
            result.replace(" ac=isolated", ""),
            result.replace("restored=5000", "restored=4999"),
        ] {
            assert!(scheduler_verdict(&[fault, &malformed], &[fault], Some(5000)).is_err());
        }
    }

    #[test]
    fn userspace_verdict_requires_a_hardware_fault_from_user_code() {
        let profile = Profile::User("ring3-nx", Some((14, 0x15)));
        let sample = format!(
            "{BOOT}BNIX_USER_ARMED case=ring3-nx target=0x402000\n\
             BNIX_EXCEPTION vector=14 error=0x15 rip=0x402000 cs=0x23 frame=0xffff800000001000 df_ist=false cr2=0x402000\n\
             BNIX_USER_FAULT_OK case=ring3-nx vector=14 error=0x15 stack=rsp0 target=0x402000\n"
        );
        assert!(verdict(profile, &sample, Some(33), true, 256).is_ok());
        for record in [
            sample.replace(" cs=0x23 ", " cs=0x8 "),
            sample.replace(" cr2=0x402000", " cr2=0x400000"),
            sample.replace(" rip=0x402000 ", " rip=0x400000 "),
        ] {
            assert!(verdict(profile, &record, Some(33), true, 256).is_err());
        }
    }

    #[test]
    fn process_verdict_requires_distinct_roots_and_exact_frame_recovery() {
        let mut evidence = [
            "BNIX_SPACE_ROOTS kernel=0x2000 a=0x6000 b=0x7000",
            "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=reply",
            "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=exit",
            "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=reply",
            "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=exit",
            "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=reply",
            "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=exit",
            "BNIX_SPACE_OK runs=3 copy=checked oom=rolled-back cycles=1000 frames=5000 restored=5000",
        ];
        assert!(address_spaces_verdict(&evidence, &[], 0x2000, Some(5000)).is_ok());
        assert!(address_spaces_verdict(&evidence, &[], 0x2000, Some(5001)).is_err());
        evidence[0] = "BNIX_SPACE_ROOTS kernel=0x2000 a=0x6000 b=0x6000";
        assert!(address_spaces_verdict(&evidence, &[], 0x2000, Some(5000)).is_err());
    }

    #[test]
    fn requires_boot_evidence_and_success_exit() {
        assert!(verdict(Profile::Boot, BOOT, Some(33), true, 1024).is_ok());
        assert!(verdict(Profile::Boot, BOOT, Some(0), true, 1024).is_err());
        assert!(verdict(Profile::Boot, BOOT, Some(33), false, 1024).is_err());
        assert!(verdict(Profile::Boot, READY, Some(33), true, 1024).is_err());
        let without_init = BOOT.replace("init: native userspace started\n", "");
        assert!(verdict(Profile::Boot, &without_init, Some(33), true, 1024).is_err());
        assert!(
            verdict(
                Profile::Boot,
                &BOOT.replace("root=0x2000", "root=0x1000"),
                Some(33),
                true,
                1024
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_an_unverified_double_fault() {
        let profile = Profile::Fault("df", 8);
        let passed = format!(
            "{BOOT}BNIX_EXCEPTION vector=8 error=0x0 rip=0xffffffff80001000 df_ist=true cr2=0x0\nBNIX_FAULT_OK vector=8\n"
        );
        assert!(verdict(profile, &passed, Some(33), true, 1024).is_ok());
        assert!(
            verdict(
                profile,
                &passed.replace("df_ist=true", "df_ist=false"),
                Some(33),
                true,
                1024
            )
            .is_err()
        );
        assert!(verdict(Profile::Boot, &passed, Some(33), true, 1024).is_err());
    }

    #[test]
    fn memory_verdict_requires_high_address_and_readback() {
        let boot = BOOT.replace(READY, "BNIX_PMM_FREE frames=1550000\nBNIX_BOOT_OK");
        let report = format!(
            "{boot}BNIX_PMM_CYCLES count=10000 available=1550000\nBNIX_PMM_DOUBLE_FREE rejected\nBNIX_PMM_OOM frames=1550000 recovered=1\n"
        );
        assert!(verdict(Profile::Memory, &report, Some(33), true, 6144).is_err());
        let report =
            format!("{report}BNIX_PMM_HIGH phys=0x100001000 readback=0xface4badf00dcafe\n");
        assert!(verdict(Profile::Memory, &report, Some(33), true, 6144).is_ok());
        let low = report.replace("0x100001000", "0x1000");
        assert!(verdict(Profile::Memory, &low, Some(33), true, 6144).is_err());
    }

    #[test]
    fn stack_guard_requires_live_ist_and_an_in_range_fault() {
        let profile = Profile::Fault("stack-guard", 8);
        let report = format!(
            "{BOOT}BNIX_STACK_GUARD_ARMED start=0xffffffff8000a000 end=0xffffffff8000b000\nBNIX_EXCEPTION vector=8 error=0x0 rip=0xffffffff80001000 df_ist=true cr2=0xffffffff8000aff8\nBNIX_STACK_GUARD_FAULT cr2=0xffffffff8000aff8\n"
        );
        assert!(verdict(profile, &report, Some(33), true, 1024).is_ok());
        assert!(
            verdict(
                profile,
                &report.replace("df_ist=true", "df_ist=false"),
                Some(33),
                true,
                1024
            )
            .is_err()
        );
        assert!(
            verdict(
                profile,
                &report.replace("0xffffffff8000aff8", "0xffffffff8000b000"),
                Some(33),
                true,
                1024
            )
            .is_err()
        );
    }

    #[test]
    fn paging_fault_requires_matching_hardware_evidence() {
        let profile = Profile::Paging("paging-nx", Some(0x11));
        let name = "paging-nx";
        let address = "0xfffffe0000000000";
        let report = format!(
            "{BOOT}BNIX_VMM_ARMED case={name} addr={address}\nBNIX_EXCEPTION vector=14 error=0x11 rip={address} frame=0x123 df_ist=false cr2={address}\nBNIX_VMM_FAULT_OK case={name} error=0x11 addr={address}\n"
        );
        assert!(verdict(profile, &report, Some(33), true, 1024).is_ok());
        let wrong = report.replace(&format!("cr2={address}"), "cr2=0x1000");
        assert!(verdict(profile, &wrong, Some(33), true, 1024).is_err());
    }
}
