# B-nix OS v1 audit

The audited `main` commit is `e58de374a9f38bbf6c6c1bcb6809d12dd45279ba`, matching the specification. The initial workspace contained only an empty Git repository, with no remote or uncommitted files. The fetched baseline was preserved as `legacy/v1-x86` and `legacy-v1-baseline`. The separate stabilization branch pointed to `3cb87eafaaa2ffd82efa49e4426403d76eb0bb23`. It included exception, serial, memory, ATA, GUI, and CI changes and an alternative Buildroot/Linux project. Both commits remain in Git history. Rust development started from the default branch baseline.

The audit covered source and configuration, Multiboot and GRUB, linker scripts, GUI, drivers, memory, filesystem, and ELF loading. The following locations refer to the baseline commit. Tracked build output and duplicate assets were identified using `git ls-tree -lr`.

| ID | Observation in the baseline |
|---|---|
| L01 | `core/gdt.c:24` and `drivers/timer.c:33` define three GDT segments and Ring 0 task stacks/CS. There is no TSS. |
| L02 | `mm/vmm.c:15,50,70` defines 1024 identity PDEs of 4 MiB. Task directories copy all PDEs. |
| L03 | `core/kernel.c:185–189` uses a fixed 16 MiB heap at physical 16 MiB. The boot path omits `init_pmm`. |
| L04 | `mm/pmm.c:41–56` uses a 32-bit RAM size to calculate its bitmap and reserves only the initial range without consulting the GRUB map. |
| L05 | `core/idt.c:25–46` sets up the PIC and four gates. It enables IRQs before heap, I/O, and timer setup. |
| L06 | `grub.cfg:6–8` supplies three modules while `core/kernel.c:198–204` indexes up to six. The calculator and folder/file icons are absent from the handoff. |
| L07 | `fs/fs.c:8–16,232–262` caps files at 4 KiB with 128 inodes and 1024 blocks. Tracked `calc.bin` is 9752 bytes. `core/kernel.c:220` ignores the write result. |
| L08 | `fs/fs.c:20,27,103,183–209` uses a 28-byte filename buffer, unchecked copies, global descriptors, and root lookup. |
| L09 | `core/syscall.c:9–20` and `fs/shell.c:277–299` use raw pointers and sizes, blocking HLT, and line copies without destination capacity. |
| L10 | `include/timer.h:37` and `core/kernel.c:230–232` define four slots, three occupied at startup. |
| L11 | `drivers/timer.c:56–80,96–103` switches stack and CR3 without FPU/SIMD state and omits directory release. |
| L12 | `fs/shell.c:49–97` adds absolute `e_phoff` after reading the 52-byte ELF32 header. With `e_phoff=52`, it reads the table at byte 104. Lines 131–188 have additional overflow and cleanup gaps. |
| L13 | `gui/login.c:26–39` has a hardcoded demo account and non-cryptographic password hash. |
| L14 | `drivers/vbe.c:36–95` and `drivers/mouse.c:78` decode images and fonts in kernel context and assume 1280×720 buffers and cursor bounds. `gui/wm.c` contains window caching ideas. |
| L15 | `drivers/ata.c:20–26,30–82` polls without a deadline or an ATA error/timeout interface. |
| L16 | `build/`, `iso/`, `*.o`, `myos.bin`, `calc.bin`, `b-nix.iso`, and `c_drive.img` are tracked. This tree lacked CI and a project license. |

The stabilization branch adds serial output, explicit exceptions, six GRUB modules, and `make check`. Its C kernel still runs tasks in Ring 0. The baseline findings do not automatically apply to it. The Buildroot direction was inspected through its tree, ADR, configuration, and CI. The Buildroot image was not rebuilt.

## Reproduction

The host ran Ubuntu 24.04.4 on WSL2 with GCC 13, binutils 2.42, Xorriso 1.5.6, and QEMU 8.2.2 TCG. Tests used only the required source and legacy assets, with a fresh 10 MiB disposable disk each time. QEMU never attached the tracked disk image.

```bash
scratch=$(mktemp -d)
git archive legacy-v1-baseline Makefile linker.ld grub.cfg core drivers fs gui include mm assets apps/app.ld apps/calc.c apps/libc.c apps/libc.h | tar -x -C "$scratch"
cd "$scratch"
make
readelf -h myos.bin
truncate -s 10M scratch.img
{ sleep 8; printf 'screendump screen.ppm\n'; sleep 1; printf 'quit\n'; } |
  timeout 16s qemu-system-i386 -m 256M -accel tcg -cdrom b-nix.iso \
    -drive file=scratch.img,format=raw,if=ide -vga std -display none \
    -serial file:serial.log -monitor stdio -no-reboot -nic none
```

- **Baseline `main`.** `make` exited 0 and `readelf` identified ELF32/Intel 80386. The compiler reported misleading indentation, signedness, and a dangling `else`. The linker warned about missing `.note.GNU-stack`. The first headless run reached its 12 s timeout (124) with no COM1 output. A monitor run showed a 1280×720 login screen and exited 0 after `quit`. Authentication, application execution, and persistence were outside this smoke test.
- **Stabilization `3cb87ea`.** `make all check` exited 0, GRUB validated Multiboot, and QEMU showed a login screen and exited 0 after `quit`. Serial recorded the init sequence and `[BNIX] BNIX_BOOT_OK`.
- **Local evidence.** `target/legacy/` contains both build, serial, and monitor logs and PPM/PNG images. PPM SHA-256 was `3fad46aed460ccca96115eb8a40e633331552de1831272cc8368a477869345f5` for the baseline and `cf46900db705b6530ba5cd076e5e9109d3161d781994f0397a673324727bc65a` for stabilization. The v2 image excludes legacy assets. The fonts and artwork still require a provenance review before reuse.
