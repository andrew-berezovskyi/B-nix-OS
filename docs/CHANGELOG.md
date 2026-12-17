# Changelog

## 2.0.0-dev

- Expanded the shared desktop renderer with stable shell and workspace identities, independent Files panes, bounded Calculator editing, Terminal selection, and Task Monitor input tied to painted process identities.
- Added checkpoint-guarded signed catalogue queries, immutable package verification and guarded staging admission. The SDK smoke exports the verified root executable and runs it in separate native QEMU profiles.
- Verified read-only EFI fixture dispatch and boot of the normal shell from a disposable GPT/FAT32 VirtIO disk. First-run draft persistence remains a separate Linux fixture. Native installer and desktop acceptance remain open.
- Recorded experimental M4 state and the [December 17 checkpoint](checkpoints/2026-12-17.md), including the strict RootFS interruption test and its recorded runner failure.

- Preserved the C baseline and reproduced clean builds and QEMU login screens.
- Added an independent Rust workspace, x86-64 UEFI kernel, boot validation, timer probe, and exception diagnostics.
- Added physical range reservations and a sparse physical frame allocator. Added host and QEMU coverage for exhaustion, duplicate frees, and memory above 4 GiB.
- Added a kernel-owned four-level page hierarchy, supervisor NX/W^X, and owned window mappings with map, unmap, protect, and transactional out-of-memory handling.
- Added guarded bootstrap and exception stacks and a guarded, coalescing Rust kernel heap. Verified M2 in QEMU.
- Added the M3 Ring 3 hardware probe and tests for a privilege round trip, supervisor-page access, stack execution, and privileged instructions.
- Added private process page tables, checked user copies, SMEP/SMAP support, and QEMU coverage for root isolation and frame reclamation.
- Added the native x86-64 syscall entry, bounded console writes, process exit, and process-local fault teardown on the BSP.
- Added static ELF64 validation, process image loading, and a guarded entry stack for an independently linked native Rust program.
- Added the bounded, read-only Limine initramfs and boot of native `/sbin/init` in Ring 3, with QEMU checks for malformed archives and missing or invalid init.
- Isolated legacy x87/SSE and FS/GS state across synchronous Ring 3 execution and exercised it under two QEMU CPU profiles.
- Added freestanding libraries for checked GPT parsing, scalar surface composition, bounded damage, and experimental GUI handshake framing.
- Published the official GitHub Pages website and integrated the approved Silver Birch logo.
- Added CI, documented milestone gates, and standardized active repository content on English.
