# Kernel session handoff

## Current baseline

M0, M1, and M2 are verified. M3 is in progress. The static ELF64 slice extends the syscall and process-teardown baseline `05b1222`. Subsequent M3 work starts with initramfs and native init.

| Completed work | Source and decisions |
| --- | --- |
| Legacy audit and Rust UEFI bootstrap | Preserved the legacy refs. The Rust workspace boots through pinned Limine and OVMF and verifies COM1, a timer probe, and defined exception diagnostics. ADRs 001–002 describe the independent kernel and reproducible bootstrap. |
| Physical memory | Reserved non-usable and live boot ranges and implemented a sparse frame allocator. `crates/bnix-memory/` owns the allocator, with the compact bitmap described in ADR 003. |
| Paging | `kernel/src/memory/paging.rs` builds a kernel-owned four-level hierarchy, applies supervisor NX/W^X, manages writable aliases, and handles transactional map/unmap/protect within the owned window. See ADR 004. |
| Stack guards | `kernel/src/main.rs`, `kernel/src/arch/exceptions.rs`, `kernel/src/arch/vectors.S`, and the mapper establish the independent 64 KiB BSP stack plus guards for BSP, RSP0, double fault, NMI, and machine check. See ADR 005. |
| Kernel heap | `crates/bnix-memory/src/heap.rs` and `kernel/src/memory/heap.rs` provide a separate guarded 256 KiB RW/NX buddy arena with external metadata, coalescing, accounting, and recoverable exhaustion. See ADR 006. |
| Ring 3 VM probe | `kernel/src/arch/user.{rs,S}`, `kernel/src/memory/paging/user_probe.{rs,S}`, the existing IDT and pager, and `xtask/src/{main,vm}.rs` implement the CPL3 round trip, hardware isolation checks, and frame recovery. See ADR 007 and the M3 evidence in [STATUS.md](STATUS.md). |
| Process-owned address spaces | `kernel/src/memory/paging/space.rs` owns roots and private pages and validates complete user byte ranges before copy. The paging HAL switches CR3 and enables SMEP and SMAP where supported. See ADR 008 and the QEMU evidence in [STATUS.md](STATUS.md). |
| Native syscalls and termination | `kernel/src/arch/syscall.{rs,S}` owns native entry and IRETQ return. `kernel/src/process.rs` owns synchronous execution, console writes, terminal outcomes, and address-space cleanup. See ADR 009 and the syscall ABI in [ABI.md](ABI.md). |
| Static ELF64 and initial stack | `crates/bnix-elf/` owns the first-party parser and host tests. `kernel/src/process/elf.rs` and its test module own mapping, startup stack construction, and rollback checks. `kernel/build.rs` compiles the embedded Rust program from `userspace/elf-probe/{main.rs,linker.ld}`. `xtask/src/{main,vm}.rs` and kernel CI include the dedicated ELF case. |
| Verification and reference docs | The host allocator tests, kernel memory test modules, and `xtask/src/{main,vm}.rs` exercise the new code. [Architecture](ARCHITECTURE.md), [decisions](DECISIONS.md), [ABI](ABI.md), [security](SECURITY.md), [testing](TESTING.md), and [status](STATUS.md) record the accepted design. |

## Recorded results and limitations

- On the accepted build, formatting and Clippy passed. `cargo test --locked -p bnix-memory -p xtask` passed 12 host tests. `cargo xtask test` and `cargo xtask test --suite memory-high` passed 24 QEMU cases across 256 MiB, 1 GiB, and 6 GiB. Each case returned QEMU exit 33. [Accepted main CI](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49771989331)
- At the documentation checkpoint, loading the existing Rustup environment in WSL enabled `cargo fmt --all -- --check`, `cargo test --locked -p bnix-memory -p xtask`, and `cargo xtask image`. All exited 0. The 12 host tests passed and the rebuilt ISO matched the accepted SHA-256. `cargo xtask test --suite heap` also exited 0 with one 256 MiB QEMU case and guest exit 33. The serial log is under `target/bnix/heap/`. The full QEMU matrix above is from the accepted build.
- The 6 GiB VM wrote and read `0xface4badf00dcafe` at physical `0x100001000`, rejected duplicate free, and recovered from exhaustion. Paging cases exercised mapping operations, faults, NX/W^X, and rollback. The BSP guard fault arrived on IST1 with the expected CR2. The heap recovered its entire arena after 10,000 cycles with zero live allocations.
- The production 256 MiB VM emitted `BNIX_HEAP_READY` and `BNIX_BOOT_OK`. An external timeout ended the idle VM with exit 124. ISO and ELF hashes matched across separate source paths. Commands, profiles, hashes, and local log paths are in [STATUS.md](STATUS.md).
- The original heap OOM test relied on an allocation call Rust could optimize away. The corrected probe exercises `GlobalAlloc` directly. Earlier image reproducibility issues from absolute debug paths and a random GPT GUID were corrected before acceptance.
- The ELF checkpoint passed 18 host tests, host Clippy, both kernel Clippy profiles, and `cargo xtask test --suite elf` with QEMU exit 33. The 256 MiB VM checked startup stack alignment and contents, both BSS pages, rejection of malformed files and arguments, and frame recovery after partial-map OOM. See [STATUS.md](STATUS.md) and `target/bnix/elf/elf-256m.serial.log`.
- Validation is deliberately split from mapping. The current static ABI rejects dynamic inputs, page-sharing segments, W+X, and entries outside executable file bytes. It reserves four RW/NX stack pages above a guard and sets up `AT_PAGESZ`, `AT_ENTRY`, and `AT_NULL`. No external parser dependency was added.
- The first fixture build failed on assembly-section quoting. It was corrected before the successful focused run. Extended CPU state, scheduling, full task lifecycle, initramfs, and init remain open.

## Resume sequence

1. Verify `andrew-berezovskyi` under [AGENTS.md](../AGENTS.md), fetch `origin/main`, and inspect the active branch and worktrees. Keep the legacy and branding refs separate.
2. Read the M3 gate in [SPEC.md](SPEC.md), the [ABI](ABI.md), and ADR 010. Recheck with `cargo xtask test --suite elf` and review the QEMU evidence in [STATUS.md](STATUS.md).
3. Add a bounded, read-only initramfs parser and a verified module handoff. Cover truncated records, bounds, names, duplicate paths, and payload lookup before passing bytes to the ELF loader.
4. Load the first native init executable from the archive through the existing address-space and startup stack interfaces. Verify startup and error teardown in QEMU and preserve the preceding milestone regressions.
5. Continue M3 with extended CPU-state isolation and scheduled process lifecycle. Keep the later milestones gated on the M3 acceptance criteria.
