# Architecture decisions

## ADR 001 · Independent kernel and legacy preservation

The Rust migration started from `main` on `feature/rust-x86_64`. A branch and tag preserve the legacy SHA. The stabilization branch and its Buildroot/Linux prototype remain in Git as a historical direction. The active kernel boots through UEFI and Limine and runs its own Ring 0 code. GUI components and complex parsers will run in userspace after verifying the privilege boundary.

## ADR 002 · Reproducible bootstrap profile

Use Rust 1.88.0 stable with the official `x86_64-unknown-none` target. The Linux `xtask` uses `std`. Limine v10.6.6 is pinned by binary commit and by SHA-256 for each EFI asset and its license. The M1 El Torito UEFI ISO provides an EFI boot image and a fallback EFI path. Xorriso uses fixed timestamps and a deterministic GPT GUID. Kernel debug paths are remapped to `/bnix`. A writable installation disk with GPT and an ESP needs separate verification.

## ADR 003 · Compact physical frame bitmap

The allocator stores a table of usable extents and a dense bitmap indexed by usable frame ordinal. A bitmap indexed by physical page number would spend storage on holes and high MMIO addresses. This design needs no early heap and supports sparse physical RAM above 4 GiB.

The planner checks order, bounds, and overlaps. Limine non-usable entries, unknown types, and omitted addresses remain unavailable. Page zero and the metadata reservation are excluded explicitly. Kernel and RSDP spans marked as usable fail boot validation. Metadata occupies whole pages in a usable range and stays mapped through the HHDM. Bootloader-reclaimable memory stays reserved while the kernel uses Limine's tables and stack. The free bitmap is owned by the BSP until the project introduces a synchronization and ownership policy.

## ADR 004 · Kernel-owned four-level paging

Build a new root from physical allocator frames and switch to it on the BSP. Keep the current bootstrap stack mapped without reclaiming its Limine region. Use 4 KiB leaves during this slice so table ownership, permissions, and reclamation are uniform. The HHDM maps usable RAM and the live bootstrap stack region. Map the executable exclusively through its higher-half section addresses. Complete framebuffer output before the switch to avoid carrying firmware MMIO and caching assumptions into the new root.

Dynamic mappings are restricted to a supervisor window and own their data frames. Move each frame out of its direct mapping for the lifetime of the window mapping. Clear and invalidate an old alias before publishing the new one. This enforces W^X at both the PTE and physical-page alias levels without a general reverse-map structure. The window allocator cannot modify boot, kernel image, or arbitrary direct-map mappings. It commits a new table branch only after allocating every missing table. Local invalidation is sufficient for the single BSP. Huge pages, user mappings, MMIO, stack guards, and SMP shootdown need separate designs.

