# B-nix OS 2.0 — Master Technical Specification and Codex Implementation Guide

- **Revision** 1.0 · 15 December 2026 · English translation
- **Project** https://github.com/andrew-berezovskyi/B-nix-OS
- **Purpose** Technical requirements, long-term roadmap, and standing instructions for Codex.
- **Status** The owner approved the product requirements. Technical recommendations and numerical budgets are initial engineering choices to validate experimentally. The original revision is preserved in Git commit `20e28fd5d1567c8b6bba5f9f9deaa57469cba8e1`.

---

## 0. Codex role and primary objective

Act as the systems engineer, operating system architect, Rust kernel developer, security engineer, and QA engineer for B-nix OS. Work in the existing repository. Design, implement, and progressively verify B-nix OS 2.0 as an independent modern desktop operating system with its own 64-bit Rust kernel. A UI demonstration or a new Linux distribution falls outside this objective.

This document defines the end goal. The first session audits and prepares the repository and, when the prerequisites are met, delivers a verified vertical slice of 64-bit boot. Continue subsequent sessions from the repository state. Require reproducible acceptance evidence before advancing to the next milestone. Implement and verify work that the current environment supports. Report the exact blocker when a test cannot run.

### 0.1. Owner decisions

- The long-term product is a full desktop alternative to Windows and Linux, with an independent operating system and kernel.
- Use a modular monolithic kernel with explicit internal interfaces and protected userspace.
- Target native x86-64 on Intel and AMD. i386 is outside the primary v2 architecture.
- Write new first-party system and application code in Rust. Use assembly only for justified low-level operations. Reviewed libraries, bootloaders, firmware, and ports may use other languages.
- Start with QEMU, then qualify a limited set of Intel and AMD UEFI PCs. Make hardware claims only for validated devices.
- Create an original modern UI inspired by the usability of macOS.
- Preserve the legacy C project in Git. Design and implement the new architecture independently.
- Vetted open-source dependencies and an existing bootloader are permitted. Use Redox and Linux chiefly as sources of engineering ideas.
- Balance performance, reliability, security, usability, and modern design.
- Pursue Linux and Windows application compatibility over time and track the verified scope accurately.

### 0.2. Integrity requirements

Use the independent B-nix kernel. Do not disguise a host OS, manufacture CPU or RAM data, simulate real operations with animations, or present a mock driver, test protocol, unfinished syscall, or stub as a working feature. Return explicit `Unsupported` or `ENOSYS` errors for unsupported operations. Record panics, TODOs, warnings, and unrun tests. Keep security controls enabled and preserve acceptance criteria when investigating regressions.

## 1. Initial audit and required architecture corrections

The static audit refers to `main` at `e58de374a9f38bbf6c6c1bcb6809d12dd45279ba`. Check the actual HEAD at startup. Read the current source, Makefile, boot configuration, and existing documentation. Rebuild from source. The initial ChatGPT audit did not compile or boot the OS, so reproduce both where tools are available.

| ID | Legacy file or issue | v2 requirement |
|---|---|---|
| L01 | `core/gdt.c`, `drivers/timer.c` — Ring 0 tasks, no TSS or user segments | Ring 3, distinct kernel and user stacks, verified privilege transitions |
| L02 | `mm/vmm.c` — 1024 identity-mapped 4 MiB PDEs and incomplete access control | Four-level paging, kernel-only mappings, separate address spaces, NX/W^X, guard pages |
| L03 | `core/kernel.c` — fixed 16 MiB heap at physical 16 MiB, `init_pmm()` is never called | Boot memory map, reservation manager, physical frame allocator, correct heap |
| L04 | `mm/pmm.c` — assumes RAM after 2 MiB is free and uses 32-bit arithmetic | Use authorized ranges only, checked arithmetic, address space above 4 GiB |
| L05 | `core/idt.c` — most CPU exception handlers are absent and STI runs early | Exception handlers, IST for critical faults, controlled IRQ setup, fault diagnostics |
| L06 | `grub.cfg` supplies three modules while `kernel.c` expects up to six | Versioned boot contract and required module checks by name or type |
| L07 | `fs/fs.c` — eight 512-byte blocks per file, 128 inodes, 1024 blocks. `calc.bin` is 9752 bytes | VFS, arbitrary supported file lengths, block cache, short-write checks |
| L08 | `fs/fs.c` — unchecked `name[28]` copies, global FD table, root-only model | Bounds and metadata validation, hierarchical paths, per-process descriptors, permissions |
| L09 | `core/syscall.c`, `fs/shell.c` — unchecked pointers and sizes, blocking `hlt` in an interrupt gate | `copy_from_user`/`copy_to_user`, bounded I/O, wait queues, correct interrupt state transitions |
| L10 | `include/timer.h` — `MAX_TASKS=4` and core, GUI, and blinker occupy three slots | Dynamic processes and threads, idle threads, schedulable entities, resource limits |
| L11 | `drivers/timer.c` — page directories are leaked and FPU/SIMD state is omitted | Lifecycle, cleanup, reference counts, FPU/XSAVE policy, SMP safety |
| L12 | `fs/shell.c` — limited ELF validation, manual seeking, incomplete cleanup | Checked ELF64 ranges and segment permissions, malformed-file rejection, allocation unwind |
| L13 | `gui/login.c` — fixed admin/1234 credentials and non-cryptographic hashing | First-run account setup, password KDF, auth service, UID/GID, permissions |
| L14 | `gui/*`, `drivers/vbe.c` — GUI, PNG and TTF decoding in Ring 0, fixed geometry | Ring 3 compositor, dynamic framebuffer, isolation, bounded image parsing |
| L15 | `drivers/ata.c` — unbounded polling and no error status or timeout | Device abstraction, bounded waits, error propagation, VirtIO first |
| L16 | Tracked objects, ISOs, disk images, duplicates, stray files, and no identified CI or project license | Reproducible builds, ignore rules, CI, licensing records, separate release artifacts |

Record current paths, lines, commit, and observed build and boot results in `docs/LEGACY_AUDIT.md`. Check the ELF loader specifically. `e_phoff` is absolute, and reading the header already moves the FD. Verify whether it adds the offset twice. Keep legacy fixes subordinate to the migration. Consider window caching, dirty rectangles, double buffering, and original branding. Reuse implementations or assets only after reviewing rights and technical suitability.

## 2. Git, migration, and workspace data safety

