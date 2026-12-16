# Hardware and VM profiles

The bootstrap profile uses q35, TCG, qemu64, 4 MiB OVMF CODE/VARS, SATA CD-ROM, and COM1. Boot regression tests use 1024 MiB and one or two vCPUs. Memory tests use 256 MiB, 1024 MiB, and a separate 6144 MiB profile. Ring 3 transition and fault cases each use 256 MiB and one vCPU. The graphical profile uses std VGA. The headless profile sets `-vga none`. See [STATUS.md](STATUS.md) for verified results.

The `address-spaces` and `syscalls` cases use 256 MiB, one vCPU, and the TCG `qemu64,+smep,+smap` CPU to verify checked copies with both hardware protections active.

Local OVMF was Ubuntu `2024.02-2ubuntu0.7`. The CODE SHA-256 was `4f3197348f45f06d078c79836fc5041a983e335868d00568f037a2c2169d2a08`. The VARS template SHA-256 was `5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e`.

The dedicated PCI probe uses QEMU q35 with 256 MiB and one `qemu64` vCPU. Its modern VirtIO block function is optional and uses a disposable read-only raw image. Discovery reads PCI configuration dwords on the root bus. Native MMIO and disk transfer support need separate tests.

`bnix-acpi` decodes byte slices for the RSDP, SDT headers, RSDT/XSDT entries and the x86 MADT records used for local APIC, x2APIC and I/O APIC discovery. It prefers XSDT when present, checks both applicable RSDP checksums, bounds table extents and entry counts, and exposes interrupt source overrides and the optional 64-bit LAPIC address override. Physical address authorization and native firmware table discovery remain pending. [ACPI software programming model](https://uefi.org/specs/ACPI/6.5_A/05_ACPI_Software_Programming_Model.html)

The AP rendezvous profile uses the pinned Limine multiprocessor handoff in xAPIC mode. It checks the observed LAPIC identity, per-CPU stack and descriptor ownership, the active kernel CR3, and completed AP-local work before the BSP reports readiness. `cargo xtask test --suite smp` covers `qemu64` and `max` at 1, 2 and 4 vCPUs with 256 MiB. The kernel worker also exercised 8 vCPUs under each CPU model. APs park with maskable interrupts disabled after the rendezvous. Multicore process scheduling, shared allocator contention and TLB shootdowns need separate acceptance tests.

Physical PCs, KVM, Hyper-V guests, Secure Boot, USB, NVMe, Wi-Fi, GPU acceleration and TPM remain unverified. Host tool versions are in [DEPENDENCIES.md](DEPENDENCIES.md).
