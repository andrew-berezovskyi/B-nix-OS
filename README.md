<p align="center">
  <img src="branding/logos/horizontal.svg" alt="B-nix OS" width="320">
</p>

<p align="center">An independent x86-64 operating system in development, with its own Rust kernel.</p>

<p align="center">
  <a href="https://github.com/andrew-berezovskyi/B-nix-OS/actions/workflows/ci.yml"><img src="https://github.com/andrew-berezovskyi/B-nix-OS/actions/workflows/ci.yml/badge.svg?branch=main" alt="Rust kernel CI"></a>
  <img src="branding/badges/platform.svg" alt="Rust and x86-64">
</p>

<p align="center">
  <a href="https://andrew-berezovskyi.github.io/B-nix-OS/">Website</a> ·
  <a href="docs/TESTING.md">Get started</a> ·
  <a href="ROADMAP.md">Roadmap</a> ·
  <a href="https://github.com/andrew-berezovskyi/B-nix-OS/releases">Releases</a>
</p>

## Overview

B-nix OS boots its own modular monolithic Rust kernel through UEFI and Limine. It is developed independently of Linux. The normal image boots in QEMU and starts an interactive native Ring 3 shell over the serial console. The kernel owns physical memory, page tables, interrupts and process isolation.

The shared Rust renderer and Toolkit drive an interactive host-side Silver Birch desktop. Separate QEMU images verify a native CLI example and UI rendering in private process memory. Native graphical display, storage integration, networking and compatibility remain roadmap milestones. [Current status and verification record](docs/STATUS.md) · [Native integration plan](docs/NATIVE_INTEGRATION_MASTER_PLAN.md)

## Architecture

```mermaid
flowchart TD
    UEFI["UEFI / OVMF"] --> Limine["Limine boot handoff"]
    Limine --> Kernel["B-nix OS Rust kernel · Ring 0"]
    Kernel --> Memory["Physical allocator and four-level paging"]
    Kernel --> Diagnostics["COM1, timer, and CPU exception handlers"]
    Kernel --> Userspace["Native Ring 3 init and serial shell"]
    Userspace -. "Pending native services" .-> Desktop["Silver Birch graphical desktop"]
```

| Area | Status |
| --- | --- |
| x86-64 UEFI boot and COM1 | Verified in QEMU |
| Physical frame allocation and NX/W^X paging | Verified in QEMU |
| Guarded BSP and exception stacks | Verified in QEMU |
| Guarded RW/NX kernel heap | Verified in QEMU |
| Ring 3 hardware boundary | Verified in QEMU VM-test profiles |
| Private process address spaces and checked user copies | Verified in QEMU VM-test profiles |
| Native syscall entry, process exit, and user fault teardown | Verified in QEMU with fixed user payloads |
| Static ELF64 startup and guarded argument stack | Verified in the focused QEMU loader case |
| Read-only initramfs and native `/sbin/init` | Verified in QEMU with malformed archive rejection |
| Native scheduler and process lifecycle | On the normal image, init launches a separate Ring 3 shell and waits for its exit. The shell accepts `help`, `echo TEXT`, and `exit [STATUS]` over the serial console. QEMU test profiles also cover 16 private processes and bounded IPC. |
| Persistent storage and SMP | Separate QEMU profiles exercise AP execution and disposable VirtIO storage. Production SMP and mounted persistent RootFS remain open. |
| Graphical desktop and applications | Shared Rust renderer and application logic verified on the host. Native display, input and application services remain open. |
| Networking | Planned |
| Linux and Windows application compatibility | Long-term research |

[Architecture](docs/ARCHITECTURE.md) · [Roadmap](ROADMAP.md) · [Native ABI status](docs/ABI.md)

## Quick start

Use Linux or Ubuntu on WSL2 with Rustup, QEMU, OVMF, binutils and Xorriso. Install the [documented prerequisites](docs/TESTING.md), then run from the repository root.

```bash
cargo xtask fetch
cargo xtask doctor
cargo xtask run --memory 1024 --cpus 1
```

For an ISO, run `cargo xtask image`. The image is written to `target/bnix/normal/bnix.iso`. Use the [testing guide](docs/TESTING.md) for VM profiles and regression commands. See [release policy](docs/RELEASE.md) for published builds.

## Contribute

Check [development status](docs/STATUS.md) and [CONTRIBUTING.md](CONTRIBUTING.md) before changing a subsystem. Use [Issues](https://github.com/andrew-berezovskyi/B-nix-OS/issues) for reproducible defects and [Discussions](https://github.com/andrew-berezovskyi/B-nix-OS/discussions) for design questions. Send vulnerabilities through the [private reporting process](SECURITY.md).

The project license is [pending the owner's decision](docs/LICENSING.md). Third-party terms are documented in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