1. Record `git status --short --branch`, the current SHA, branches, remotes, and dirty or untracked files. Avoid `reset --hard`, `clean -fdx`, force pushes, rebases of shared history, and remote branch deletion. Preserve user edits and obtain authorization before stashing or overwriting them.
2. Preserve the actual legacy commit through `legacy/v1-x86` and, when authorized, `legacy-v1-baseline`. Verify existing refs before use and report naming conflicts without moving established refs.
3. Develop on `feature/rust-x86_64` or an approved migration branch within the same repository. Push, merge, publish releases, or change the default branch only with owner authorization. Respect managed worktree branch handling.
4. After preserving the baseline, generated outputs may be removed from the migration tree. Preserve Git history. `c_drive.img` may contain user data. Keep it intact and avoid republishing copies. Use new disposable images for VM tests.
5. Keep old files in the legacy archive or branch as needed. The v2 build must be independent of legacy `.o`, `myos.bin`, `calc.bin`, ISOs, and C source.
6. When the workflow authorizes commits, make small logical commits with explanations and tests. Maintain a milestone changelog and migration notes.

## 3. Architecture and subsystem boundaries

```text
Ring 3 / USER SPACE
  Native apps | Linux compatibility | later Windows compatibility
          ↓ native SDK, libc/POSIX layer, GUI toolkit
  Desktop shell | compositor | terminal | file manager | settings
  init/service supervisor | login/session | network/audio/package services
          ↓ versioned syscall ABI / handles / IPC / shared memory
===================== hardware privilege boundary =====================
Ring 0 / KERNEL SPACE
  process/thread | scheduler | virtual/physical memory | security
  syscall entry | IPC | VFS | device registry | block/packet transport
  x86_64 HAL | interrupts | timers | SMP | PCI | essential drivers
          ↓ MMIO / PIO / DMA with checked mappings and ownership
  CPU | RAM | ACPI | storage | input | network | graphics
UEFI → Limine → kernel → initramfs → init → services → login/desktop
```

Respect subsystem ownership while keeping the kernel monolithic. Higher layers depend on lower layers through documented traits or interfaces. Avoid dependency cycles and cross-subsystem access to private mutable state. Document ownership, lock ordering, and error types. Drivers may be linked statically at first. Dynamic kernel modules are optional and require a separate security design. Keep the compositor, GUI, image decoders, authentication, package manager, and complex protocols in Ring 3 unless a specific exception is justified.

### 3.1. Suggested workspace layout

```text
B-nix-OS/
  AGENTS.md             # standing instructions and specification link
  Cargo.toml Cargo.lock rust-toolchain.toml .cargo/config.toml
  README.md .gitignore THIRD_PARTY_NOTICES.md
  kernel/src/{arch/x86_64,boot,memory,sync,interrupts,time,scheduler,process,syscall,ipc,security,drivers,fs,net}/
  crates/{bnix-abi,bnix-runtime,bnix-sdk,bnix-gui,bnix-elf,bnix-fs-format}/
  userspace/{init,auth,compositor,desktop,services}/
  apps/{terminal,shell,file-manager,calculator,text-editor,settings,task-monitor,browser,store,ai-assistant,dev-tools}/
  compat/{posix,linux,windows}/
  assets/{icons,fonts,wallpapers,locales}/
  boot/                 # Limine configuration and pinned dependency metadata
  xtask/                # host-side build, image, run, and test automation
  tests/{host,qemu,integration,fixtures}/
  tools/                # tools that do not belong in xtask
  docs/{SPEC.md,ARCHITECTURE.md,ROADMAP.md,STATUS.md,LEGACY_AUDIT.md,ABI.md,SECURITY.md,TESTING.md,PERFORMANCE.md,DESIGN_SYSTEM.md,HARDWARE.md,DECISIONS.md,DEPENDENCIES.md,RELEASE.md}
  .github/workflows/ci.yml
  target/ dist/         # ignored generated output
```

Create packages when a milestone needs them. `bnix-abi` owns minimal fixed-width `repr(C)` types, ABI versions, syscall IDs, flags, and error codes independently of the kernel and GUI. `bnix-runtime` owns startup, syscall wrappers, panic policy, and the allocator interface. Give userspace a native Rust target and runtime independent of host Linux libc. Stabilize `bnix-sdk` APIs by contract tests. Use `xtask` as the common host tooling interface.

### 3.2. Technology stack and initial ADRs

- Pin a verified stable Rust toolchain. Use `#![no_std]`, `#![no_main]` when needed, `core`, and `alloc` after heap initialization. Document the version and reason for any required nightly use. Use `x86_64-unknown-none` for the kernel. Choose and justify a separate userspace ABI and target. A Rust `std` port is separate work.
- Pin a specific Limine release and compatible protocol. Use UEFI/OVMF and GPT with a FAT32 ESP for disk images. Start with the existing bootloader and use the syntax for its pinned release.
- Use `qemu-system-x86_64` with q35 and OVMF. TCG is the reproducible CI mode. KVM is optional. Use GDB, COM1 serial logs, QMP for automated interaction, and bounded test timeouts.
- Use a Cargo workspace, `xtask`, rustfmt, Clippy, a lockfile, and CI. Document minimum Linux or WSL2 host dependencies. Native Windows tooling is optional after verification.
- Use ELF64 executables and a VFS independent of any disk format. Use a read-only initramfs for early boot. Choose the first persistent filesystem in an ADR, with a permissively licensed implementation or a documented simple native format with crash consistency. Use FAT32 for the ESP. Treat ext4 and other filesystem support as separate work and verify any write support before claiming it.
- Start with a boot framebuffer and a software compositor supporting dynamic resolution, stride, and pixel format. GPU acceleration is a separate subsystem.
- Evaluate dependencies such as `x86_64`, spinlocks, ELF parsers, VirtIO, cryptography, and networking by license, freestanding support, maintenance, size, auditability, and tests. Verify actual integration.

## 4. System subsystem requirements

### 4.1. Boot, HAL, and diagnostics

- Obtain the memory map, framebuffer descriptors, ACPI RSDP, kernel and module bounds, and HHDM or equivalent from the boot protocol. Validate mandatory responses, alignment, bounds, canonical addresses, and overflow before using boot data.
- Detect CPUID features, long mode, NX, APIC, supported SSE and XSAVE capabilities, and physical and virtual address widths. Gate AVX and AVX2 on features. Document the baseline CPU.
- Set up a 64-bit GDT with kernel and user descriptors, a TSS per CPU, IST stacks for double fault and other critical exceptions, and an IDT for exceptions and IRQs. Provide a distinct syscall entry. Enable IRQs after handlers and controllers are ready.
- Provide a pre-heap serial logger, structured levels and boot milestones, and panic diagnostics with reason, build ID, fault address, and register context where possible. Bound output and avoid re-acquiring locks. Support headless boot. Confine the debug shell or monitor to defined debug profiles.
- Discover ACPI tables with length and checksum validation, then MADT, local APIC, I/O APIC, and timer abstractions. Mask or disable the legacy PIC as needed. Use TSC, HPET, or APIC timers according to availability. Separate the monotonic clock from wall time.

