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

M0 through M2 are verified in QEMU. The next M3 slice is a controlled Ring 3 transition and return through the kernel entry point.

[Status and evidence](docs/STATUS.md) · [Acceptance criteria](docs/SPEC.md)

Public presentation and the official website follow a separate workstream. See [branding status](docs/BRANDING_STATUS.md) for the current checkpoint and [resume notes](docs/RESUME.md) for its next checks.
