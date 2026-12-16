# Kernel session handoff

## Current baseline

M0, M1, and M2 are verified. M3 is in progress. Native init and synchronous extended-state isolation have QEMU evidence. Next is timer-driven scheduling with per-thread resumable state.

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
| Static ELF64 and initial stack | `crates/bnix-elf/` owns the first-party parser and host tests. `kernel/src/process/elf.rs` and its test module own mapping, startup stack construction, and rollback checks. `kernel/build.rs` links `userspace/elf-probe/main.rs` with `userspace/linker.ld` for VM testing. |
| Initramfs and native init | `boot/limine.conf`, `kernel/src/boot.rs`, and `kernel/src/memory/paging.rs` supply, validate, reserve, and preserve the archive module. `crates/bnix-initramfs/` validates its format without allocation. `xtask/src/vm/initramfs.rs` creates the archive and malformed ISO inputs. `userspace/init/` implements the separately built native program. `kernel/src/main.rs` and `kernel/src/process.rs` load it through the first-party ELF path and check teardown. |
| Synchronous extended state | `kernel/src/arch/{cpu.rs,user.rs,user.S}` own feature gating and state transitions. `kernel/src/process/extended_test.{rs,S}` and `xtask/src/vm.rs` exercise reset and preservation in both QEMU CPU profiles. |
| Verification and reference docs | The host allocator tests, kernel memory test modules, and `xtask/src/{main,vm}.rs` exercise the new code. [Architecture](ARCHITECTURE.md), [decisions](DECISIONS.md), [ABI](ABI.md), [security](SECURITY.md), [testing](TESTING.md), and [status](STATUS.md) record the accepted design. |

## Recorded results and limitations

- On the accepted build, formatting and Clippy passed. `cargo test --locked -p bnix-memory -p xtask` passed 12 host tests. `cargo xtask test` and `cargo xtask test --suite memory-high` passed 24 QEMU cases across 256 MiB, 1 GiB, and 6 GiB. Each case returned QEMU exit 33. [Accepted main CI](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49771989331)
- At the documentation checkpoint, loading the existing Rustup environment in WSL enabled `cargo fmt --all -- --check`, `cargo test --locked -p bnix-memory -p xtask`, and `cargo xtask image`. All exited 0. The 12 host tests passed and the rebuilt ISO matched the accepted SHA-256. `cargo xtask test --suite heap` also exited 0 with one 256 MiB QEMU case and guest exit 33. The serial log is under `target/bnix/heap/`. The full QEMU matrix above is from the accepted build.
- The 6 GiB VM wrote and read `0xface4badf00dcafe` at physical `0x100001000`, rejected duplicate free, and recovered from exhaustion. Paging cases exercised mapping operations, faults, NX/W^X, and rollback. The BSP guard fault arrived on IST1 with the expected CR2. The heap recovered its entire arena after 10,000 cycles with zero live allocations.
- The production 256 MiB VM emitted `BNIX_HEAP_READY` and `BNIX_BOOT_OK`. An external timeout ended the idle VM with exit 124. ISO and ELF hashes matched across separate source paths. Commands, profiles, hashes, and local log paths are in [STATUS.md](STATUS.md).
- The original heap OOM test relied on an allocation call Rust could optimize away. The corrected probe exercises `GlobalAlloc` directly. Earlier image reproducibility issues from absolute debug paths and a random GPT GUID were corrected before acceptance.
- The ELF checkpoint passed 18 host tests, host Clippy, both kernel Clippy profiles, and `cargo xtask test --suite elf` with QEMU exit 33. The 256 MiB VM checked startup stack alignment and contents, both BSS pages, rejection of malformed files and arguments, and frame recovery after partial-map OOM. See [STATUS.md](STATUS.md) and `target/bnix/elf/elf-256m.serial.log`.
- Validation is deliberately split from mapping. The current static ABI rejects dynamic inputs, page-sharing segments, W+X, and entries outside executable file bytes. It reserves four RW/NX stack pages above a guard and sets up `AT_PAGESZ`, `AT_ENTRY`, and `AT_NULL`. No external parser dependency was added.
- The first ELF fixture build failed on assembly-section quoting. It was corrected before the successful focused run.
- The initramfs checkpoint passed 21 host tests, strict Clippy, and 41 QEMU regression cases, including the eight focused initramfs cases. A valid 256 MiB image executed init and restored all process frames. Seven malformed or incomplete inputs failed with exact diagnostics before Ring 3 startup and returned debug exit 35. The production ISO reached boot readiness before an external timeout. A clean-source build matched the kernel, archive, and ISO checksums. [Status and logs](STATUS.md)
- The first host run exposed stale serial fixtures for the mandatory init markers. Updating the fixtures restored host coverage. The kernel uses the versioned, uncompressed archive in ADR 011. The present init runs synchronously, uses its checked startup stack and native console, then exits. Scheduling, extended CPU-state isolation, parent/child lifecycle, service supervision, wait queues, shell, and IPC remain open.

## Resume sequence

1. Verify `andrew-berezovskyi` under [AGENTS.md](../AGENTS.md), fetch `origin/main`, and inspect the active branch and worktrees. Keep the legacy and branding refs separate.
2. Read the M3 gate in [SPEC.md](SPEC.md), the [ABI](ABI.md), and ADRs 009–011. Recheck `cargo xtask test --suite initramfs` and review [STATUS.md](STATUS.md).
3. Rerun `cargo xtask test --suite extended-state`. Review [the worker handoff](coordination/agents/02-kernel.md) and fetch `codex/team-kernel` for the unlinked ready-queue checkpoint `1dca8f5`.
4. Introduce scheduler-owned resumable contexts and the timer-driven single-core round-robin path. Verify x87/SSE and FS/GS across suspension, preemption, at least 16 simultaneous independent processes and resource reclamation.
5. Build wait/reap, blocking input, basic IPC, and a native shell on scheduled processes. Keep later milestones gated on M3 acceptance.