### 4.2. Memory

- Accept only usable physical ranges. Reserve the kernel, boot structures, modules, firmware/MMIO, and allocator metadata. Retain bootloader memory while in use. Check frame alignment, ranges, exhaustion, and frees. Choose and test a buddy or bitmap design in an ADR.
- Implement four-level paging, a higher-half kernel, a direct map limited to authorized ranges, supervisor/user, read/write, and NX permissions, a null guard, and W^X. Prevent user access to physical RAM except for explicitly authorized mappings. Enable CR0.WP. Enable SMEP and SMAP where supported after user-access primitives are ready.
- Implement a kernel heap for `Layout`, alignment, coalescing or size classes, OOM, synchronization, and accounting. Keep frame and heap allocation separate. Debug poisoning and canaries are optional.
- Provide per-process address spaces, map/unmap/protect, guarded user stacks, virtual regions, cleanup, and TLB invalidation and shootdown for SMP. Synchronize updates to address spaces active on other CPUs. Lazy mapping, COW, and swap follow basic correctness.
- Terminate the appropriate process on a userspace memory fault. Diagnose kernel faults. Test exhaustion, arithmetic wrap, large mappings, double frees, and invalid frees.

### 4.3. Processes, threads, SMP, and scheduling

- Implement real PID/TID, task lifecycle (ready, running, blocked, zombie, exited), parents and reaping, exit status, resource ownership, per-process FD or handle tables, and credentials. Start `init` as the first userspace process and supervisor. Give each CPU an idle thread.
- Begin with correct preemptive round-robin on one CPU, wait queues, and timers. Add SMP, per-CPU state, affinity and load balancing, and priorities with fairness and starvation prevention.
- Preserve all required registers, flags, FS/GS/TLS, address spaces, kernel stacks, and FPU/SIMD state. Keep SIMD out of kernel and IRQ execution until a preservation policy exists. Ensure correct stack alignment, context switching, and interrupt nesting.
- Bring up APs using the agreed boot protocol. Implement CPU topology, atomics, IRQ-safe locks, lock hierarchy, and per-CPU structures. Release spinlocks before blocking I/O or sleeping. Measure actual work across multiple CPUs.
- Validate native ELF64 class, byte order, machine, header tables, PT_LOAD offsets, sizes and alignment, overflow, bounds, canonical user addresses, permissions, entry within an executable segment, zeroed BSS, and stack/argv/env. Handle overlapping segments according to the ABI and unwind allocations on failure. Start with static executables, then add PIE, ASLR, and a dynamic linker.

### 4.4. Syscall ABI and IPC

- Document syscall ABI versions, registers, clobbers, stack alignment, results and errors, and handle semantics. `SYSCALL` with `IRETQ` return is a starting point. Consider `SYSRET` after validating canonical RIP/RSP and flags. Use a kernel-owned stack and control GS, `swapgs`, IF, DF, and nesting.
- Validate user pointers, lengths, flags, handles, and permissions on every transition. Check overflow and the entire range. Handle page faults and TOCTOU without unchecked dereferences. Prevent access to arbitrary kernel or MMIO addresses through user pointers.
- The initial syscall catalog includes exit, yield, sleep, monotonic time, spawn, wait, thread ID/PID, map/unmap/protect, open/read/write/close/seek/stat, directory operations, pipe, wait/poll, IPC send/receive, and shared memory. Implement in priority order and track actual support.
- IPC requires bounded queues, wakeups, timeouts, peer credentials, transfer of handles with restricted rights, and shared-memory lifecycle. Compositor and service communication uses these interfaces instead of direct access to client address spaces. Keep the native ABI distinct from Linux compatibility.

### 4.5. Drivers and hardware

- Implement a device registry, bus enumeration, device identity, resource claiming, lifecycle, IRQ routing, and errors. Use typed block, input, network, and display interfaces. Validate MMIO mappings before volatile access. Give DMA buffers explicit physical mappings, alignment, ownership, and fences. Document DMA exposure before adding IOMMU support.
- In QEMU, start with serial, timers/APIC, temporary PS/2 fallback, PCI/PCIe enumeration, VirtIO block and network with an explicit transport and negotiated features, and the framebuffer. Follow with VirtIO input and GPU. Provide timeouts, resets, error propagation, and buffer limits. Bound polling.
- For physical machines, prioritize AHCI/NVMe, USB xHCI, USB HID, USB mass storage, ACPI power, and selected Ethernet devices. Then qualify selected Wi-Fi and Bluetooth chipsets with legally distributable firmware. Wi-Fi needs its control plane, authentication, firmware, and a userspace manager. Bluetooth needs a stack, HCI, and specified profiles.
- Start audio with VirtIO sound or QEMU HDA after checking availability, then physical HDA and USB audio. Include streams, software mixing, volume, and playback and capture permissions. Add touch through HID digitizers or selected controllers, orientation, multi-touch, and hit testing.
- Start graphics with VirtIO-GPU 2D. Add 3D through a compatible backend and tested API. Physical GPU drivers need device-specific memory management, command submission, and synchronization. Track supported, experimental, unsupported, and untested hardware by PCI ID, firmware version, and test date.

### 4.6. Storage, VFS, and filesystems

- Validate LBA and sector sizes and bounds. Support asynchronous I/O completion, flushes and barriers, timeouts, and safe read-only/error modes. Track dirty cache state and define durability. Check GPT bounds, CRC, and partition overlap. Use FAT32 for the ESP and a separate root mount.
- Define VFS vnode/inode interfaces, mount namespaces where needed, hierarchical paths, `.`, `..`, root confinement, flags, handles, seek/stat/rename/unlink/mkdir/readdir, per-process working directories, and FDs. Bound symlink traversal. Define UTF-8 and filename limits, ownership, mode bits, and timestamps.
- Start with a read-only initramfs. The persistent filesystem needs a versioned on-disk format, checked metadata, allocation accounting, and reclamation. A native format needs a host image builder, checker, and recovery procedure. On an unknown or damaged disk, report an error or mount read-only. Keep legacy disks read-only in v2 and plan migration tooling separately.
- Decide transactional metadata updates, journaling, or copy-on-write in an ADR. Define commit and flush order and test interrupted writes. Verify journaling and atomic durability claims through fault injection.
- Add disk encryption after validating the storage stack. Use reviewed algorithms, libraries, and designs. For example, assess integrity separately from AES-XTS sector confidentiality or use an established format. Define passphrase KDF, key lifecycle, recovery, and secure-erase limits. Test wrong passwords, reboot, metadata corruption, and recovery.

