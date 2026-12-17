# M4 resumption and native integration

M4 remains in progress. The owner paused low-level implementation and requested an end-of-day checkpoint. This record preserves the order of work for when that pause is lifted. It grants no new integration, device access, release, or milestone acceptance.

## Baseline and release boundary

| Reference | Evidence and role |
| --- | --- |
| `d68132fecf0c7b5c059e4ecbe5c8f17d7a0caaf1` | Observed local and remote `main` baseline during the handoff. The [exact GitHub workflow](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/50103050903) passed. This documentation checkpoint records the earlier timeout. |
| `449eeed690a83fc8584cd7dec2abaae8cc5fdf88` | Later published stabilization checkpoint. The [exact Rust and UEFI workflow](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/50110190148) passed all existing storage interruption verdicts. |
| `26b5bf22dfd66e65903402680325d08eca385226` | Integration source for this handoff. It includes the portable receiver frame queue and host workspace selector. Its relationship to a published baseline must be rechecked before merging. |
| `d90df476d332289c35b8a2d4e522036f5c872f80` | Clean local integration passed all eight existing root checkpoint interruption and read-only reopen pairs. See `target/bnix/high-level-d90df47-verification/root-crash.log`. |
| `b9634b76cd03cc50a80db808898656170512b2b4` | [Exact CI failure evidence](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/50099701756). Its RootFS `after-2` guest reported a timeout. |
| `legacy-v1-baseline` (`e58de374a9f38bbf6c6c1bcb6809d12dd45279ba`) | Protected historical reference. The current `2.0.0-dev` images are development and CI artifacts. Follow the owner-approved [release procedure](RELEASE.md) for any published assets. |

M0–M3 remain accepted, with the M3 gate captured at `7163ee1`. The normal Ring 3 shell still runs through the BSP production owner. Prior full local evidence at `40eb372` covers 169 QEMU cases with q35/TCG, OVMF, `qemu64` and `max`. See `target/bnix/team-high-level-full-qemu.log`. Use [STATUS.md](STATUS.md), [RESUME_KERNEL.md](RESUME_KERNEL.md), and [RESUME_HIGH_LEVEL.md](RESUME_HIGH_LEVEL.md) to resolve the exact suite, revision and scope of later results.

## Distinct storage blockers

### Version-zero root checksum association

Q-650 at `b245a15da620fef6cbc8b833a9b7f6129caf35e7` used two different valid same-layout `BNIXVOL0` roots at the same sector. Their inner IEEE CRC-32 values differed, while the IEEE CRC-32 calculated over the complete sector containing the inner CRC matched. The checkpoint's outer checksum therefore cannot distinguish those valid root sectors. The finding is recorded at `89873e8a077497be1850feb635377c5eed10f977`. The original log is `target/bnix/qa/q650-replay.log` in the QA replacement worktree.

Q-651 in `codex/team-root-integrity` (`d6aaffe`) prototypes an explicit checkpoint v1 and a full-root CRC-32C (Castagnoli) so the outer and inner checks use distinct polynomials. Keep recognized v0 images isolated and refuse their use for normal v1 recovery and writes. Check same-LBA valid alternate root rejection, fallback to an older valid v1 root, mixed-version commit refusal, read error versus known damaged metadata, and unchanged state on rejected writes. Revalidate all disk producers, portable and native readers, and both crash fixture expectations together. Checksums provide corruption detection. Authentication belongs to the relevant trust boundary. Production mounting is still disabled.

### RootFlush interruption result

The `b9634b7` CI log contains five completed commit/reopen pairs before stopping at `after-2`. QMP attached the device. The NBD trace recorded write 1 to LBA 91, applied it and replied. Flush 2 became durable and the backend cut the connection before replying, with no checkpoint write requested. The guest exited 35 with `Root publication: Device { phase: RootFlush, error: Timeout }` instead of `Request(Io)`. The NBD exited 0. The case correctly stopped before the read-only reopen. Preserve `target/bnix/ci-50099701756-artifact/{root-crash-evidence.tar,root-crash.result.txt}`, especially the guest serial, QEMU, QMP and NBD trace in `matrix/after-2-commit`.

CI run [50089124811](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/50089124811) on `8aef8e398fd10ae2f4ca0f7bca03dcf163d59aff` stopped at `before-3` after two full pairs. The backend applied and replied to both the write and the durable `RootFlush`, but never received request three. The guest emitted `RootFlush Timeout` and exited 35. NBD recorded peer closure and exited 1. The reported unexpected cut exits reflect the missed boundary after the guest timed out. Both failures left checkpoint writes and read-only reopen unattempted. Full logs and artifacts for both runs are indexed in the [targeted CI audit](checkpoints/2026-12-17-ci-audit.md).

