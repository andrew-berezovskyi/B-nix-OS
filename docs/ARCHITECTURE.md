# B-nix OS 2.0 architecture

```text
OVMF UEFI
  -> Limine v10.6.6
    -> ELF64 _start (Ring 0, BSP)
      -> COM1
      -> GDT, TSS with fault stacks, IDT
      -> CPUID and Limine handoff validation
      -> Physical frame allocator initialization
      -> PIC/PIT probe, two IRQ0 deliveries, PIC masked again
      -> Optional framebuffer indicator and BNIX_BOOT_OK
```

`kernel/src/boot.rs` owns the Limine ABI. It checks the negotiated revision, EFI64, virtual and physical bounds, the memory map, the higher-half direct map (HHDM), the kernel reservation, and the physical RSDP address. The trusted bootloader supplies the active page tables and immutable response pages. ACPI table parsing remains future work.

`crates/bnix-memory` plans allocator storage and manages frame ownership without heap allocation or unsafe code. It accepts only aligned usable ranges, rejects any overlap involving usable RAM, and excludes page zero and its own metadata. Its compact bitmap spans usable ranges without indexing physical holes. `kernel/src/memory.rs` initializes this metadata through the Limine HHDM. The allocator currently has a single BSP owner. The caller must retire mappings and references before freeing a frame.

`kernel/src/arch/` contains the x86-64 HAL. Assembly handles CPU transitions and interrupt entry. NMI, double fault, and machine check use dedicated stacks. The BSP enables maskable interrupts for the PIT probe and halts after bootstrap.

`kernel/linker.ld` separates RW, RX, R, and RW ELF load segments. Kernel-owned page tables, direct-map alias permissions, stack guard pages, and the heap are the remaining M2 work. Ring 3 will be introduced in M3. The desktop compositor, authentication, package service, and complex parsers are planned as isolated userspace components.

The Linux `xtask` validates the kernel ELF and QEMU's serial and exit status. The QEMU debug-exit device is confined to VM test profiles.
