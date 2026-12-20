# Roadmap

| Milestone | Scope |
|---|---|
| M0 | Legacy audit and reproducible tooling |
| M1 | x86-64 UEFI boot, diagnostics, interrupts, and smoke tests |
| M2 | Physical and virtual memory, kernel heap |
| M3 | Ring 3, native ELF64, scheduling, and init |
| M4 | SMP, VFS, VirtIO, and persistent storage |
| M5 | Graphical desktop under the [approved desktop specification](docs/M5_DESKTOP_SPEC.md) |
| M6 | Networking and secure web access |
| M7 | Packages, store, and updates under the master specification. [Offline package format and component contracts](docs/PACKAGE_FORMAT.md) |
| M8 | Installer and validated physical hardware |
| M9 | Graphics acceleration, multimedia, and peripherals |
| M10 | SDK, development tools, and AI assistant |
| M11 | Linux and Windows compatibility |

M0 through M3 are verified in QEMU. M4 includes hardware AP ELF execution, range shootdown, a read-only archive VFS, and native root checkpoint publication, name-based reads and interruption recovery on disposable VirtIO images. Its remaining gates include production SMP scheduling, persistent mounts, full file operations and fault-injected recovery of mutable files. The normal image runs a native interactive shell with a directional startup mailbox. Portable M5 renderer and application work continues while native desktop acceptance remains pending. See the [kernel handoff](docs/RESUME_KERNEL.md) for the verification sequence.

The December 20 owner-directed cycle resumes M4 on a dedicated integration branch, with higher-level feature development deferred until the native foundation is ready. The current candidate has verified RootFS v1 and scoped interrupted-write recovery, CPU-local entry ownership, ordinary AP control registration and local timer IRQs, the actual generation-owned BSP queue with single active Run ownership, a bounded shell restart, and controlled opt-in ordinary mounted read, write, rename, unlink, create, mkdir and rmdir. Eight consecutive publications and a separate 32-guest restart-after-every-publication matrix pass on the same shallow disposable volume, with exact read-only restart and device-refusal evidence. The controlled nested-file profiles verify real creation, write and unlink on the same volume through a two-directory path, plus a separate same-parent rename with independent live-handle cursors and read-only restart. A separately enrolled nested directory profile verifies empty folder creation and removal with both retained generations intact. Immutable process credentials are admission-owned. Production AP user placement, general device and volume lifecycle, general authentication, cross-parent rename and general nested directory mutation, integrated large storage and ordinary interrupted recovery remain acceptance gates. The shared Rust renderer and Toolkit continue to be preserved. See the [high-level handoff](docs/RESUME_HIGH_LEVEL.md) for component evidence and remaining native dependencies.

The resumed M4 work verifies ordinary BSP deadline sleep, independently exercises safe retirement after terminal mounted I/O failures, and verifies an ordinary read-only inventory of 1,000 files and 41 directories. General production multicore dispatch, general device/volume ownership and large mutable namespace acceptance remain required before the M4 review gate.

The portable RootFS writer supports replacement of an existing file's global index page, same-parent file rename across directory leaves, and bounded partial fixed-length COW through a registered mounted descriptor. An ordinary full-disk regression independently verifies ENOSPC, preserved open cursors and unchanged media on both QEMU CPU models. Native broader multi-page mutation and large write admission remain under validation. The current candidates include ordinary cooperative yield, portable balanced and drained CPU ownership, and atomic physical frame batches. Native production SMP and general device/volume ownership remain the critical path. See the [M4 task rotation](docs/coordination/BOARD.md#current-rotation-and-critical-path) for the remaining dependencies.

The [owner's parallel development plan](docs/coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) adds independent M8 installer planning and [M10 SDK work](sdk/README.md) to this cycle. Native milestones keep their acceptance order.

Resume from the [December 21 planned stop checkpoint](docs/checkpoints/2026-12-21.md), with the [December 20 M4 evidence](docs/checkpoints/2026-12-20.md) and [December 17 historical checkpoint](docs/checkpoints/2026-12-17.md). The [M4 handoff](docs/M4_RESUME_AND_INTEGRATION.md) and [native integration master plan](docs/NATIVE_INTEGRATION_MASTER_PLAN.md) describe the dependency order and acceptance tests. The owner reviews the verified candidate before main integration.

The current QEMU baseline independently verifies read-only UEFI boot from
prepared GPT/FAT32 media and Silver Birch Toolkit pixel checks inside a
guest process. Native desktop presentation, installer execution and
application launch from an installed package remain acceptance gates.
The package track verifies signed local catalogue activation, durable
checkpoint comparisons, exact archive admission and staging capacity.
The SDK smoke executes the immutable root ELF exported from a signed
package plan in QEMU. Installation and authenticated state changes
remain native service gates.

[Status and evidence](docs/STATUS.md) · [Acceptance criteria](docs/SPEC.md)

[Six-role development plan](docs/coordination/PARALLEL_PLAN.md) · [Parallel task board](docs/coordination/BOARD.md) · [Integration record](docs/coordination/INTEGRATION.md)

The official website and final logo are published. See [branding status](docs/BRANDING_STATUS.md) and the [branding handoff](docs/RESUME_BRANDING.md) for release and OS integration work.
