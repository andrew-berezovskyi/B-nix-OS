# Kernel session handoff

## Paused baseline

M0, M1, and M2 are verified. Kernel commit `3b4fa5e` and its dependencies are integrated in the tested `main` baseline `4901df6`. The stop point is after M2 acceptance and before the first M3 Ring 3 implementation. No M3 implementation was started during this checkpoint.

| Completed work | Source and decisions |
| --- | --- |
| Legacy audit and Rust UEFI bootstrap | Preserved the legacy refs. The Rust workspace boots through pinned Limine and OVMF and verifies COM1, a timer probe, and defined exception diagnostics. ADRs 001–002 describe the independent kernel and reproducible bootstrap. |
| Physical memory | Reserved non-usable and live boot ranges and implemented a sparse frame allocator. `crates/bnix-memory/` owns the allocator, with the compact bitmap described in ADR 003. |
| Paging | `kernel/src/memory/paging.rs` builds a kernel-owned four-level hierarchy, applies supervisor NX/W^X, manages writable aliases, and handles transactional map/unmap/protect within the owned window. See ADR 004. |
| Stack guards | `kernel/src/main.rs`, `kernel/src/arch/exceptions.rs`, `kernel/src/arch/vectors.S`, and the mapper establish the independent 64 KiB BSP stack plus guards for BSP, RSP0, double fault, NMI, and machine check. See ADR 005. |
| Kernel heap | `crates/bnix-memory/src/heap.rs` and `kernel/src/memory/heap.rs` provide a separate guarded 256 KiB RW/NX buddy arena with external metadata, coalescing, accounting, and recoverable exhaustion. See ADR 006. |
| Verification and reference docs | The host allocator tests, kernel memory test modules, and `xtask/src/{main,vm}.rs` exercise the new code. [Architecture](ARCHITECTURE.md), [decisions](DECISIONS.md), [ABI](ABI.md), [security](SECURITY.md), [testing](TESTING.md), and [status](STATUS.md) record the accepted design. |

## Recorded results and limitations

- On the accepted build, formatting and Clippy passed. `cargo test --locked -p bnix-memory -p xtask` passed 12 host tests. `cargo xtask test` and `cargo xtask test --suite memory-high` passed 24 QEMU cases across 256 MiB, 1 GiB, and 6 GiB. Each case returned QEMU exit 33. [Accepted main CI](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49771989331)
- At the documentation checkpoint, loading the existing Rustup environment in WSL enabled `cargo fmt --all -- --check`, `cargo test --locked -p bnix-memory -p xtask`, and `cargo xtask image`. All exited 0. The 12 host tests passed and the rebuilt ISO matched the accepted SHA-256. `cargo xtask test --suite heap` also exited 0 with one 256 MiB QEMU case and guest exit 33. The serial log is under `target/bnix/heap/`. The full QEMU matrix above is from the accepted build.
- The 6 GiB VM wrote and read `0xface4badf00dcafe` at physical `0x100001000`, rejected duplicate free, and recovered from exhaustion. Paging cases exercised mapping operations, faults, NX/W^X, and rollback. The BSP guard fault arrived on IST1 with the expected CR2. The heap recovered its entire arena after 10,000 cycles with zero live allocations.
- The production 256 MiB VM emitted `BNIX_HEAP_READY` and `BNIX_BOOT_OK`. An external timeout ended the idle VM with exit 124. ISO and ELF hashes matched across separate source paths. Commands, profiles, hashes, and local log paths are in [STATUS.md](STATUS.md).
- The original heap OOM test relied on an allocation call Rust could optimize away. The corrected probe exercises `GlobalAlloc` directly. Earlier image reproducibility issues from absolute debug paths and a random GPT GUID were corrected before acceptance.
- Ring 3 isolation and entry, checked user pointers, native ELF64 loading, scheduling, task lifecycle, and init remain pending. The verified VM minimum is 256 MiB. Physical hardware and the project license remain open.

## Resume sequence

1. Verify the GitHub identity and remote under [AGENTS.md](../AGENTS.md), fetch `origin/main`, and inspect both worktrees for newer changes. Keep legacy refs separate.
2. Read the M3 gate in [SPEC.md](SPEC.md) and review the current ABI, architecture, and ADRs. Use Linux or WSL2 and the pinned toolchain and boot assets in [TESTING.md](TESTING.md).
3. Start with a controlled Ring 3 transition and return through a kernel-owned entry point. Verify the user selectors, user page permissions, privileged stack switching, and the kernel return path in a focused disposable QEMU case. Install and verify handlers before exposing the transition.
4. Use that verified boundary for checked syscalls and user memory, then ELF64 loading, task lifecycle, and scheduling. Record focused diagnostics and run the M0–M2 regression suite before integrating each verified slice. Keep M3 open until its complete acceptance criteria pass.