### 4.7. Security and system services

- Threat model untrusted native applications, malformed files, hostile networks, local users, dependency supply chains, and physical access within stated assumptions. Treat Secure Boot, TPM, and full disk encryption as separate capabilities.
- Implement real users and groups, UID/GID, credentials, file and device permissions, service accounts, least privilege, and capability-like handles. Run authentication in userspace. Require first-boot account setup, a vetted Argon2id or equivalent KDF, salt, tuned cost, CSPRNG, entropy readiness, and rate limiting. Put test credentials in test-only images.
- Harden with NX, W^X, user isolation, guard pages, supported SMEP/SMAP when user-access helpers are ready, ASLR after loader support, checked parsing, and stack protection where available. Exclude hidden root accounts, default remote shells, and unrestricted debug syscalls from release builds.
- Minimize `unsafe` and localize it to HAL, memory, and device boundaries. Document each block with `SAFETY:` and its lifetime, alignment, aliasing, interrupt, and concurrency invariants. Avoid `static mut`, unjustified `unsafe impl Send/Sync`, and blanket warning suppression. Review unsafe boundary changes.
- `init` or its supervisor must manage dependency-aware startup, restart backoff, logs, shutdown, and health checks. Run authentication, sessions, compositor, network, audio, updates, and packages in separate processes. Recover from a userspace service failure without rebooting the kernel.
- Use reviewed cryptography for TLS, package signatures, and encryption. Verify firmware and security data licenses. Missing cryptography blocks its dependent capability.

### 4.8. Networking

- Start with VirtIO-net, Ethernet/ARP, IPv4, ICMP, UDP/TCP, DHCP, DNS, sockets, and loopback. Add IPv6 after the basic stack works. Separate kernel driver and transport concerns from userspace configuration in an ADR.
- A reviewed Rust stack may be adapted after evaluating TCP states, checksums, fragmentation, timeouts, buffers, and concurrency. Bound queues, implement backpressure, handle malformed packets, and add firewall policy progressively.
- Use vetted TLS with certificate validation, entropy, a reliable clock, and CA trust. Use local test servers for automated tests. Limit userspace network access through permissions and keep inbound services disabled by default.

## 5. B-nix Desktop, UX, and GUI SDK

Create an original minimalist desktop inspired by macOS conventions such as uncluttered panels, a dock, coherent window management, and search. Use B-nix branding, original icons and wallpaper, and legally licensed fonts covering Ukrainian glyphs. Do not use Apple's logo, system icons, wallpapers, SF fonts, or other proprietary assets without rights. Verify provenance before reusing existing assets.

### 5.1. Proposed design defaults

- The top bar contains branding, the active application and menu, clock, network, audio, and power. The dock contains pinned and active applications with indicators. Support fullscreen, auto-hide, and keyboard navigation. Use original symbols and placement.
- Use moderately rounded windows, clear close, minimize, and maximize actions, drag/resize/snap, correct ordering and focus, and modal dialogs. Add a task switcher, overview, and workspaces later.
- Start with semantic tokens for dark, light, and system themes, contrast, reduced motion, and scaling at 100, 125, 150, and 200 percent where feasible. Start with an 8 px spacing grid, typography hierarchy, component states, focus rings, and readable dialogs.
- Ship Ukrainian and English in the first graphical release. Use UTF-8 resource catalogs, locale-aware formats, UA and US keyboard layouts, fallback fonts, and truncation checks. Separate strings from UI code. Support keyboard-only access, high contrast, and accessible names. Plan screen-reader infrastructure.
- Settings covers display, appearance, input/language, audio, networking, storage, accounts, privacy, time, updates, and About. Report real system data and mark unavailable hardware features.

### 5.2. Implementation

- Run a Ring 3 compositor with versioned surface IPC, shared-memory ownership, stride and size validation, damage rectangles, clipping, alpha blending, frame scheduling, and disconnect cleanup. Restrict display and input interfaces to the authorized compositor. Build the GUI toolkit separately with controls, layout, and events.
- Use dynamic width, height, pitch, and pixel format with checked arithmetic and sizes. Avoid fixed-resolution buffers. Use dirty redraw, bounded glyph and image caches and event queues, frame pacing, and no unnecessary full-screen redraw while idle. Keep malformed image and font data outside the kernel.
- Route input through pointer and keyboard focus, capture, dragging, scrolling, modifiers, event queues, and clipboard permissions. Add touch later. Keep login input inaccessible to background applications.
- Run the terminal and shell, file manager, calculator, text editor, settings, and task monitor as separate userspace processes. Provide a distinct login/lock screen and auth service. On compositor failure, the supervisor restores the session or returns to login.

## 6. Approved feature catalog

| Feature | Minimum genuine implementation | Milestone |
|---|---|---|
| Terminal | Terminal and shell, pipes, redirection, exit status, CLI apps, PTY later | M3–M5 |
| File manager | Real directories, copy/move/rename/delete, errors, sizes, permissions | M5 |
| Settings | Persistent settings, live apply, real system state | M5+ |
| Multitasking | Ring 3 processes, preemption, threads, SMP, lifecycle | M3–M4 |
| Web browser | HTTP(S) client, then vetted web engine port with cookies, HTML/CSS/JS, and sandbox | M6–M11 |
| App store | Signed repository and catalog, search, install/update/remove, dependencies | M7 |
| Automatic updates | Signed manifests, atomic activation, rollback, power-loss recovery | M7 |
| OS installer | Disk selection, GPT/ESP/root, explicit confirmation, first-run setup | M8 |
| Games | Native game with rendering, input, and audio, then 3D, ports and compatibility | M9–M11 |
| GPU acceleration | VirtIO GPU, tested 3D backend, then selected physical GPUs | M9 |
| Wi-Fi and Bluetooth | Selected hardware, firmware, secure pairing and credentials, UI | M8–M9 |
| Audio and multimedia | Playback and mixer, device selection, licensed codecs, capture permissions | M9 |
| AI assistant | Native application or service, optional network API or local inference, consent | M10 |
| Developer tools | Editor, terminal, host cross-build tools, then native compiler port | M10 |
| Ukrainian and English | Resource catalogs, layouts, fonts, locale formats | M5 |
| Light and dark themes | Design tokens, dynamic switching, persistent settings | M5 |
| Disk encryption | Validated volume encryption, passphrase and recovery, installer integration | M8+ |
| Touch screens | HID touch input, gestures and events, GUI support, hardware tests | M9 |

