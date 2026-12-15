# Architecture decisions

## ADR 001 · Independent kernel and legacy preservation

The Rust migration started from `main` on `feature/rust-x86_64`. A branch and tag preserve the legacy SHA. The stabilization branch and its Buildroot/Linux prototype remain in Git as a historical direction. The active kernel boots through UEFI and Limine and runs its own Ring 0 code. GUI components and complex parsers will run in userspace after verifying the privilege boundary.

## ADR 002 · Reproducible bootstrap profile

Use Rust 1.88.0 stable with the official `x86_64-unknown-none` target. The Linux `xtask` uses `std`. Limine v10.6.6 is pinned by binary commit and by SHA-256 for each EFI asset and its license. The M1 El Torito UEFI ISO provides an EFI boot image and a fallback EFI path. Xorriso uses fixed timestamps and a deterministic GPT GUID. Kernel debug paths are remapped to `/bnix`. A writable installation disk with GPT and an ESP needs separate verification.

## ADR 003 · Compact physical frame bitmap

The allocator stores a table of usable extents and a dense bitmap indexed by usable frame ordinal. A bitmap indexed by physical page number would spend storage on holes and high MMIO addresses. This design needs no early heap and supports sparse physical RAM above 4 GiB.

The planner checks order, bounds, and overlaps. Limine non-usable entries, unknown types, and omitted addresses remain unavailable. Page zero and the metadata reservation are excluded explicitly. Kernel and RSDP spans marked as usable fail boot validation. Metadata occupies whole pages in a usable range and stays mapped through the HHDM. Bootloader-reclaimable memory stays reserved while the kernel uses Limine's tables and stack. The free bitmap is owned by the BSP until the project introduces a synchronization and ownership policy.
