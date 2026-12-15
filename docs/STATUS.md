# B-nix OS 2.0 status

| Milestone | State | Evidence or next check |
|---|---|---|
| M0 | VERIFIED | Preserved legacy refs and reproduced both clean C builds to QEMU login. Verified the pinned Rust target and Limine inputs. |
| M1 | VERIFIED | Clean ELF64/UEFI build. Ten consecutive boots, headless boot, and three controlled exceptions passed. M2 changes passed the same regression suite. |
| M2 | IN PROGRESS | Physical frame allocation and BSP page-table ownership are verified. The QEMU paging suite checks map/unmap/protect, NX/W^X, and fault diagnostics. Guarded stacks, the kernel heap, and their integration tests are pending. |
| M3–M11 | PLANNED | See [SPEC.md](SPEC.md) for prerequisites and acceptance criteria. |

## M2 kernel paging evidence

The BSP loads a new PML4 built from allocator frames, preserves the live bootstrap stack mapping, and uses local TLB invalidation. Runtime page permissions and the managed virtual window are documented in [ARCHITECTURE.md](ARCHITECTURE.md).

| Command or check | Observed result |
|---|---|
| `cargo fmt --all -- --check`, Clippy with warnings denied, and `cargo test --locked -p bnix-memory -p xtask` | Exit 0. Nine host tests passed. |
| `cargo xtask test --suite paging` | Five QEMU cases passed with exit 33. The operations case confirmed reads/writes, execution after RW to RX, W^X rejection, unmap, empty-table reclamation, and allocation rollback. |
| `cargo xtask test` and `cargo xtask test --suite memory-high` | 22/22 QEMU cases passed. The 6144 MiB case allocated physical frame `0x100001000` and read back the written value through the kernel-owned HHDM. |
| Hardware protection faults | NX fetch reported `0x11`, supervisor write to RX reported `0x03`, read after unmap reported `0x00`, and write through the removed direct alias reported `0x02`. All matched the armed CR2 address. |
| Production `cargo xtask run --memory 256 --cpus 1` | Serial showed CR3 change `0xe38c000` to `0x3000`, NXE/WP enabled, two timer interrupts, and `BNIX_BOOT_OK`. The external timeout ended the idle VM with 124. |
| `cargo xtask image` and `sha256sum -c` | Repeated builds and a clean archive built in a separate source directory produced identical ISO and ELF hashes. |

Normal ISO SHA-256 is `fd64d52b41b5076a71544523cc4860aa1a85305f255b42ffcdc043f6d7ceec0a`. ELF SHA-256 is `f84ab586cf7c9d2f18706ca254aafee787d1ea5b6e872033b8c678ce2889c79b`. Local evidence is in `target/bnix/paging-verification.log`, `target/bnix/paging-normal-256m.log`, and the `target/bnix/paging*` case directories.

The next M2 slice should place the BSP and exception stacks behind guard pages, verify a controlled overflow fault, and introduce the kernel heap on top of the owned mapper.

The paging slice was integrated into `main` at `dad03f6bf0ba1588db0bfa4c3898068cefd22b5f`. All kernel checks passed on `main`. Branding and website work are tracked separately in [BRANDING_STATUS.md](BRANDING_STATUS.md) and do not advance the kernel milestone. [Paging CI on main](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49667367369)

## M2 physical allocator baseline

Tested on Ubuntu 24.04.4 under WSL2, with QEMU 8.2.2 q35/TCG/qemu64, one vCPU for allocator tests, and OVMF 2024.02.

| Command or check | Observed result |
|---|---|
| `cargo fmt --all -- --check` and Clippy for `bnix-memory`, `xtask`, and both kernel profiles | Exit 0 |
| `cargo test --locked -p bnix-memory -p xtask` | 5 allocator tests and 3 runner tests passed |
| `cargo xtask image` and `sha256sum -c target/bnix/m2-sha256.txt` | ISO and ELF matched byte for byte across separate source directories after remapping debug paths for every freestanding crate |
| `cargo xtask test` | 16/16 QEMU cases, including all 14 M1 tests and both regular memory profiles |
| `cargo xtask test --suite memory-high` | 6144 MiB case passed with QEMU exit 33 |
| Exhaustion and duplicate free | All three memory VMs recovered one frame after exhaustion and rejected freeing an already-free frame. Each restored its initial free count after 10,000 randomized cycles. |
| High physical memory | Allocated physical frame `0x100001000`, wrote and read back `0xface4badf00dcafe`, and verified a separate low frame. |

The 256 MiB, 1024 MiB, and 6144 MiB profiles managed 53,739, 250,341, and 1,561,016 usable frames after reservations in the recorded run. The lowest tested configuration in this slice was 256 MiB. Lower configurations remain unverified. Local logs are in `target/bnix/memory/` and `target/bnix/m2-verification.log`.

Normal ISO SHA-256 is `3393158e9bc6edadec7e1002039a7dcd1ad65c80a6390bcc2ddcc35cdeaf8fef`. The ELF SHA-256 is `0089c1d114a463c1c38b9806b93fbc351a60281c8b16a4b3346ea98999d5ca56`. The separate-directory check initially surfaced an absolute debug path from the new memory crate. The target-wide remap fixed the mismatch.

## M1 baseline evidence

The original M1 commit is `20e28fd5d1567c8b6bba5f9f9deaa57469cba8e1`. Formatting, Clippy, both original xtask tests, `fetch`, `doctor`, `build`, and `image` passed. `readelf -h -l -W` showed ELF64 x86-64 EXEC with separate load permissions and no interpreter, dynamic segment, or writable-executable load segment. A clean Git archive build in a different directory produced the same hashes. The 14 VM cases returned 33, including headless and #UD/#DE/#DF. The double fault reported `df_ist=true`. A normal build from the clean archive emitted readiness before an external 16 s timeout (124), as expected for an idle kernel in HLT. A monitor capture confirmed the three boot indicator colors at 1280×800.

The initial ISO had a Limine EFI-volume matching problem. The EFI layout was corrected. Repeated image builds initially differed because Xorriso generated a random GPT GUID. Fixed timestamps and a deterministic GUID resolved the difference. Original ISO SHA-256 was `972a7cd75f5dc07642f1cf62db0fca2f8770f8fcdeb108a1dc157c2cf76d5059`. Original ELF SHA-256 was `2a23aa7864e40e53a22f65b5a4fba432a51feb848ae5b414d441e2db9684db3a`. [Original M1 CI run](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49660094208)

M1 used the initial Limine mappings. The current kernel runs on the BSP with its own page hierarchy and a temporary PIC/PIT probe. ACPI tables, APIC, Ring 3, physical hardware, and project licensing remain open. See [LEGACY_AUDIT.md](LEGACY_AUDIT.md) for the preserved legacy baseline.