Expose working features and label unavailable features clearly. The early MVP can omit later milestones.

### 6.1. Packages, store, and updates

Use a versioned native package manifest with architecture, dependencies, file hashes, and installation rights. Sign repository metadata and packages or authenticate their hashes, pin trust roots, and define expiration and rollback policy. By default, prohibit arbitrary privileged post-install scripts. Check path traversal, symlinks, ownership, size, and decompression bounds. Implement transactional installation, removal, and upgrades with rollback and interruption recovery. The store reads real state from the package service. Use a separate trusted update channel with bootable recovery or an A/B design selected in an ADR. Keep signing secrets out of Git and test keys out of releases.

### 6.2. Installer and physical PCs

Start with disposable VM disks. Show disk identity, size, and partition layout before explicit destructive confirmation. Never select a host device such as `/dev/sdX` automatically. Implement live boot, GPT, ESP, root volume, copy and verification, boot entry, account setup, locale and time zone, and reboot without installation media. Preserve other disks and partitions. Treat dual boot as later work with backup and dedicated tests. Provide USB boot media, hardware notes, recovery mode, and documented limitations. Require explicit approval and checks for physical hardware runs.

### 6.3. AI and developer tools

The AI assistant runs as an unprivileged userspace application. Provide a chat UI and provider adapter, with an optional local backend once runtime or GPU support exists. Store keys in a protected user store and keep them out of code, logs, and images. Require permission before sending files, commands, or clipboard contents. Show which data leaves the system. Confirm dangerous tool actions. Describe offline mode separately from local inference and avoid promising a first-party model at launch.

Developer tools include a syntax-aware editor, terminal, real process execution and file management, SDK documentation, and a native Rust sample. Start with a host cross-build path. On-device Rust and Cargo require a separate `std` port, filesystem, process and socket support, and a linker and toolchain. Verify capabilities before describing an editor as an IDE.

## 7. Linux and Windows compatibility

Compatibility is long-term research. ELF64 alone does not provide Linux execution semantics, and Wine or Proton need supported kernel and userspace interfaces.

- C0 delivers native B-nix ABI, static Rust applications, and the SDK. C1 delivers source portability through a documented POSIX subset, licensed libc/runtime integration, and ports of simple CLI tools.
- C2 delivers Linux x86-64 binaries through a separate personality with syscall mapping, process, memory and signal semantics, procfs/devfs, sockets, futex, TLS, threads, ELF interpreter and dynamic loader, and glibc/musl interaction. Start with concrete static binaries, then dynamic ones. Implement independently of Linux kernel code.
- C3 delivers Linux GUI ports using a toolkit/display bridge, Wayland compatibility or an adapter selected in an ADR, fonts, audio, graphics, and dependencies. Start with network/TLS and a real web client, then port an engine with standards, sandboxing, security updates, and tests.
- C4 evaluates Windows user-mode compatibility with PE loading and Win32 APIs through a legally ported layer such as Wine. Account for POSIX, loader, graphics, and audio dependencies. Do not copy proprietary internals. Track individual applications. Windows kernel drivers, DRM, kernel anti-cheat, and Microsoft Store support are outside the initial commitment. Direct3D/Vulkan translation depends on a working graphics stack.

Maintain `docs/COMPATIBILITY.md` with application names and versions, native/port/Linux/Windows category, exact commands, PASS/PARTIAL/FAIL/NOT TESTED, and issues. Evaluate isolated VMs as a distinct compatibility option.

## 8. Licensing and provenance

Study Redox and Linux through engineering ideas, documentation, standards, and trade-offs. Implement B-nix independently. Preserve copyright and license notices, record research sources and reuse boundaries in ADRs, and avoid unsupported claims of formal clean-room certification.

Verify licenses per component and asset. The Redox root project uses MIT, while subprojects may differ. The Linux kernel generally uses GPLv2 with a syscall exception and per-file SPDX terms. Integrating GPL kernel code requires a separate owner decision and review. The syscall exception does not authorize copying kernel code. When reuse is approved, honor license, notice, attribution, and source-distribution obligations.

The owner has yet to approve a license for B-nix itself. Keep `docs/LICENSING.md` current and make no unsupported open-source license claim. Third-party obligations apply regardless. Maintain `THIRD_PARTY_NOTICES.md`, a dependency inventory with version, source, license, and rationale, and asset provenance. Check transitive dependencies, lockfiles, pinned hashes, and advisories. Include required notices and licenses in release packaging.

