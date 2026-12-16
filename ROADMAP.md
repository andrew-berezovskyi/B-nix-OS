# Roadmap

| Milestone | Scope |
|---|---|
| M0 | Legacy audit and reproducible tooling |
| M1 | x86-64 UEFI boot, diagnostics, interrupts, and smoke tests |
| M2 | Physical and virtual memory, kernel heap |
| M3 | Ring 3, native ELF64, scheduling, and init |
| M4 | SMP, VFS, VirtIO, and persistent storage |
| M5 | Graphical desktop |
| M6 | Networking and secure web access |
| M7 | Packages, store, and updates |
| M8 | Installer and validated physical hardware |
| M9 | Graphics acceleration, multimedia, and peripherals |
| M10 | SDK, development tools, and AI assistant |
| M11 | Linux and Windows compatibility |

M0 through M2 are verified in QEMU. M3 is in progress. A private VM probe exercises the Ring 3 transition and return. The next slice defines process-owned address spaces and checked access to user memory before exposing native syscalls. See the [kernel handoff](docs/RESUME_KERNEL.md) for the implementation and verification sequence.

[Status and evidence](docs/STATUS.md) · [Acceptance criteria](docs/SPEC.md)

The official website and final logo are published. See [branding status](docs/BRANDING_STATUS.md) and the [branding handoff](docs/RESUME_BRANDING.md) for release and OS integration work.