The exact local `d90df47` matrix completed all eight pairs. Its `after-2` reopened generation 12 with only LBA 91 changed. Its `after-4` reopened generation 13 with only LBAs 64 and 91 changed. The positive CI baseline and local pass coexist with the earlier failure. The recorded trace lacks monotonic timestamps and cannot distinguish a delayed fsync, QEMU completion delivery, or guest poll exhaustion timing. The earlier `178a5bd` normal-commit timeout and the `d6aaffe` interrupted rehearsal are comparison evidence. Preserve both behavior and verdict until the failure is measured.

On the later `94b60a1` exact local media, independent QA passed three `before-2`, three `after-2` and two `before-3` pairs, all with fresh run directories and unchanged captured inputs. The complete cut and reopen byte oracle passed. These local repeats did not reproduce the timing failure. Keep it as a priority M4 blocker. The guest's 65,535 polling iterations do not establish an elapsed-time latency, and no measured latency budget changes are authorized during stabilization.

When authorized, reuse the same captured commit/reopen ISOs and immutable initial fixture for focused `before-2` and `after-2` pairs. Record monotonic host timing around fsync, the backend cut and QEMU exit, plus serial diagnostics and completion trace if available. Keep the exact expected guest I/O error, write/flush prefix, apply and reply ordinals, unforced exit, byte oracle and reopen checks. A failed pair remains a failed pair.

## Preserved implementation and branch order

| Area | Preserved checkpoints | First dependent work |
| --- | --- | --- |
| SMP, IRQ and scheduler | `codex/team-kernel` `d34cc8e`, AP ownership `4420891`, AP syscalls `9afae3a`, TLB range `0329b1f`, CPU registration `d42f352`, private entry scratch `20faf42`, AP ELF `995e3cc`, wake `046d7fd`, fault `dde904f`, timer `0f39f75`, detach `1750750` and interleave `bc29099`. | Validate bounded ACPI table mapping and MADT before firmware-derived interrupt routing. Preserve per-CPU stack, descriptors, root and frame ownership, ordered TLB acknowledgments and exact frame recovery. Exercise repeated wake including stale generations, then simultaneous BSP/AP native tasks, allocator, IPC and IRQ stress. Branch names and published ancestors must be compared to main before choosing any merge. |
| Read-only device and VFS path | `codex/team-virtio-read` `ef79a17`, GPT `2bee2d0`, FAT32 `66cd7d0`, `codex/team-vfs` `c1d73ce`, native descriptor proof `a4e62a3`, VFS handle integration `383f85b`, native volume `633e6bc` and full-tree inventory `9d9c09e`. | Keep PCI discovery separate from mapping and paravirtual transport ownership. Require proved BAR extents, exclusive ownership, safe quiescence and DMA cleanup. Validate recovered volume identity, bounds and namespace metadata before normal read-only persistent handles and user-visible seek/release. Existing archive VFS and experimental mount fixtures retain their separate scopes. |
| Writable storage and namespace | `codex/team-virtio-write` `08577ff`, flush `5fcd226`, `codex/team-m4-wake-flush` `42237f8`, crash harness `cfdb709`, `codex/team-root-production` `f38007f`, integrity v1 `d6aaffe`, namespace edit `c4a2b7b`. | Resolve the v1 format policy and independent timeout diagnostic before using the namespace follow-up. Verify regular-image replacement/unlink, old/new snapshot pinning, mutation allowlists, reopen recovery and protected sectors. Require exact read/write/flush ownership, ordered barriers and crash pairs before persistent VFS mutation. The earlier scoped namespace test is logged at `target/team-root-namespace-edit/target/bnix/team-root-edit-native.log`. |
| Display, paging and input | `codex/team-display-paging` `e6f170a` preserves the aperture probe with ten boot and one headless guest reported. M2 paging establishes kernel-owned roots, bounds, W^X/NX and scoped user access. Portable GUI frame work is tracked separately on high-level integration. | Prove physical aperture bounds, pitch, format, cache/alias policy, single owner and exact scoped mapping/unmap lifecycle. Exercise headless fallback and safe teardown. Connect authenticated native input and IPC only after IRQ/ownership prerequisites, then verify compositor ownership, presentation, capture, lock and application isolation. |

## Verification and integration sequence