Official reference sources include the [Rust bare-metal target](https://doc.rust-lang.org/rustc/platform-support/x86_64-unknown-none.html), [Limine](https://github.com/Limine-Bootloader/Limine), its [protocol](https://github.com/Limine-Bootloader/limine-protocol), [Redox](https://github.com/redox-os/redox) and its [license](https://github.com/redox-os/redox/blob/master/LICENSE), [Linux](https://github.com/torvalds/linux) and its [licensing rules](https://docs.kernel.org/process/license-rules.html), Intel SDM, AMD64 manuals, UEFI and ACPI specifications, OASIS VirtIO, System V AMD64 ABI, ELF gABI, and relevant TCP/IP, TLS, and DNS RFCs.

## 9. Milestone order and acceptance criteria

For each milestone, check prerequisites, implement a small working slice, add tests, run a local build or CI equivalent, and record observed results in `docs/STATUS.md`. Use PLANNED, IN PROGRESS, BLOCKED, and VERIFIED. Require evidence for VERIFIED. Track VM and physical results separately and avoid commitments to delivery dates on the owner's behalf.

### M0 — Baseline, Git, and reproducible tooling

**Work.** Audit legacy, preserve safety refs, prepare a clean migration workspace, pin the toolchain and bootloader, inventory dependencies and licenses, and add docs, a CI skeleton, xtask, and ignore rules. Attempt a clean legacy build without tracked binaries in a disposable directory. Boot legacy where QEMU is available and record serial or video observations and defects. Legacy bugs do not block v2 implementation.

**Acceptance.** The old SHA remains accessible, user files are intact, documented commands reproduce setup, legacy defects are recorded, tool versions are pinned, and v2 builds independently of legacy binaries. If legacy boot fails to reproduce, record the command, stderr, and reason.

### M1 — Rust x86-64 UEFI boot and stable exceptions

**Work.** Provide a new ELF64 kernel, Limine protocol integration, GPT/FAT32 or a bootable ISO, serial output, CPUID, GDT/TSS, IDT, panic diagnostics, basic time and interrupt control, and boot metadata validation. Add a minimal boot framebuffer display after serial boot is stable. Support headless operation.

**Acceptance.** Build from clean inputs. Confirm ELF64 x86-64 using `readelf` and boot the actual new artifact through OVMF. Emit `BNIX_BOOT_OK` after real checks. In test profiles, controlled invalid opcode, divide error, and double fault produce defined diagnostics and a verifiable QEMU exit or timeout. Pass at least ten consecutive boots. Verify serial-only boot without a framebuffer. This stage delivers the kernel bootstrap.

### M2 — Physical and virtual memory and kernel heap

**Work.** Implement a usable map and reservations, physical frame allocator, heap, page map/unmap/protect, NX/W^X, stack guards, out-of-memory handling, and fault diagnostics. Define the user and kernel virtual address layout.

**Acceptance.** Test randomized allocation and free, alignment, boundary conditions, duplicate and reserved frame rejection, and exhaustion. Run 10,000 allocation/free cycles without unrecovered frame leaks in a controlled workload. Test page mapping, unmapping, and permissions. Document kernel section permissions. Run QEMU with 256 MiB, 1 GiB, and 6 GiB RAM. The 6 GiB case may use a separate CI profile with sufficient host memory. Allocate real physical frames above 4 GiB in the large profile. Document the tested minimum for low-memory profiles.

### M3 — Isolated userspace, native ELF64, and single-core scheduler

**Work.** Implement Ring 3 transition, kernel stacks, basic syscalls, checked user memory, task lifecycle, ELF64 loading, initramfs, first userspace init, wait queues, a native CLI, and basic IPC.

**Acceptance.** Run at least 16 simultaneous independent processes in the declared VM. Demonstrate preemption of CPU-bound tasks. Verify that userspace cannot read or write kernel memory, issue privileged instructions, or execute NX pages. Controlled process faults return status and leave other apps running. Test malformed ELF, pointers and lengths, and 1000 spawn/exit cycles with stable post-cleanup resource accounting. Execute `init` and the shell in Ring 3. Test blocking input, timer wakeup, syscall nesting, and FPU state separately.

### M4 — SMP, synchronization, PCI/VirtIO, VFS, and persistence

**Work.** Implement AP startup, per-CPU stacks and TSS, scheduler synchronization, FPU/TLS state, TLB shootdown, device registry, PCI, VirtIO-blk, GPT, VFS, a persistent filesystem, permissions, and minimal service supervision. Preserve single-core operation.

**Acceptance.** Exercise QEMU with 1, 2, and 4 vCPUs separately, and optionally 8. Show tasks genuinely executing across CPUs. Test SMP stress, IRQ contention, blocking wakeups, allocator and IPC concurrency, and FPU values across switches. In a sufficiently large test image, verify a 32 MiB file and at least 1000 files and directories, including checksums, seek/rename/unlink, reboot persistence, per-process FD isolation, denied access, full disk, short writes, invalid metadata, absent devices, timeouts, and error paths. Simulate power loss at defined commit points and claim only verified guarantees. Require core correctness before expanding the GUI.

### M5 — Native graphical desktop and first desktop alpha

The [owner-approved M5 desktop specification](M5_DESKTOP_SPEC.md) adds design decisions and acceptance tests to this milestone. The [multi-agent execution plan](coordination/EXECUTION_PLAN.md) assigns implementation ownership and preserves the milestone order.

**Work.** Provide a Ring 3 compositor, GUI IPC and toolkit, shell, dock and panel, login and authentication, terminal, file manager, calculator, text editor, settings, task monitor, locales, themes, and persistent preferences. Use software rendering as the baseline.

**Acceptance.** Boot to login or desktop and create the first user without a default password. Launch windows in independent processes. Exercise move/resize/focus/close, keyboard, mouse, scrolling, app launch and termination, file read/write, settings persistence after reboot, both language packs and both themes. Test 1280×720, 1920×1080, odd stride and pixel format fixtures, and headless fallback. Reject invalid surfaces and images without a kernel crash. Keep the desktop running after an app crash and demonstrate documented compositor recovery. Use QMP input and screenshots alongside functional assertions. Task Monitor and Settings show real data.

### M6 — Networking and secure web access

**Work.** Implement VirtIO-net, Ethernet, IPv4, DHCP, DNS, TCP/UDP sockets, network management, CA trust, TLS, permissions, a CLI HTTP(S) client, and a basic web client. Port a browser engine after its dependencies work.

**Acceptance.** Test reproducible local TCP/UDP echo, DNS/DHCP, disconnect/reconnect, packet loss and timeouts, and concurrent sockets. Accept valid TLS certificates and reject invalid, untrusted, and expired certificates. Document inbound ports. Download real data from a test server using a curl-like client and verify its hash. Process malformed packets without hanging. Claim browser engine capabilities only after verifying HTML/CSS/JS support.

### M7 — Packages, store, and updates

**Work.** Provide native package metadata, signing and verification, dependency resolution, a package service and store, update channels, atomic activation and rollback, and a recovery image.

**Acceptance.** Install, launch, update, and remove a genuine native app from a locally signed repository. Reject tampered, unsigned, and wrong-architecture packages. Test dependency conflicts, downgrade policy, path traversal, full disks, and interrupted updates. After simulated power loss, recover the old or new valid state. Demonstrate boot failure recovery and rollback. Keep private signing keys out of the repository and show accurate install/update state in the store.

### M8 — Installer, selected physical hardware, and encryption

**Work.** Provide a UEFI live installer, GPT/ESP/root volumes, USB xHCI and HID, AHCI/NVMe, ACPI power, and selected Ethernet and Wi-Fi. Integrate encryption after storage guarantees. Qualify the installer in QEMU before physical hardware.

**Acceptance.** Install to a blank VM disk, reboot without ISO, log in, and verify persistence. Before confirmation, cancellation preserves the target. Protect the wrong disk and document recovery and reinstallation. Qualify physical PCs with manual evidence that names the model, CPU, storage, input, firmware, and issues. For encryption, reject incorrect credentials, unlock with valid credentials, survive reboot, and verify that tested encrypted data regions contain no plaintext user data. Explain recovery and limitations. Verify encryption and Wi-Fi functionality behind the UI.

### M9 — Graphics acceleration, multimedia, wireless, touch, and games

**Work.** Provide supported VirtIO-GPU 2D and 3D paths, a graphics API, audio mixer and driver, codecs, Wi-Fi/Bluetooth, touch, and a simple native game. Qualify physical GPUs through device-specific milestones.

**Acceptance.** Verify negotiated GPU features and actual command execution or accelerated backend, then benchmark against software rendering under identical conditions. Test tone and file playback, volume and device switching, and rejection of unauthorized capture. Verify Wi-Fi association, IP, and secure connection on a named chipset, Bluetooth pairing and the supported profile, and touch on a named device or documented VM input. The game must have a real render and input loop and sound. Claim hardware 3D only with evidence of acceleration.

### M10 — Developer platform and AI assistant

**Work.** Provide SDK documentation, a host cross-build toolchain, native editor and terminal integration, and local sample projects. Run the AI assistant as an isolated application with opt-in network access or a tested local inference backend. Research native Rust `std` and toolchain support.

**Acceptance.** A third-party developer can build a documented sample on a clean host, install and launch it, and access errors and debugging. The assistant responds through the configured backend, keeps secrets out of logs, requires explicit opt-in for network mode, and honors denied file or command access. Report a clear error when no backend is configured. Track the native compiler separately from the cross-development SDK.

### M11 — Compatibility and ecosystem expansion

**Work.** Develop the POSIX subset, Linux ABI, dynamic loader, library, toolkit, and browser ports, Win32 feasibility, and advanced graphics and audio. Follow C0–C4 incrementally.

**Acceptance.** Maintain a compatibility matrix with exact binary versions and automated smoke and contract tests. Start with static Linux hello, process, file, and socket programs. Require prerequisites for dynamic and graphical programs. Run a Windows sample through a genuine compatibility layer. Validate browser rendering, JS, TLS, and sandboxing against available upstream suites. Track games and anti-cheat per title. Verify hardware and complete a security audit before daily-driver claims.

## 10. Testing, CI, and reproducibility

### 10.1. xtask command contract

Implement these interfaces as milestones require them. Document actual syntax and dependencies. An unavailable command must fail explicitly.

```bash
cargo xtask doctor                        # toolchain, QEMU, OVMF, dependencies
cargo xtask build                         # kernel and available userspace
cargo xtask image                         # deterministic inputs to bootable image
cargo xtask run --memory 1024 --cpus 2      # isolated VM with disposable test storage
cargo xtask test                          # host and supported VM integration suites
cargo xtask test --suite boot
cargo xtask test --suite security
cargo xtask debug                         # debug-only GDB stub and symbols
cargo xtask bench                         # repeatable workload and measurements
cargo xtask clean                         # generated output only
```

Document packages, tool versions, caches, image tools, and supported host OSes. Pin versions and checksums for downloads and inspect remote scripts before execution. Prefer local test fixtures over external network dependencies. Preserve user-created disk images unless explicitly authorized otherwise.

### 10.2. Test pyramid

- Host tests cover Rust algorithms, ranges and overflow, allocator models, ELF/GPT/FS/IPC/package parsers, layout, locales, and crypto integration. Keep host and kernel targets and features separate so `std` stays out of the kernel build.
- VM tests exercise actual boot, privileged operations, interrupts, page faults, syscalls, scheduling and SMP, storage, devices, GUI, networking, and updates. Use serial IDs and explicit PASS/FAIL, bounded timeouts, and verified exit status. Limit `isa-debug-exit` to test profiles. Detect reboots, triple faults, and hangs. Verify actual in-guest markers.
- Negative and security tests cover invalid user pointers, length overflow, bad handles, malformed ELF, out-of-bounds LBA, corrupted inode or GPT, untrusted packages, unauthorized device or file access, malformed network packets and GUI input, and deliberate isolated VM faults.
- Stress and fuzz testing uses logged deterministic seeds, property tests, host parser fuzzing, VM allocator, process, network, storage and SMP workloads, concurrent app starts and exits, and injected faults and recovery. Miri can supplement pure Rust tests where supported.
- GUI testing uses QMP input, functional assertions, screenshot regressions, resolution, stride, font, and locale fixtures, resize/focus, themes, keyboard-only workflows, and application failure recovery. Verify actual file contents and settings.
- Physical testing records a per-device checklist, boot media, exact hardware and firmware, and logs. Use manual testing unless laboratory automation is explicitly available. Keep physical claims separate from QEMU evidence.

### 10.3. GitHub Actions

1. Check out the exact commit with pinned tools and dependencies. Run `cargo fmt --all -- --check`, targeted Clippy with warnings denied and without blanket allowances, and host unit and property tests.
2. Build freestanding kernel and userspace for their exact targets, inspect ELF architecture and sections, check linking, and create a fresh image without tracked build output.
3. Run bounded QEMU/OVMF headless smoke tests with one and two vCPUs. Add four-vCPU SMP, low and high RAM, and stress profiles as runners permit. Record skips. Use TCG for reproducible results and KVM optionally.
4. Add negative and security tests for implemented features, dependency and license checks, and artifact inventories with versions, SHAs, and checksums. Preserve failure logs. Pin third-party actions to trusted immutable refs where feasible and minimize workflow permissions.
5. Retain serial logs, test reports, kernel ELF with debug symbols where appropriate, bootable images, and checksums. Release images require explicit approval. Keep CI claims within tested environments and security assumptions.

Emit success markers only after the operation succeeds. Preserve test assertions when fixing defects. Treat existing failures as blockers unless they are genuinely unrelated and explicitly documented. Document prerequisites, commands, expected outcomes, and failure reproduction in `docs/TESTING.md`.

## 11. Performance engineering and budgets

Language choice alone does not establish performance. Treat these values as proposed engineering targets and establish baselines after M1 and M5. Revise targets through measured ADRs. Prioritize correctness. Benchmark pinned release profiles with comparable QEMU machine, host, acceleration mode, firmware, storage and cache policy, resolution, and workload. Report cold and warm results separately, with at least ten time samples, median, and p95. Separate TCG, KVM, and physical results.

| Metric | Initial goal or method |
|---|---|
| M1 kernel boot | Median at most 2 s from kernel entry to boot-ready, excluding UEFI. Report total boot separately. |
| M5 desktop | Median at most 10 s from kernel entry to login readiness on the declared reference VM. |
| Idle RAM | M5 target at most 256 MiB on a 1 GiB VM, excluding documented reclaimable caches and unavailable firmware memory. Report kernel/userspace/cache breakdown. |
| Idle CPU | Avoid continuous polling and aim for at most 5% of one vCPU in a quiet 60 s reference test. Measure real CPU work. |
| Rendering | Target 60 FPS at 1080p for simple interactions where the reference backend permits. Report median/p95 frame times and missed frames. Avoid unnecessary full redraws. |
| Input latency | Target p95 at most 50 ms from VM input event to displayed response on the stated backend. |
| Process lifecycle | Run 1000 spawn/exit cycles without unexplained persistent resource growth after cleanup. |
| Memory | Exercise usable physical frames above 4 GiB, keep allocator state consistent, and bound OOM. |
| I/O | Measure sequential and random throughput and latency and verify flush semantics. Compare with the previous B-nix milestone under the same disk configuration. |
| Stability | Run a one-hour stress test before alpha and target a 24-hour soak before beta or daily-driver claims. Report all crashes and hangs. |

The proposed reference VM is q35, four vCPUs, 4 GiB RAM, VirtIO storage, 1920×1080, and OVMF. Record 1 vCPU with 256 MiB or 1 GiB and a separate 6 GiB memory profile. Require a TCG baseline where available and report KVM separately. Budget browser and AI workloads separately. Profile allocator pressure, lock contention, scheduler latency, page faults, IRQ load, renderer damage, and I/O queues. Prefer better algorithms and fewer copies. Tune LTO, codegen units, and stripping after measurement and retain debug symbols. Investigate comparable regressions over 10% and account for runner noise.

## 12. Definition of done, documentation, and release gates

- Implement and connect the real feature end to end. Record assumptions and unfinished work.
- Build from a clean checkout with pinned tools and the correct target. Pass formatting and lint. Test successful and erroneous cases, using VM tests where there is a hardware or kernel boundary.
- Review ownership, unsafe invariants, error handling, and resource release. Verify dependency and license metadata. Keep secrets and user data out of artifacts.
- Update `ARCHITECTURE.md`, `ABI.md`, `SECURITY.md`, `STATUS.md`, `ROADMAP.md`, `HARDWARE.md`, `PERFORMANCE.md`, and architecture decisions with the relevant diagrams, semantics, limits, measurements, and evidence.
- Pass previous regression suites. Record commit, commands, exit codes, test names, logs, failures, skips, and artifact hashes. Screenshots supplement visual assessment.
- Preserve files and authorization boundaries for Git and releases. Expose known limitations in README or release notes. Mark unavailable tests NOT RUN or BLOCKED and keep the gate open.

Use `2.0.0-dev` through kernel and userspace development. Propose `2.0.0-alpha.N` after verified M5. Beta follows M6 and M7 plus stability and security criteria. Stable or daily-driver designation requires installer and recovery, qualified hardware, security, update and data durability gates, and explicit owner approval. M9–M11 may extend beyond the first stable release. Treat the roadmap as a sequence of gates.

## 13. Codex session protocol and persistent project context

1. Read `AGENTS.md`, this specification, `STATUS.md`, current ADRs, and relevant source or tests. Inspect Git status and HEAD. Resume from repository evidence.
2. Identify the earliest unverified milestone and the smallest useful deliverable. Briefly explain intended changes, prerequisites, material risks, and acceptance checks. Ask the owner about consequential choices such as licensing, destructive operations, external credentials, or incompatible dependencies. Document routine technical choices and proceed.
3. Implement and connect the slice, run real commands, inspect results, fix failures, and rerun regressions. Separate debug, release, and test configurations.
4. Update status with evidence and remaining work. Keep `AGENTS.md` concise and include commands, source integrity, legacy preservation, licensing, and milestone gates. Keep full requirements in `docs/SPEC.md`. Document deviations in ADRs and obtain approval for major changes.
5. Report the milestone, base commit and branch, changed files, architecture decisions and deviations, executed commands and exit statuses, host and QEMU results and skips, artifact paths and hashes, security/unsafe/license review, blockers, the acceptance verdict, the next executable task, and actual Git changes and SHA.

Report only observed test, commit, push, merge, and release outcomes. State the working tree status and use repository evidence at the next session.

## 14. Initial session task (M0 → M1)

Read the complete specification before editing. Complete the earliest milestone before starting later ones.

- Check the repository, HEAD, and workspace. Preserve legacy safely and document tool or worktree limits. Audit current legacy source and reproduce clean build and boot when possible. Record observations and differences from the initial audit.
- Add `docs/SPEC.md`, concise standing instructions, status, roadmap, initial ADRs, third-party notices, and licensing notes. Add ignore rules, clean layout, and pinned tools. Preserve history and data. Leave original code licensing to the owner.
- Create a minimal Rust workspace with `kernel`, `xtask`, and necessary crates. Implement a freestanding x86-64 entry, panic and serial output, pinned Limine and protocol, and a real UEFI image. Document prerequisites and the doctor/build/image/run/test interface.
- Use QEMU/OVMF to verify ELF64, the kernel serial identity, and validated handoff responses. Implement and test GDT/TSS/IDT, exceptions, and interrupt initialization in small slices. Add bounded QEMU tests with genuine verdicts and CI for supported checks.
- If M0 or M1 cannot finish, leave a coherent verified slice, record the open gate, and specify the next command or task. Establish the independent kernel before desktop work. If tools are missing, use the available documentation, install non-destructively when authorized, and report the exact blocker.

## 15. Owner decisions still open

- Choose a license for original B-nix code. Third-party obligations apply independently. A public repository does not establish a project license.
- Select exact physical PC models and GPU or Wi-Fi chipsets for the initial support matrix. QEMU remains the first target.
- Choose a native disk filesystem, package signing and update design, AI provider or local model, browser engine, and Windows compatibility implementation after feasibility tests and ADRs. Credentials and external costs require owner approval.
- Finalize branding, colors, fonts, and dock or panel details within the approved original macOS-inspired direction. The initial tokens and layout are proposals.
- Validate the proposed numerical budgets using a declared reference host and measured baselines.

Keep later-stage decisions from blocking M0/M1. Preserve the owner's decision to build an independent modular monolithic Rust kernel.
