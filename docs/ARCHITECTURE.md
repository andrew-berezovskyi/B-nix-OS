# B-nix OS 2.0 architecture

## Read-only file descriptor ownership

`bnix-vfs` provides a bounded descriptor table intended to be owned by one process. A descriptor number is looked up in the caller's table. Independent opens carry their own filesystem handle and offset. The filesystem must grant the handle after lookup and access checks. Closing returns the handle to its owner for release. An insertion that finds the table full returns the handle to its caller. A bounded read advances the offset only by the actual byte count. Failed backend calls and invalid transfers leave it unchanged. Signed relative seeks reject underflow and overflow.

The native syscall path still needs filesystem mount ownership, permission checks, and a kernel-to-user copy boundary with rollback on copy failure.

```text
OVMF UEFI
  -> Limine v10.6.6
    -> ELF64 _start (Ring 0, BSP)
      -> COM1
      -> Kernel-owned BSP stack, GDT, TSS with fault stacks, IDT
      -> CPUID and Limine handoff validation
      -> Physical frame allocator initialization
      -> Optional framebuffer indicator using the Limine mapping
      -> Kernel-owned PML4, NXE, supervisor write protection
      -> Read-only Limine initramfs, static ELF64 /sbin/init in Ring 3
      -> PIC/PIT probe, two IRQ0 deliveries, PIC masked again
      -> BNIX_BOOT_OK
```

`kernel/src/boot.rs` owns the Limine ABI. It checks the negotiated revision, EFI64, virtual and physical bounds, the memory map, the higher-half direct map (HHDM), the kernel reservation, and the physical RSDP address. The M4 candidate snapshots only disjoint, aligned ACPI-reclaimable ranges under a bounded page budget before replacing the loader root. `kernel/src/memory/paging/firmware.rs` installs supervisor R/NX leaves and copies bounded RSDP, root table and MADT data through the independent root. The MADT's enabled CPU identities must agree with the Limine CPU set. The current PIC/APIC routing remains unchanged; firmware-derived interrupt routing requires separate device authority and IRQ validation.

`crates/bnix-memory` plans allocator storage and manages frame ownership without heap allocation or unsafe code. It accepts only aligned usable ranges, rejects any overlap involving usable RAM, and excludes page zero and its own metadata. Its compact bitmap spans usable ranges without indexing physical holes. `kernel/src/memory.rs` initializes this metadata through the Limine HHDM. The allocator currently has a single BSP owner. The caller must retire mappings and references before freeing a frame.

`kernel/src/arch/` contains the x86-64 HAL. Assembly switches to a kernel-owned 64 KiB BSP stack before entering Rust and handles interrupt entry. Ring 0 entry (RSP0), double fault, NMI, and machine check each have a dedicated 16 KiB stack. Each stack has one unmapped page immediately below its bottom. The BSP enables maskable interrupts for the PIT probe and halts after bootstrap.

`kernel/src/memory/paging.rs` builds a four-level hierarchy from physical allocator frames. The BSP replaces CR3, flushes inherited global translations, and checks EFER.NXE and CR0.WP. The normal boot layout uses 4 KiB supervisor pages.

| Virtual region | Runtime permissions and role |
|---|---|
| Lower canonical half | Unmapped in the kernel root. Owned user pages in each process root, with page zero reserved |
| Limine HHDM offset plus usable physical ranges, excluding frame zero | RW/NX for allocator frames, allocator metadata, and page tables |
| Limine HHDM offset plus checked initramfs module pages | Supervisor R/NX. Reserved physical pages, shared with process roots through kernel-only branches |
| Limine HHDM offset plus admitted ACPI-reclaimable RAM | Supervisor R/NX. Outside allocator ownership, bounded and disjoint, with checked copies into kernel-owned snapshots |
| Kernel-owned stacks and lower guard pages | RW/NX stacks, with unmapped lower guard pages |
| `0xffff_fe00_0000_0000` through `0xffff_fe00_001f_ffff` | Initially absent. Reserved for owned kernel mappings with RW/NX, R/NX, or RX permissions |
| `0xffff_fe80_0000_0000` through `0xffff_fe80_0003_ffff` | 256 KiB supervisor RW/NX kernel heap, with one unmapped page on each side |
| `0xffff_ffff_8000_0000` plus the linked kernel image | R/NX handoff records, RX text, R/NX read-only data, and RW/NX data and BSS |

The runtime HHDM excludes kernel physical frames, MMIO, and bootloader-reclaimable ranges, including the retired Limine stack. The boot indicator is written while the firmware framebuffer mapping is still available. Other framebuffer access requires a future device mapping. The kernel ELF still gives the Limine request segment writable load permissions for handoff.

Window mappings own whole frames. Mapping removes the frame's writable direct alias before publishing the window PTE. Protection changes reject simultaneous write and execute. Unmapping invalidates the window translation before restoring the direct alias and freeing the data frame. Empty window tables are reclaimed. Mapping allocation failure returns provisional frames and leaves existing translations intact. These operations use local INVLPG on one active BSP.

The kernel heap owns a virtual arena backed by physical allocator frames. Its buddy tree lives outside the arena and coalesces free blocks up to 256 KiB. Rust's global allocator enforces `Layout` alignment, exposes allocation failure, and accounts for live blocks, charged bytes, and peak usage. The allocator is available after the page tables are active and the heap pages are published. Interrupt, exception, and panic paths use allocation-free code.

