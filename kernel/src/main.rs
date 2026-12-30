#![no_std]
#![no_main]

extern crate alloc;

mod arch;
mod boot;
mod drivers;
mod memory;
mod process;

use core::panic::PanicInfo;

#[unsafe(no_mangle)]
extern "C" fn bnix_kernel_main(limine_rsp: u64) -> ! {
    arch::disable_interrupts();
    arch::serial::init();
    arch::serial::line(format_args!(
        "B-nix OS {} x86_64",
        env!("CARGO_PKG_VERSION")
    ));
    arch::exceptions::init();

    let cpu = arch::cpu::detect().unwrap_or_else(|error| panic!("{error}"));
    let info = boot::inspect(cpu.physical_bits).unwrap_or_else(|error| panic!("{error}"));
    let multiprocessor = boot::mp::Boot::inspect().unwrap_or_else(|error| panic!("{error}"));
    // SAFETY: APs have not been released. The BSP retains PCI selector
    // access with IF clear until the read-only scan restores it.
    let boot_inventory = unsafe { drivers::pci::report_storage(&multiprocessor) };
    #[cfg(any(not(feature = "storage-service"), feature = "vm-test"))]
    let _ = boot_inventory;
    arch::serial::line(format_args!(
        "BNIX_METADATA uefi64 revision={} hhdm={:#x} regions={} usable={} phys_bits={} virt_bits={} sse2={} xsave={}",
        boot::BASE_REVISION,
        info.hhdm,
        info.region_count,
        info.usable_bytes,
        cpu.physical_bits,
        cpu.virtual_bits,
        cpu.sse2,
        cpu.xsave,
    ));
    // SAFETY: This is the only BSP entry. No code has allocated usable memory
    // yet, and this boot path retains Limine's HHDM for the allocator's lifetime.
    let (mut frames, metadata_base) = unsafe { memory::init(&info) };
    // Finish using the firmware framebuffer before replacing Limine's MMIO mappings.
    match &info.framebuffer {
        Ok(Some(framebuffer)) => {
            framebuffer.draw_boot_indicator();
            arch::serial::line(format_args!(
                "BNIX_FB_OK {}x{}",
                framebuffer.width, framebuffer.height
            ));
        }
        Ok(None) => arch::serial::line(format_args!("BNIX_FB_UNAVAILABLE")),
        Err(reason) => arch::serial::line(format_args!("BNIX_FB_REJECTED {reason}")),
    }
    // SAFETY: The BSP owns the allocator. Interrupts are disabled and Limine's
    // direct map is still active while the new tables and stack mapping are built.
    let mut tables = unsafe {
        memory::paging::Tables::install(
            &info,
            &mut frames,
            cpu.physical_bits,
            limine_rsp,
            &multiprocessor,
        )
    }
    .unwrap_or_else(|error| panic!("page table install: {error:?}"));
    #[cfg(feature = "vm-test")]
    if memory::paging::display::ENABLED {
        tables
            .verify_display(&info)
            .unwrap_or_else(|error| panic!("display mapping: {error:?}"));
    }
    tables
        .probe(
            &mut frames,
            #[cfg(not(feature = "vm-test"))]
            &multiprocessor,
        )
        .unwrap_or_else(|error| panic!("page table probe: {error:?}"));
    memory::heap::init(&mut tables, &mut frames)
        .unwrap_or_else(|error| panic!("heap initialization: {error:?}"));
    if let Err(error) = tables.firmware_topology(&info, &multiprocessor) {
        arch::serial::line(format_args!("BNIX_ACPI_UNAVAILABLE {error}"));
    }
    // The final supervisor root is live and firmware discovery is complete.
    // Verify BSP access policy before releasing any ordinary AP timer work.
    let (smep, smap) = arch::paging::enable_user_protections();
    #[cfg(not(feature = "vm-test"))]
    arch::mp::complete_timer_boot(&multiprocessor, &tables)
        .unwrap_or_else(|error| panic!("AP timer control: {error}"));
    arch::serial::line(format_args!(
        "BNIX_USER_PROTECTIONS smep={} smap={}",
        u8::from(smep),
        u8::from(smap)
    ));
    memory::paging::space::probe(&tables, &mut frames)
        .unwrap_or_else(|error| panic!("address space probe: {error:?}"));
    arch::user::init_extended_state(cpu.fsgsbase);
    arch::syscall::init();
    // SAFETY: The kernel root preserves the reserved module at its original
    // HHDM address in supervisor read-only NX pages with no writable alias.
    let archive = bnix_initramfs::Archive::parse(unsafe { info.initramfs.bytes() })
        .unwrap_or_else(|error| panic!("initramfs archive rejected: {error:?}"));
    let init = archive
        .file("/sbin/init")
        .expect("initramfs missing /sbin/init");
    arch::serial::line(format_args!(
        "BNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx"
    ));
    let ticks = arch::timer::probe().unwrap_or_else(|error| panic!("{error}"));
    arch::serial::line(format_args!("BNIX_PIT ticks={ticks}"));
    #[cfg(all(feature = "storage-service", not(feature = "vm-test")))]
    let mounted_boot = {
        // The ordinary private storage profile owns the sole boot-scoped
        // registry. Neither endpoint observations nor a raw PCI identity
        // independently authorize an exclusive claim.
        let mut registry = drivers::pci::Registry::<1>::new(core::num::NonZeroU64::MIN);
        let read_only = |tables: &mut memory::paging::Tables,
                         frames: &mut bnix_memory::FrameAllocator<'_>,
                         registry: &mut drivers::pci::Registry<1>| {
            // SAFETY: The explicit Q35 profile reserves the sole late virtual
            // endpoint. Admission checks every part of that contract.
            unsafe {
                drivers::pci::run_service(
                    tables,
                    frames,
                    &multiprocessor,
                    boot_inventory.as_ref(),
                    registry,
                    |volume, tables, frames| {
                        let result =
                            process::native_mount::boot(tables, frames, init, &archive, volume);
                        if let Err(error) = &result {
                            arch::serial::line(format_args!(
                                "BNIX_STORAGE_NATIVE_BOOT_FAILURE {error:?}"
                            ));
                            return Err("native-readonly-boot");
                        }
                        Ok(result)
                    },
                )
            }
        };
        let result = {
            #[cfg(feature = "storage-write-service")]
            {
                if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_some() {
                    // SAFETY: This explicit writable profile is reserved for the
                    // trusted disposable Q35 image. No callback outlives the device.
                    unsafe {
                        drivers::pci::run_write_service(
                            &mut tables,
                            &mut frames,
                            &multiprocessor,
                            boot_inventory.as_ref(),
                            &mut registry,
                            |device, tables, frames| {
                                let identity = device.mount_identity()?;
                                use process::native_mount::WriteMode;
                                let mode = if device.nested_fixed_range_profile() {
                                    WriteMode::NestedFixedRange(device.fixed_range_policy()?)
                                } else if device.nested_directory_profile() {
                                    WriteMode::NestedDirectory
                                } else if device.nested_general_profile() {
                                    WriteMode::NestedGeneral
                                } else if device.nested_create_profile() {
                                    WriteMode::NestedCreate
                                } else if device.nested_profile() {
                                    WriteMode::Nested
                                } else if device.native_profile() {
                                    WriteMode::Native
                                } else {
                                    WriteMode::Scoped
                                };
                                let result = process::native_mount::boot_writable(
                                    tables, frames, init, &archive, device, identity, mode,
                                );
                                if let Err(error) = &result {
                                    arch::serial::line(format_args!(
                                        "BNIX_STORAGE_NATIVE_BOOT_FAILURE {error:?}"
                                    ));
                                    return Err("native-writable-boot");
                                }
                                Ok(result)
                            },
                        )
                    }
                    .unwrap_or_else(|error| panic!("writable storage after admission: {error}"))
                } else {
                    read_only(&mut tables, &mut frames, &mut registry)
                }
            }
            #[cfg(not(feature = "storage-write-service"))]
            read_only(&mut tables, &mut frames, &mut registry)
        };
        assert_eq!(
            registry.active_count(),
            0,
            "ordinary PCI registry still active"
        );
        result
    };
    #[cfg(all(feature = "storage-service", not(feature = "vm-test")))]
    let native_result =
        mounted_boot.unwrap_or_else(|| process::boot_init(&tables, &mut frames, init, &archive));
    #[cfg(feature = "vm-test")]
    let native_result = process::boot_init(&tables, &mut frames, init, &archive);
    #[cfg(not(any(feature = "vm-test", feature = "storage-service")))]
    let native_result = {
        let kernel = memory::paging::frozen::seal(tables, &mut frames)
            .unwrap_or_else(|error| panic!("frozen kernel tables: {error:?}"));
        let owner = memory::frame_access::SharedFrames::new(&mut frames);
        let mut handle = &owner;
        process::boot_init(kernel, &mut handle, init, &archive)
    };
    native_result.unwrap_or_else(|error| panic!("native init: {error:?}"));
    arch::serial::line(format_args!("BNIX_PMM_FREE frames={}", frames.available()));
    arch::serial::line(format_args!("BNIX_BOOT_OK"));
    #[cfg(feature = "vm-test")]
    {
        if let Some(phase) = option_env!("BNIX_VIRTIO_STREAMING_TEST") {
            // SAFETY: This exclusive single-BSP fixture owns the newly
            // created regular virtual disk, DMA frame and durable barriers.
            unsafe {
                drivers::pci::probe_hotplug_virtio_streaming(&mut tables, &mut frames, phase)
            };
            arch::finish(true);
        }
        if let Some(phase) = option_env!("BNIX_VIRTIO_WRITE_AT_TEST") {
            // SAFETY: The isolated BSP owns the fresh disposable device,
            // its bridge apertures, DMA frame and durable write sequence.
            unsafe { drivers::pci::probe_hotplug_virtio_write_at(&mut tables, &mut frames, phase) };
            arch::finish(true);
        }
        if let Some(phase) = option_env!("BNIX_VIRTIO_NAMESPACE_EDIT_TEST") {
            // SAFETY: This exclusive one-BSP fixture owns the fresh virtual
            // disk, DMA frame, and PCI bridge configuration until stop.
            unsafe {
                drivers::pci::probe_hotplug_virtio_namespace_edit(&mut tables, &mut frames, phase)
            };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_INVENTORY_TEST") {
            // SAFETY: This one-BSP fixture owns the new read-only image,
            // PCI BAR mappings and DMA resources until reset.
            unsafe {
                drivers::pci::probe_hotplug_virtio_inventory(&mut tables, &mut frames, profile)
            };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_REPLACEMENT_TEST") {
            // SAFETY: The dedicated BSP owns the disposable virtual endpoint,
            // its queue, bridge apertures and scoped mappings until reset.
            unsafe {
                drivers::pci::probe_hotplug_virtio_replacement(&mut tables, &mut frames, profile)
            };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_VOLUME_TEST") {
            // SAFETY: This one-BSP fixture owns the new read-only virtual disk,
            // its PCI BAR mappings, and the DMA frame until reset.
            unsafe { drivers::pci::probe_hotplug_virtio_volume(&mut tables, &mut frames, profile) };
            arch::finish(true);
        }
        if option_env!("BNIX_VIRTIO_FILE_TEST") == Some("1") {
            // SAFETY: The disposable one-BSP fixture owns the read-only disk,
            // checked bridge apertures and scoped DMA frame until reset.
            unsafe { drivers::pci::probe_hotplug_virtio_file_read(&mut tables, &mut frames) };
            arch::finish(true);
        }
        if let Some(phase) = option_env!("BNIX_VIRTIO_ROOT_COMMIT_TEST") {
            // SAFETY: This dedicated one-BSP fixture exclusively owns the
            // new virtual disk, checked BAR windows and mapped DMA frame.
            unsafe {
                drivers::pci::probe_hotplug_virtio_root_commit(&mut tables, &mut frames, phase)
            };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_ROOT_TEST") {
            // SAFETY: This one-BSP fixture owns its disposable read-only
            // endpoint, bridge windows, and DMA frame until reset.
            unsafe {
                drivers::pci::probe_hotplug_virtio_root_recovery(&mut tables, &mut frames, profile)
            };
            arch::finish(true);
        }
        if let Some(phase) = option_env!("BNIX_VIRTIO_WRITE_TEST") {
            // SAFETY: The dedicated one-BSP profile exclusively owns its
            // temporary disk, bridge apertures, mappings and DMA32 frame.
            unsafe { drivers::pci::probe_hotplug_virtio_write(&mut tables, &mut frames, phase) };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_FLUSH_TEST") {
            // SAFETY: The one-BSP fixture exclusively owns the disposable
            // endpoint, bridge windows and scoped DMA32 frame.
            unsafe { drivers::pci::probe_hotplug_virtio_flush(&mut tables, &mut frames, profile) };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_FAT32_TEST") {
            // SAFETY: The one-BSP fixture owns the read-only ESP device,
            // dedicated bridge windows and DMA frame for the full probe.
            unsafe { drivers::pci::probe_hotplug_virtio_fat32(&mut tables, &mut frames, profile) };
            arch::finish(true);
        }
        if let Some(profile) = option_env!("BNIX_VIRTIO_GPT_TEST") {
            // SAFETY: This one-BSP VM owns the disposable read-only GPT disk,
            // dedicated downstream apertures and DMA frame for the full probe.
            unsafe { drivers::pci::probe_hotplug_virtio_gpt(&mut tables, &mut frames, profile) };
            arch::finish(true);
        }
        if option_env!("BNIX_VIRTIO_READ_TEST") == Some("1") {
            // SAFETY: The isolated one-BSP VM owns the read-only fixture,
            // dedicated downstream apertures and its disposable DMA frame.
            unsafe { drivers::pci::probe_hotplug_virtio_read(&mut tables, &mut frames) };
            arch::finish(true);
        }
        if option_env!("BNIX_VIRTIO_MMIO_TEST") == Some("1") {
            // SAFETY: The dedicated one-BSP VM owns the late-inserted device
            // and its bridge apertures through the probe's decode lifetime.
            unsafe { drivers::pci::probe_hotplug_virtio_mmio(&mut tables, &mut frames) };
            arch::finish(true);
        }
        if option_env!("BNIX_PCI_ASSIGN_TEST") == Some("1") {
            // SAFETY: This single-BSP QEMU fixture sets aside a dedicated
            // bridge aperture and inserts only the unclaimed test endpoint.
            unsafe { drivers::pci::probe_hotplug_bar_assignment() };
            arch::finish(true);
        }
        if option_env!("BNIX_PCI_HOTPLUG_TEST") == Some("1") {
            // SAFETY: The dedicated VM uses a single BSP and an exclusive
            // root port. The host inserts its read-only fixture after READY.
            unsafe { drivers::pci::probe_hotplug_bar_sizing() };
            arch::finish(true);
        }
        if option_env!("BNIX_PCI_TEST") == Some("1") {
            drivers::pci::probe();
            arch::finish(true);
        }
        if arch::ap_native_test::ENABLED {
            arch::ap_native_test::run_bsp(&tables, &mut frames, &multiprocessor, &archive)
                .unwrap_or_else(|error| panic!("AP native context: {error:?}"));
            arch::finish(true);
        }
        if arch::ap_syscall::ipc::ENABLED {
            arch::ap_syscall::ipc::run_bsp(&tables, &mut frames, &multiprocessor)
                .unwrap_or_else(|error| panic!("AP native IPC: {error:?}"));
            arch::finish(true);
        }
        if arch::ap_syscall::elf::WAKE_ENABLED {
            arch::ap_syscall::elf::run_wake_bsp(&tables, &mut frames, &multiprocessor, &archive)
                .unwrap_or_else(|error| panic!("AP ELF wake: {error:?}"));
            arch::finish(true);
        }
        if arch::ap_wake::ENABLED {
            arch::ap_wake::run_bsp(&multiprocessor)
                .unwrap_or_else(|error| panic!("AP park/wake: {error}"));
            arch::finish(true);
        }
        if arch::ap_syscall::elf::ENABLED {
            arch::ap_syscall::elf::run_bsp(&tables, &mut frames, &multiprocessor, &archive)
                .unwrap_or_else(|error| panic!("AP ELF: {error:?}"));
            arch::finish(true);
        }
        if arch::ap_syscall::ENABLED {
            arch::ap_syscall::run_bsp(&tables, &mut frames, &multiprocessor)
                .unwrap_or_else(|error| panic!("AP SYSCALL: {error:?}"));
            arch::finish(true);
        }
        if arch::ap_ring3::ENABLED {
            arch::ap_ring3::run_bsp(&tables, &mut frames, &multiprocessor)
                .unwrap_or_else(|error| panic!("AP Ring 3: {error:?}"));
            arch::finish(true);
        }
        if memory::paging::platform_mmio::PROBE {
            memory::paging::platform_mmio::run_probe(&mut tables, &mut frames, &multiprocessor)
                .unwrap_or_else(|error| panic!("scoped MMIO: {error:?}"));
            arch::finish(true);
        }
        if arch::smp_ipc_test::ENABLED {
            arch::smp_ipc_test::run_bsp(&multiprocessor)
                .unwrap_or_else(|error| panic!("SMP IPC: {error}"));
            arch::finish(true);
        }
        if arch::smp_alloc_test::ENABLED {
            arch::smp_alloc_test::run_bsp(&multiprocessor, &mut frames, info.hhdm)
                .unwrap_or_else(|error| panic!("SMP allocator: {error}"));
            arch::finish(true);
        }
        if arch::smp_lock_test::ENABLED {
            arch::smp_lock_test::run_bsp(&multiprocessor)
                .unwrap_or_else(|error| panic!("SMP IRQ lock: {error}"));
            arch::finish(true);
        }
        if arch::apic::ENABLED {
            if arch::apic::TLB_TEST {
                tables
                    .probe_remote_tlb(&mut frames, &multiprocessor)
                    .unwrap_or_else(|error| panic!("xAPIC TLB: {error:?}"));
            } else {
                arch::apic::run_bsp(&multiprocessor, || Ok(()))
                    .unwrap_or_else(|error| panic!("xAPIC IPI: {error}"));
            }
            arch::finish(true);
        }
        if option_env!("BNIX_VFS_TEST") == Some("1") {
            process::vfs_test::run(&tables, &mut frames, &archive);
            arch::finish(true);
        }
        if option_env!("BNIX_SHELL_TEST") == Some("1") {
            let shell = archive
                .file("/bin/shell")
                .expect("initramfs missing /bin/shell");
            process::shell_test::run(&tables, &mut frames, shell);
            arch::finish(true);
        }
        if option_env!("BNIX_NESTED_SYSCALL_TEST") == Some("1") {
            process::nested_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_SPAWN_ARGS_TEST") == Some("1") {
            process::spawn_args_test::run(&tables, &mut frames, &archive);
            arch::finish(true);
        }
        if option_env!("BNIX_SPAWN_TEST") == Some("1") {
            process::spawn_test::run(&tables, &mut frames, &archive);
            arch::finish(true);
        }
        if option_env!("BNIX_IPC_TEST") == Some("1") {
            process::ipc_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_CONSOLE_READ_TEST") == Some("1") {
            process::console_read_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_WAIT_TEST") == Some("1") {
            process::wait_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_LIFECYCLE_TEST") == Some("1") {
            process::lifecycle_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_SLEEP_TEST") == Some("1") {
            assert!(
                smep && smap && cpu.fsgsbase,
                "sleep VM requires SMEP, SMAP and FSGSBASE"
            );
            process::sleep_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_IDLE_WAKE_TEST") == Some("1") {
            assert!(smep && smap, "idle deadline VM requires SMEP and SMAP");
            process::scheduled_test::deadline::run_idle(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_DEADLINE_TEST") == Some("1") {
            assert!(smep && smap, "deadline VM requires SMEP and SMAP");
            process::scheduled_test::deadline::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_SCHEDULER_TEST") == Some("1") {
            assert!(
                cpu.fsgsbase && smep && smap,
                "scheduler VM requires FSGSBASE, SMEP and SMAP"
            );
            process::scheduled_test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_EXTENDED_TEST") == Some("1") {
            process::extended_test::run(&tables, &mut frames, cpu.fsgsbase);
            arch::finish(true);
        }
        if option_env!("BNIX_ELF_TEST") == Some("1") {
            process::elf::test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_PROCESS_TEST") == Some("1") {
            process::test::run(&tables, &mut frames);
            arch::finish(true);
        }
        if let Some(case) = option_env!("BNIX_USER_TEST") {
            memory::paging::user_probe::run(case, &tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_HEAP_TEST") == Some("1") {
            memory::heap::self_test();
            arch::finish(true);
        }
        if let Some(case) = option_env!("BNIX_PAGING_TEST") {
            memory::paging::test::run(case, &mut tables, &mut frames);
            arch::finish(true);
        }
        if option_env!("BNIX_MEMORY_TEST") == Some("1") {
            memory::self_test(frames, info.hhdm, metadata_base);
            arch::finish(true);
        }
        arch::exceptions::run_test();
    }
    #[cfg(not(feature = "vm-test"))]
    {
        let _ = (frames, metadata_base);
        arch::halt();
    }
}

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    arch::disable_interrupts();
    arch::serial::line(format_args!("BNIX_PANIC {info}"));
    arch::finish(false)
}