1. Under [AGENTS.md](../AGENTS.md), confirm `andrew-berezovskyi`, fetch approved origin, inspect worktrees and CI, and compare the ancestry of every candidate. Start a dedicated `codex/` branch at the current green base. Preserve old branches and the legacy tag. Record exact commit, pinned toolchain, inputs and immutable image hashes.
2. Run `bash tools/qa/check-lock.sh --ref HEAD` and `bash tools/qa/host-checks.sh` on a clean source tree. Before any subsystem promotion, rerun normal `cargo xtask test --suite production` on both CPUs and the relevant isolation or storage positive controls. Keep the normal-image boot suite separate from VM-only probes.
3. Run scoped IRQ/AP verification first (`ap-owner`, `apic-tlb-range`, `ap-syscall` and relevant AP ELF, wake, fault, timer and lifecycle cases). Replay storage fixtures in order: `pci`, `pci-hotplug`, `pci-assign`, `virtio-read`, `virtio-gpt`, `virtio-fat32`, `virtio-file`, `virtio-volume`, `vfs`, then `virtio-flush`, `virtio-write`, `virtio-root-commit`, and the recorded inventory and replacement suites when present in that exact candidate. Read [TESTING.md](TESTING.md) and the runner for exact profiles. Use newly created regular-file virtual inputs and retain the same disposable durable image across paired restart cases.
4. After focused passes, run the full QEMU matrix, high-memory suite and current crash profiles, strict guest markers, media oracles, restart checks and reproducibility from clean copies. Include ordinary boot, rollback and negative coverage. Record command exits separately from QEMU debug exits, and attach outputs or artifact paths to the integration note.
5. Integrate only an exact tested commit after review and green CI. Use an ordinary merge or fast-forward after accounting for existing ancestors and dependencies. If a published change regresses, retain the failing commit and evidence and revert via a new ordinary commit. No reset, history rewrite or branch deletion is needed to resume.

## High-level gates and independent work

### First graphical bring-up and M4 acceptance

An isolated graphics bring-up needs the verified M3 process boundary, safe and exclusive framebuffer handoff, scoped paging, authenticated GUI IPC with immutable or ownership-transferred buffers, and authorized input. Supervision must reclaim mappings, buffer references, and input focus on exit. A disposable RAM-backed boot path can exercise those dependencies without a writable storage provider. It is a focused development test under the approval gate, not a native desktop milestone.

Writable persistent RootFS, full VFS operations, general SMP scheduling and physical device qualification are not required by that isolated graphics fixture. They remain separate and mandatory where required by the ordered normal-image milestone gates. A first graphics fixture supplies no evidence for mounting, installed app launch, persistent login or device assignment.

M4 closes after the full [specification matrix](SPEC.md#m4--smp-synchronization-pcivirtio-vfs-and-persistence) passes on one, two and four vCPUs, with eight as an additional supported profile. The scheduler must demonstrate genuine execution across CPUs, ordinary and stressed IRQ, blocking wake and migration, allocator and IPC concurrency, and TLS and FPU state across switches. The persistent VFS must show checksummed 32 MiB operation and at least 1,000 files and directories, protected descriptor ownership, read and write access control, seek, rename, unlink and reboot persistence. Run full-disk, short-write, invalid metadata, missing-device, timeout and interrupted commit cases against disposable images and verify recovered bytes before accepting each operation. The focused 32 MiB reader and crash matrix exercise individual paths within this gate.

### Downstream dependencies

The approved high-level cycle can continue on separate branches with portable models, real Rust host sessions and independent fixtures under the [parallel plan](coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md). Align acceptance with [the native gate register](NATIVE_HIGH_LEVEL_INTEGRATION.md).

- **M5** can advance host Desktop, Toolkit and application behavior. Native acceptance depends on safe framebuffer handoff, authenticated input and shared surfaces, a Ring 3 compositor and trusted session ownership. Files, Terminal and Settings also need real VFS, clipboard, process/terminal and preference services.
- **M7** can advance signed catalogue, package verification and portable transaction lifecycle. Native activation depends on trusted provisioning and time, exact installed state, granted reservations and durable install/rollback/reconciliation plus authorized launch.
- **M8** can advance prepared-media verification, guided planning, Live preferences and first-run fixture models. Native acceptance still needs exclusive target ownership and execution on disposable media, durable revalidation and post-install boot, with separate first-run service evidence.
- **M10** can advance reproducible standalone payloads and isolated verified Ring 3 SDK smoke. Native acceptance requires versioned runtime services and ordinary installed application launch, with IPC and output presentation for GUI applications.

See [the team board](coordination/BOARD.md) and [integration record](coordination/INTEGRATION.md) before assigning or resuming any work.