Process roots own their lower-half mappings and borrow the higher-half kernel branches. The kernel temporarily selects a process CR3 for checked user copies. The mapper validates the entire range and every level of its user and write permissions before copying. The kernel restores its previous root after each copy. Process teardown releases the private tables, frames, and root. See [ADR 008](DECISIONS.md#adr-008--process-owned-roots-and-checked-user-copies).

The raw VM payload layout uses user RX code at `0x400000`, an unmapped guard at `0x401000`, and a user RW/NX stack at `0x402000`. IRETQ enters CPL3. The native SYSCALL entry switches off the user stack to guarded RSP0 and returns through a validated IRETQ frame. Exit and attributable user faults return to the suspended BSP owner, which restores the kernel root and reclaims the process mappings.

The private VM gate still exercises the older hardware boundary cases with independent roots. Native VM tests use `SYSCALL` directly, validate console and exit operations, and run a preserved sibling after process faults. See [ADR 009](DECISIONS.md#adr-009--native-syscall-entry-and-synchronous-process-termination).

The normal image opens `/sbin/init` from the validated Limine module through `bnix-initramfs`. `bnix-elf` validates the static executable before process frame allocation. The mapper fills initialized bytes, leaves BSS zero, applies final permissions, and constructs a guarded initial stack carrying arguments and environment. The kernel requires init to exit successfully and returns its pages before reporting readiness. See [ADR 010](DECISIONS.md#adr-010--static-elf64-and-the-native-startup-stack) and [ADR 011](DECISIONS.md#adr-011--read-only-initramfs-and-native-init).

The kernel keeps the owner's legacy FP/SIMD image and FS/GS bases on the guarded BSP stack. On user IRQ0 the native scheduler copies the interrupted IRET and GPR frames into the process continuation, saves x87/SSE and FS/GS, restores the owner, and selects a runnable context. The ordinary boot process table owns init and its authorized shell child, schedules each private root, and publishes child status after that root has been destroyed. When both tasks wait, the BSP idles with PIT interrupts and polls COM1 after waking. VM profiles use the same suspension mechanism for multiple independent roots and bounded IPC. The [extended-state decision](DECISIONS.md#adr-012--eager-legacy-state-isolation-at-the-synchronous-ring-3-boundary) describes the feature policy.

The M4 rendezvous separates page-table construction from activation so the BSP can start APs while Limine's launch records remain mapped. The BSP provisions each AP's guarded main and IST stacks, GDT and TSS, then publishes exactly one launch. The AP loads its descriptors and common parked IDT, verifies its live stack, local APIC ID and masked IF, activates the kernel root, and release-publishes completed local work. APs remain parked under the kernel root. The BSP retains scheduling, frame allocation, PCI and interrupt-controller ownership until their multicore contracts are verified.

The ordinary-image AP path registers guarded CPU-local entry state, completes two supervisor control generations, and derives a supervisor RW/NX strongly uncacheable LAPIC mapping from verified hardware and MADT authority. A third generation checks actual local timer delivery and EOI under a private gate, restores masks, then parks the AP. Unsupported authority remains explicitly unavailable. Isolated common AP-context faults are verified, while ordinary Ring 3 scheduling across APs remains gated.

The opt-in ordinary `storage-service` build provides a scoped read-only persistent file service under the specifically authorized Q35/TCG late-device ownership contract. `kernel/src/drivers/pci_storage.rs` authorizes the dedicated route and `pci_read_service.rs` validates and mounts the expected GPT/RootFS volume. The separate `storage-write-service` selects `pci_read_write_service.rs` and the RootFS `WritableMount` under the same exclusive route, exact writable geometry and flush feature contract. `kernel/src/process/native_mount.rs` routes native file requests to either the unchanged initramfs or the `/mnt/rootfs/` mount with one process-local eight-slot descriptor namespace. The writable backend owns kernel buffers, validates access modes and identity for data-bearing operations and end-relative seeks, and advances the write cursor only after ordered durable publication. Absolute and current-relative seeks update a checked local cursor. Fallibly allocated mount state remains on the heap across scheduler execution so the guarded BSP stack retains space for nested calls. The distinct native multi-publication profile uses bounded heap-owned metadata and streaming buffers; its transport guard validates both retained inventories, staging ownership and the recovered checkpoint pair. The fallible heap-owned ordinary process table retains a stable address until teardown. Lifecycle-owned immutable credentials are set at trusted admission, inherit from the live parent by default, and accompany the actual dispatched PID into the mounted file service. The separate nested fixture resolves each stored canonical path again and streams a checked COW write to an existing nested file while retaining the directory records and respecting ancestor search permissions. The scheduler runs the actual init and shell inside the mounted lease. All descriptors and native roots are released before DMA/MMIO and PCI authority are revoked. The standard feature-free image still boots from the archive. General native volume and device lifecycle, larger and nested mutable namespaces, authenticated credential management and production AP scheduler ownership remain M4 gates.

The Linux `xtask` validates the kernel ELF and QEMU's serial and exit status. The QEMU debug-exit device is confined to VM test profiles. The freestanding GPT, renderer and GUI handshake libraries compile independently of the guest's current boot path. See the [team task board](coordination/BOARD.md) for their native integration dependencies.