The architecture reference is Intel SDM Volume 3, the paging and translation cache sections. The handoff, memory-type, and bootstrap stack properties follow the Limine protocol. [Intel SDM Volume 3](https://www.intel.com/content/www/us/en/content-details/812391/intel-64-and-ia-32-architectures-software-developer-s-manual-combined-volumes-3a-3b-3c-and-3d-system-programming-guide.html) · [Limine protocol](https://github.com/limine-bootloader/limine-protocol/blob/trunk/PROTOCOL.md)

## ADR 005 · Kernel-owned bootstrap and exception stacks

Reserve page-aligned static stacks in kernel BSS so bootstrap does not depend on a heap. Switch to the BSP stack before the first Rust call. Leave the page below each downward-growing stack unmapped in the kernel root. Kernel physical frames are absent from the direct map, so guard backing does not gain a direct-map alias. The old Limine stack is absent from the kernel root and its physical region remains reserved. The existing independent double-fault IST provides a diagnostic when the exhausted BSP stack cannot receive a page-fault frame.

## ADR 006 · Bounded kernel heap with external buddy metadata

Map 256 KiB of supervisor RW/NX pages in a dedicated PML4 slot. The owned mapper removes writable direct aliases and rolls back frames and page tables if the full range cannot be assembled. Retain an unmapped page at each end. The initial fixed arena excludes demand mapping from allocation, which keeps the frame allocator and heap lock independent. Growth and reclaiming arena pages can use a later VM reservation design.

Use a binary buddy tree with 16-byte minimum blocks. A power-of-two block covering both the requested size and alignment satisfies Rust `Layout` when the arena base is aligned to its capacity. The 8 KiB tree sits in kernel storage outside the arena and coalesces siblings when both are free. Internal fragmentation follows the block order. Accounting reports charged block bytes, peak bytes, and active allocations. Exhaustion returns null from `GlobalAlloc`. The allocator lock serializes metadata accesses. IRQ, exception, and panic paths must remain allocation-free. Assert those constraints again when the kernel adds APs and preemption.

## ADR 007 · Verify the Ring 3 boundary before exposing a syscall ABI

Use a disposable VM-only probe on one BSP with maskable interrupts disabled. Enter via IRETQ with the existing user GDT selectors and receive a private DPL3 gate on the existing TSS.RSP0 stack. The first invocation returns to userspace via IRETQ, and the second resumes the saved BSP context. Separate cases require hardware faults from CPL3. This validates the hardware boundary before adding a public syscall ABI, process contexts, or interrupt nesting.

Place the probe in a dedicated low-half page-table branch. Every level of the branch has the user bit. The mapper rejects crossing between user and supervisor branches. The probe takes owned, zeroed pages, retires each writable HHDM alias, copies fixed code into a writable NX mapping, then publishes the code RX. The stack stays RW/NX behind an unmapped guard. On a successful round trip the mapper retires the user mappings and recovers both data and table frames. Per-process CR3, extended register state and FS/GS isolation, checked user copies, fault recovery, and the eventual syscall interface need their own implementation and verification.

## ADR 008 · Process-owned roots and checked user copies

Give each process an independent PML4 and exclusive ownership of its lower-half tables and data frames. Copy the supervisor PML4 entries from the kernel root and borrow the kernel's table owner for the lifetime of each process root. Shared supervisor branches stay present for the live kernel, stack, descriptors, and HHDM. All address-space mutation and teardown run on the BSP from the inactive kernel context. Process switches reload CR3 with PCID and global translations disabled.

Validate the complete canonical range and effective user/read or user/write permissions at every level before copying. Reject arithmetic overflow, page zero, kernel addresses, and missing mappings. Borrow the address space for the entire operation and keep interrupts and user execution disabled so a validated mapping cannot change before the copy. Use the selected root for the bounded copy and restore the previous CR3. Existing W^X alias rules apply. Enable SMEP and SMAP where CPUID permits. Under SMAP, open the supervisor access window only around the byte-copy instruction and close it before returning.

Process teardown consumes an inactive address-space owner. It reclaims the private tree and data frames, restores their supervisor direct-map leaves, and returns the root frame to the BSP allocator. Explicit teardown lets callers use the existing allocator owner. Future process lifecycle code must call it on exit and unwind failed creation. No user mappings are shared between these roots. SMP shootdown, concurrent revocation, and recoverable production user faults require subsequent designs.

## ADR 009 · Native syscall entry and synchronous process termination

Program EFER.SCE, STAR, LSTAR, and FMASK after establishing the supervisor kernel mappings and fault handlers. Native entry saves the untrusted RSP in supervisor storage without accessing that stack and moves to the guarded RSP0 stack before storing registers or calling Rust. FMASK clears interrupt, tracing, direction, I/O privilege, nested task, resume, and alignment-check controls on entry. The entry uses RIP-relative per-BSP storage and no GS-relative state.

A synchronous owner publishes its borrowed address space for the duration of one user execution. The handler resolves user pointers through that address space with interrupts masked and does not retain them. Ordinary returns validate a user-executable saved RIP and a low canonical saved RSP, sanitize the flags, and use IRETQ. Invalid return state, `exit`, and attributable CPL3 exceptions abandon the trap frame and resume the suspended BSP owner. Kernel exceptions, NMI, double fault, and machine check retain the fatal path.

After regaining control the owner restores the kernel CR3 and destroys the private address space. Setup errors unwind partially installed mappings through the same teardown. The boot image verifies the native path with a fixed exit payload. ELF loading, arbitrary application execution, scheduled process context, and FPU/TLS isolation remain separate M3 work.

## ADR 010 · Static ELF64 and the native startup stack

Validate the little-endian x86-64 `ET_EXEC` subset in a first-party, allocation-free parser. Use the program headers for loading. Require readable segments with RO, RW/NX, or RX permissions, congruent file and virtual offsets, and distinct load pages. Reject dynamic linking, executable stack requests, overlaps, and entries outside file-backed executable bytes. Bound the header count and total load pages before allocating. [ELF program loading reference](https://gabi.xinuos.com/elf/07-pheader.html)

Stage initialized bytes into zeroed writable NX pages and apply final permissions before entering Ring 3. Reserve a four-page RW/NX stack below the upper user boundary with a lower guard. Supply `argc`, null-terminated pointer vectors for arguments and environment, and the native `AT_PAGESZ`, `AT_ENTRY`, and `AT_NULL` pairs at a 16-byte-aligned RSP. Keep the program root inactive until all pages and stack bytes are ready and destroy the root after any setup failure.

Build a small freestanding Rust executable with the pinned compiler and link it separately for VM tests. It verifies the ABI and BSS in Ring 3 with no host runtime. Native boot uses the separate init archive from ADR 011.

## ADR 011 · Read-only initramfs and native init

Use one Limine module for the initial root archive. Check the descriptor address and length before borrowing data. Require the page-rounded physical span to be reserved as Limine executable/module memory, outside the kernel image and all other memory types. Keep that span out of the frame allocator and preserve its original HHDM address in supervisor R/NX mappings. Read back each leaf before activating the kernel root. Only ELF segment bytes are copied into the private lower-half process mappings. [Limine module and memory-map protocol](https://github.com/limine-bootloader/limine-protocol/blob/trunk/PROTOCOL.md)

Use a small B-nix v1 archive for early boot. The image consists of the eight ASCII bytes `BNIXRAM1`, a little-endian u32 file count, that many records, then a little-endian CRC-32/ISO-HDLC of all preceding bytes. Each record is a little-endian u16 path length, zero u16 reserved field, little-endian u32 file length, path bytes, and file bytes, with no padding. The archive is capped at 4 MiB including its header and checksum, with 1–128 regular files and paths of at most 255 bytes.

Archive keys omit the leading slash and sort in strictly increasing byte order. Components are ASCII letters, digits, dot, underscore, or hyphen. Reject empty components, dot and dot-dot components, file/directory prefix collisions, trailing bytes, and duplicate or unordered keys. Directories are implicit. The format has no links, compression, permissions, or mutable metadata. Validate the entire image without allocation before exposing borrowed bytes by exact absolute path. CRC detects accidental damage. The boot trust model and future image authentication are documented in [SECURITY.md](SECURITY.md).

Build `userspace/init` as a separate static ELF64 with the pinned compiler. Package it as `/sbin/init` in the archive for every ISO. Boot requires a valid archive, a loadable init, and a successful exit with the initial process frame budget recovered. The current init checks its startup argument and writes to the native console before exiting. Service supervision depends on the scheduler and process lifecycle.

## ADR 012 · Eager legacy state isolation at the synchronous Ring 3 boundary

Require x87, FXSR, SSE and SSE2. Disable OSXSAVE and AMD fast FXSAVE. Enable CR4.FSGSBASE only when CPUID advertises it. Establish null FS/GS selectors and zero bases under the kernel's own GDT before any user entry. Limine's selectors belong to its GDT.

Preserve the kernel caller's aligned FXSAVE64 image and FS/GS selectors and hidden bases on the guarded BSP stack. Enter each new process with an initialized image and null FS/GS. Use FNINIT before FXRSTOR to clear x87 error pointers on CPUs where a restore alone can leave them unchanged. Exit and attributable user faults abandon the trap stack and restore the caller's image. Returning syscalls and exception handlers keep the user state in registers because the kernel avoids FP/SIMD and FS/GS-relative accesses. A per-thread saved context and suspended-state ownership are prerequisites for timer preemption. [AMD64 Architecture Programmer's Manual](https://docs.amd.com/api/khub/documents/sfvvekC9mDflu6vd3R0NXA/content)

## ADR 013 · Proposed native root filesystem commit protocol

Use a first-party, versioned copy-on-write format for the experimental persistent root volume. FAT32 serves the EFI System Partition. The VFS owns descriptor, permission and path semantics independently of either format. Keep the disk layout provisional until the host checker and fault matrix can validate it.

Serialize commits per writable volume. Allocate new data and metadata outside every extent reachable from either recoverable checkpoint. Write new extents and flush the block device, publish an independently checksummed root and generation to the other checkpoint slot, then flush the device again before acknowledging commit. Expose writable mounts only when the transport can report write completion and acknowledged flush. Reuse extents only after the durable checkpoint update leaves them unreachable from both roots and when no open handle pins them. Stop on I/O failure or ambiguous allocation state and leave recovery to validated reopening.

At mount, bound all reads to the authorized partition and validate both checkpoint records independently. Validate the selected root's tree, extent ranges, allocation accounting and checksums before serving files. Recover the highest valid generation. Treat overlapping allocations and conflicting roots at the same generation as corruption. Define file size limits, directory depth, ownership and on-disk checksums before freezing the first format version.

The experimental `bnix-rootfs` codec stores its two version-zero records in partition-relative sectors 0 and 1 with zero padding. Each record binds volume identity, generation, logical geometry, root location and a CRC-32/ISO-HDLC for the root sector. A separate CRC covers the record header. The reader checks exact transfer lengths, reserved ranges, both root sectors and equal-generation conflicts. The next slices verify full tree ownership and fault-injected commit ordering.

**December 20 amendment.** The historical v0 binding is superseded on the M4 candidate by version 1 of checkpoint magic `BNIXROOT` and Castagnoli CRC-32C over the complete root sector. An IEEE CRC over an IEEE-checksummed typed sector can have a constant residue for a given layout. Keeping the typed metadata and checkpoint-header checksum IEEE while using a distinct outer polynomial rejects this demonstrated alternative-root substitution. Recognized v0 records are refused by v1 readers and writers. No migration or authentication is implied. The native restart oracle continues to compare every byte of the disposable image. See [M4 integration](M4_RESUME_AND_INTEGRATION.md).

Experimental directory leaves bind their records to a nonzero owner inode and protect the header and records with CRC-32/ISO-HDLC. Entries contain the child inode, file type and a case-sensitive UTF-8 name, sorted by its encoded bytes. A leaf validates its complete input before exposing records. Names are 1–255 bytes and cannot be dot components or contain separators or control characters. Host tests exercise 1,000 directory entries across bounded leaves. Tree indexing, persistent file data and permission enforcement are separate integration steps.

The experimental read-only directory view verifies that every leaf belongs to the expected directory, preserves strict global name order across physical fragments, and checks all leaves before returning a match. It rejects unbounded or overlapping ranges before I/O. A host test reopens a disposable image with 1,000 entries arranged across 42 leaves and verifies lookup through reversed physical extents.

Build a deterministic formatter and offline checker. Use a fault-injecting block backend to cut after each write and flush and require an intact old or new tree with consistent allocation accounting. Separately verify restart and readback through fresh QEMU processes with explicitly configured flush semantics. The M4 gate also requires 32 MiB files, at least 1,000 files and directories, full-disk handling, permissions, and rename/unlink recovery. [M4 specification](SPEC.md)

## ADR 014 · Bounded firmware topology snapshots

Limine base revision 3 supplies a physical RSDP and does not promise ACPI memory in the original HHDM. Snapshot the boot memory map authority before replacing the loader root. Admit only explicitly reported, disjoint, page-aligned ACPI-reclaimable RAM, with a 32-range and 4 MiB budget. Install supervisor read-only, NX pages and keep them outside allocator ownership. Copy bounded table bytes after verifying the active root, full extent and page leaf protection. Validate the RSDP, root table and MADT checksums and compare enabled MADT CPU IDs with the Limine set. Reject inconsistent, missing, oversized and duplicate topology. Retain the existing PIC and APIC policy until device ownership and verified interrupt-route installation are available. The firmware table is observational authority for topology and does not grant arbitrary mapping or IRQ authority.

## ADR 015 · Elapsed-time FLUSH observations in QEMU fixtures

Independent diagnostics reproduced the historical RootFlush timeout class by delaying delivery for 40 ms after a real durable flush. The original 65,535 observations were exhausted before the device used index advanced. A portable request bus may provide a validated elapsed clock for FLUSH while preserving the original count-bounded policy for buses without one. In the exclusive PC-compatible VM fixture, calibrate the BSP TSC against two idle PIT channel 2 intervals of approximately 10 ms. Derive a nominal 250 ms service deadline from the measured samples, reject inconsistent or backwards time, and retain a finite stalled-clock watchdog. The fixture's budget is approximately four times the measured failing delivery interval. Observe the used ring before expiry so an already valid completion is retained if the guest resumes after its deadline; an empty ring at deadline remains a terminal timeout and freezes the session pending reset. Run unchanged strict interruption/restart oracles with 40 ms and 300 ms injected response delays as independent control and negative evidence. The timer is VM-test-only; ordinary asynchronous device ownership needs a production clock and I/O scheduler. See [QA evidence](coordination/agents/04-m4-dec20-flush-qa.md).
