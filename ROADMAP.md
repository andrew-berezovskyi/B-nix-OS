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
| M7 | Packages, store, and updates |
| M8 | Installer and validated physical hardware |
| M9 | Graphics acceleration, multimedia, and peripherals |
| M10 | SDK, development tools, and AI assistant |
| M11 | Linux and Windows compatibility |

M0 through M2 are verified in QEMU. M3 is in progress. Normal init runs in the production scheduler. VM profiles verify hardware preemption of 16 separate Ring 3 contexts, non-interactive shell commands, idle wakeup and experimental blocking sleep. Next are persistent multi-process ownership, interactive input, wait/reap and IPC. See the [kernel handoff](docs/RESUME_KERNEL.md) for the verification sequence.

[Status and evidence](docs/STATUS.md) · [Acceptance criteria](docs/SPEC.md)

[Six-role development plan](docs/coordination/PARALLEL_PLAN.md) · [Parallel task board](docs/coordination/BOARD.md) · [Integration record](docs/coordination/INTEGRATION.md)

The official website and final logo are published. See [branding status](docs/BRANDING_STATUS.md) and the [branding handoff](docs/RESUME_BRANDING.md) for release and OS integration work.
