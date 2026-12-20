# B-nix OS 2.0 status

The multi-agent kernel work extends the initramfs baseline `0d2d8b7`. The [kernel handoff](RESUME_KERNEL.md) and [team task board](coordination/BOARD.md) record implementation and acceptance. See [BRANDING_STATUS.md](BRANDING_STATUS.md) for the website and presentation track.

The current owner-directed cycle resumes M4 implementation and stabilization on `codex/m4-dec20-integration`. The prior M5, M7, M8 and M10 work is preserved while unrelated new features are deferred. The [high-level handoff](RESUME_HIGH_LEVEL.md) records verified components and host previews. Native acceptance for these milestones and M4 remains open.

The [December 20 checkpoint](checkpoints/2026-12-20.md) records the exact M4 integration candidate and evidence. See the [December 17 checkpoint](checkpoints/2026-12-17.md), [M4 resume record](M4_RESUME_AND_INTEGRATION.md) and [master integration plan](NATIVE_INTEGRATION_MASTER_PLAN.md) for prior evidence and native service dependencies.

The resumed storage classification distinguishes recovery-required media from unretired file owners, propagates read-only callback failures after verified device teardown, and extends the independent portable retirement regression. See the continued storage entry in the December 20 checkpoint for exact passing native and host evidence. The original ordinary FLUSH cause and actual native failure-path acceptance remain open.

The resumed scheduler slice adds native ABI 16 for bounded actual BSP scheduler ticks with exact generation-owned deadline waits. Independent ordinary private qemu64/max guests verify peer progress, true idle, invalid and legacy call refusal and complete retirement with three matching wakes. The existing VM-only call 2 remains unsupported in ordinary images. Production multicore acceptance remains open.

The separate ordinary cancellation fixture verifies actual pending deadline cancellation when init terminates before reaping its child. Both CPU models show drained owners, no remaining roots or deadlines, retired init credentials, restored frames and heap, and the existing expected terminal init error. The positive sleep pair also passes; the normal image excludes the private fixtures and trace.

The writable mount additionally latches terminal metadata and data transport failures after checkpoint preflight while preserving typed errors and handle retirement. Independent portable tests cover short transfers, backend errors and retryable ordinary refusals. Broader device ownership and native large namespace acceptance remain open.

The separate ordinary read-only inventory profile validates both complete retained trees with 1,000 files and 41 directories on the same disposable 2 MiB image. Actual Ring 3 reads, independent cursors, permission and immutable-operation refusals, exact owner retirement and whole-image equality pass on both CPU models, including separately refused alias and writable device cases. Large ordinary mutable operations and general ownership remain open.

The exact `23db4d5` checkpoint passed all six Rust and UEFI CI jobs after two initial host-package installation failures, and two independent clean builds matched the ISO, initramfs and kernel ELF byte for byte. Eight ordinary boot replays also passed on 1, 2, 4 and 8 vCPUs. The portable existing-file writer at `a78d13a` extends copy-on-write to one selected page in a multi-page global index, retaining every directory extent and unaffected index page across both snapshots. Independent QA repeated all 158 RootFS tests and both strict lint targets. The independent full-volume fixture at `eb808fd` verifies exact regular-file bytes and complete allocation (no free sectors), with five Python tests added to the host suite. Native multi-page write remains unverified. See the [task board](coordination/BOARD.md#current-rotation-and-critical-path) for the next integration dependencies.

The subsequent cooperative-yield source `b381ba2` verifies ABI 17 and actual ready-FIFO handoff in both private ordinary QEMU CPU profiles, with both preceding sleep pairs passing. The portable nested rename `0aff202` retains all root leaves and unaffected index pages even when the parent and source file occupy different index pages. The exact combined `862b98c` host suite passed 958 Rust and 16 Python tests. Portable scheduler admission and reserved active Run capacity (`f1a2dd9`, `93926e2`) pass 31 focused model cases in the latest worker, strict lint and independent review. Ordinary production still has one BSP owner.

Native full-volume workload `958042c` independently passed all six ordinary QEMU cases and four lifecycle controls, including real ENOSPC for file write and create, independent unchanged descriptor offsets, no mutation or FLUSH, exact immutable reopen and inactive transport teardown. Both fresh disk pairs retain the independent fixed SHA-256. The CI ordinary-storage job now requires that suite with direct-file traces and disposable image artifacts. This establishes full-disk handling in the existing enrolled 1,984-block ordinary volume, while generalized volume ownership, larger mutable inventories and integrated interruption behavior remain pending.

The exact combined `3239545` candidate passed 970 Rust tests, 16 Python tests and 36 targeted ordinary QEMU cases. Subsequent portable partial fixed-range COW `8cfaa2a` and registered mounted adapter `9df5894` established bounded touched-sector replacement and last-verified recovery semantics in 177 combined RootFS host tests, and `c45d7d8` adds explicit release of drained logical volume owners. Exact `70946d9` passed 192 combined allocator/RootFS/VFS checks. The separately verified ordinary page-table batch caller `302d1be` passed all 21 existing focused QEMU guests. The fixed-range ordinary workload remains a distinct native candidate; neither generalized persistent VFS nor ordinary production multicore acceptance has been established.

The integrated native release candidate `6092934` and QA handoff `b140f30` verified all 42 ordinary storage guests. Fourteen actual mounted callbacks emitted exact healthy empty-owner release before physical reset; 28 refusal/fallback/stock guests correctly emitted none. A deliberately completed transport error in an ordinary mounted callback still needs positive evidence of recovery-required release and original error propagation. Exact `70946d9` range interruption CI failed after six passing pairs: the real NBD backing-file fsync at ordinal six lasted 269.881278 ms, exceeding the existing calibrated 250 ms FLUSH deadline before the next planned cut. Original artifacts and failure verdict are retained, and the next CI evidence trap saves failed regular-file raw media. See the [timing diagnosis](M4_RESUME_AND_INTEGRATION.md#rootflush-interruption-result); production deadline policy and the separate historical direct-file timeout remain open.

The actual ordinary shared physical frame owner `d24b537` passed the independent four-case linked allocator/IRQ-lock harness and 26 focused QEMU guests. It serializes finite bitmap operations through the existing IRQ-aware lock; ordinary user dispatch and external I/O occur outside that lock, and the current process execution owner remains fixed to the BSP. The exact combined `35b1bfa` host suite passed 992 Rust and 16 Python tests, including the mandatory shared-frame harness. Per-context frame ownership and shared mapping/root lifetime are the next dependencies for production multicore scheduling.

The deterministic ordinary first-FLUSH EIO candidate `a3e51c7` / QA handoff `90b5b4b` verifies both CPU models and fresh readonly restart, four actual guests. The native owner reports the original storage error, recovery_required=1 and zero live descriptor/owner tables before complete transport teardown; original checkpoint, payload and whole image remain byte-identical. The initial strict host failure was retained; the successful successor proves the two additional rejected backend FLUSHs occur only after external host stop. This verifies the existing scoped mounted callback's pre-publication failure lifecycle. The separately enrolled fixed-range native COW candidate `e2fd20b` / `8ca2c115` passed six actual commit/reopen/feature-refusal cases and four lifecycle controls. Both CPU profiles publish the exact five-sector mutation with two FLUSHes and preserve the old suffix, prior generation and whole image on reopen. The new ordinary suites are mandatory in CI. General production storage scheduling, additional device/volume scope, large mutable inventories and the historical direct-file timeout remain open.

| Milestone | State | Evidence or next check |
|---|---|---|
| M0 | VERIFIED | Preserved legacy refs and reproduced both clean C builds to QEMU login. Verified the pinned Rust target and Limine inputs. |
| M1 | VERIFIED | Clean ELF64/UEFI build. Ten consecutive boots, headless boot, and three controlled exceptions passed. M2 changes passed the same regression suite. |
| M2 | VERIFIED | Physical frame allocation, BSP page-table ownership, guarded stacks, and the kernel heap passed the 24-case QEMU regression at 256 MiB, 1 GiB, and 6 GiB. |
| M3 | VERIFIED | The exact `7163ee1` clean build passed 180 host cases, 64 distinct QEMU cases, independent production/IPC/nesting replays and reproducible boot artifacts. |
| M4 | IN PROGRESS | The December 20 candidate verifies CPU-local entry and continuation, ordinary AP registration and local timer delivery, hardware-authorized LAPIC mapping, isolated AP faults and SMP stress, the actual generation-owned BSP queue with stable heap and single active Run ownership, RootFS v1 recovery, actual Ring 3 reads, bounded writes, durable rename, unlink, create, mkdir and rmdir. Eight consecutive ordinary publications on one explicitly admitted shallow VirtIO volume pass with whole-image verification, including a separate 32-guest matrix with fresh writable and read-only boots after every publication. Bounded display mapping, live MADT, retained early storage PCI inventory, shell fault supervision and descriptor teardown are verified. Controlled nested regular-file creation, streaming write and unlink through two ancestor directories pass, including three publications on one ordinary mounted volume, and a separate controlled same-parent rename with preserved descriptor ownership and exact restart bytes. A separate tag0x3e profile verifies nested empty-directory creation and removal with both retained generations valid. Also verified are scheduler-owned immutable UID/GID provenance and canonical INIT retirement. General production AP scheduling, general device/volume lifecycle, general authentication, integrated large storage, cross-parent rename and general nested directory mutation, and interrupted multi-publication recovery remain open. The exact 8978bfd range recovery CI recurred at RootFlush. The terminal resample and new timing capture passed 37 local pairs and the full 34-pair 5e81bb5 CI job; the historical cause remains unclassified. The newer exact 218f4ea ordinary shallow rename CI again failed at a FLUSH deadline, with the final used index unchanged. The matching local ISO repeat passed all six cases; the CI failure remains open. See the dated checkpoint for retained failures and pending CI. |
| M5 | IN PROGRESS | The shared compositor validates receiver-owned damage and supports stable workspace ordering, names and visibility. Host Files has localized tabs and independent panes. Task Monitor uses exact painted process identities. Native display, input, VFS and compositor acceptance remain open. |
| M6 | PLANNED | Native networking acceptance follows [SPEC.md](SPEC.md). |
| M7 | IN PROGRESS | The local Linux tool verifies scoped Ed25519 statements and exact catalogue bytes, expiry and sequence under an anchored lock. Verified plans retain original archive bytes and check conservative staging fit. Trusted provisioning, trusted time and native package transactions remain open. |
| M8 | IN PROGRESS | The model checks full-plan approval and versions first-run and EFI fixture evidence. OVMF booted the normal shell from a disposable GPT/FAT32 VirtIO disk without optical media on `qemu64` and `max`. Native installation, Live startup and preference persistence remain gated. |
| M9 | PLANNED | Native graphics acceleration and device acceptance follow [SPEC.md](SPEC.md). |
| M10 | IN PROGRESS | Reproducible SDK builds include a validated static CLI, a package archive and a freestanding UI sample. Separate QEMU images run the CLI and verify Silver Birch controls and approved boot contour pixels in private Ring 3 memory. Runtime package launch and native GUI IPC and presentation remain open. |
| M11 | PLANNED | Native compatibility work and acceptance follow [SPEC.md](SPEC.md). |

## M5 Silver Birch control appearance

The portable Toolkit uses shared Silver Birch colors, spacing, typography, radii, and focus tokens. `bnix-ui-theme` resolves and paints button, text field, switch, menu, and menu-item chrome using `bnix-render`. Pixel fixtures check rounding, clipping, focus and error outlines, switch thumb position, menu selection and row padding. They use a BGRA buffer with odd stride. Contrast checks exercise the light, dark and high-contrast semantic pairs.

The locked renderer, UI focus and UI theme suites, strict host and freestanding Clippy, and the freestanding theme build passed. See `target/bnix/silver-birch-controls.log`. This checkpoint is independent of native text and display presentation. No graphical QEMU session was used for this component.

## M3 acceptance evidence

| Requirement | Verified VM evidence |
| --- | --- |
| 16 simultaneous isolated processes and preemption | `scheduler` observes 16 distinct resident roots, PIT preemption and extended-state isolation for every task. A controlled CPL3 #UD leaves other tasks runnable and the owner recovers every root. |
| CPL3 memory and instruction boundaries | `userspace`, `address-spaces` and `syscalls` verify supervisor read/write denial, privileged instruction rejection, NX, independent virtual mappings, checked copy ranges and attributable process faults. |
| Invalid inputs and 1,000 lifecycle cycles | `elf`, `initramfs`, `syscalls`, `spawn` and `spawn-args` verify malformed inputs and rollback. `syscalls` runs 1,000 actual synchronous native process creation/exit/cleanup cycles with stable frames. A distinct production-supervisor stress profile remains future work. |
| Native init, CLI and basic IPC | `production` boots init and shell in separate Ring 3 roots, delivers a 13-byte startup message through the authorized mailbox, copies all 27 UART bytes and reaps shell exit 23. Unauthorized direction, premature console read and short-buffer retry are mandatory guest checks. `ipc` separately verifies bounded delivery and endpoint-close wakeups. |
| Blocking input, deadlines, nesting and FPU | `console-read`, `wakeup`, `sleep`, `nested-syscall` and `extended-state` pass their individual checks. Two consecutive hardware timer IRQs nest in the controlled syscall window on each CPU model. Normal ELF excludes that probe. |

On WSL2 with Rust 1.88.0 and q35/TCG/OVMF, the CI host formatting, strict Clippy and unit/QA commands exited zero. `cargo xtask test` and `cargo xtask test --suite memory-high` exited zero with 64 VM cases. The seven malformed archives returned the expected debug exit 35, positive test guests returned 33, and the two normal guests stopped on host request after readiness. The 6 GiB guest verified readback above 4 GiB. Independent QA reran six guests against the exact revision. [QA checkpoint](coordination/agents/06-qa.md)

Two clean archives matched SHA-256 for the normal ISO `54486bd6dee3f50461320c55dc7a54a93f6542d435cf6c014a2761b777c89406`, initramfs `9950113d473766911fffd19dad50e49cca1a390c21de846fc9b4e82bf862189b`, and kernel ELF `b65ef9ebf9527afe205270df409810d62409e832215988264194818d94203e12`. See `target/bnix/team-m3-{host,qemu,repro}.log`, `target/bnix/team-m3-clean-paths.txt`, and [GitHub Actions](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49891969671).

## M4 AP rendezvous and PCI configuration discovery

Integration `f71f99c` passed 198 host cases, strict Clippy and 72 distinct QEMU cases from `cargo xtask test` plus `cargo xtask test --suite memory-high`. All host commands exited zero. Six focused guests on `qemu64` and `max` started at 1/2/4 vCPUs and recorded 0/1/3 AP-local completions, guarded stacks and QEMU exit 33. The kernel worker also passed a direct eight-vCPU case on each CPU model. The PCI guests reported the modern function `00:06.0` with vendor/device `1af4:1042` and its absence without the fixture. The normal console and IPC passed on both models. Logs are `target/bnix/team-m4-ap-{host,qemu,repro}.log`; case directories are listed in `target/bnix/team-m4-ap-clean-paths.txt`. [Independent QA](coordination/agents/06-qa.md)

Two clean archives matched the ISO SHA-256 `665857f85d76ca5326e5b0158846743fe093bf260cf3caab7103736668ed809d`, initramfs `9950113d473766911fffd19dad50e49cca1a390c21de846fc9b4e82bf862189b`, and kernel ELF `97eddcdda2af31acd013372d4dca800de8815fb2abdaccb5872c215eb039fded`. The follow-up MADT component `324190b` passed six host tests, strict Clippy and a freestanding build. See `target/bnix/team-m4-madt.log`. Native firmware table mapping remains open.

Integration `61f29be` passed the full locked host suite (211 cases), formatting, strict Clippy and 82 distinct QEMU cases, including `memory-high`. Four IPI cases verified hardware delivery and EOI. Four remote TLB cases observed stale and replacement mappings before releasing both backing frames. Both hotplug cases passed: the kernel verified an empty downstream slot before QMP insertion, measured the 32-bit 4096-byte BAR and the 64-bit 16384-byte BAR, then verified both unassigned BAR values were restored. The other guest timed out with the expected absence marker. The cold-attachment attempt failed closed with `BusMasterEnabled` under OVMF, which motivated late attachment. [Independent QA](coordination/agents/06-qa.md)

Two clean builds of `61f29be` matched the ISO SHA-256 `7d4ffeaae2864985311e712a425ab7b8b2229466a4fa781f3b85693ebb4bf2ba`, initramfs `9950113d473766911fffd19dad50e49cca1a390c21de846fc9b4e82bf862189b`, and kernel ELF `c2b88a94eadd62e341e697970ffee629103def6f6602e15e3b1e75ff8f97d0e2`. See `target/bnix/team-m4-native-{host,qemu,repro}.log`. The subsequent MMIO policy correction `92340eb` distinguishes Limine Reserved from ACPI reclaimable RAM. Its host boundary test and eight dedicated IPI/TLB replays passed at integrated `48f9405`. The 29-test portable PCI suite passed again after bridge decode integration. See `target/bnix/team-m4-mmio-policy.log`.

Clean archive `4225fb0` passed locked metadata, formatting, strict host and kernel Clippy, 57 focused host tests and eight focused QEMU runs. Four SMP lock guests confirmed actual contention, 512/1,024 serialized writes at 2/4 vCPUs, and restoration of the prior IF state. The PCI assignment guests verified reversible placement within both bridge windows, including a 64-bit BAR above 4 GiB, and refused a closed non-prefetchable window. Address decoding stayed off. The two ordinary interactive guests remained functional. See `target/bnix/team-m4-assign-and-lock.log` and `target/bnix/team-m4-assign-clean.txt`. Native VirtIO register access, DMA, disk transfers, VFS and production SMP scheduling remain open.

Clean archive `bf5d7df` passed all 227 host cases and 91 distinct QEMU cases plus a focused repeat of `virtio-mmio`. QEMU confirmed the live VirtIO common configuration reported an eight-entry queue and `VERSION_1`. It verified reset, disabled memory decoding, restored both BARs and recovered all temporary mapping frames. The scoped xAPIC mapping tests passed on both CPU models. The renderer added a portable software cursor and odd-stride damage tests. The earlier archive `d3e4ca4` failed before QEMU because the standalone memory-map fixture could not compile a `pub(super)` constant at crate root. `bf5d7df` fixes its visibility. See `target/bnix/team-m4-mmio-final-{host,qemu,repro}.log`.

The clean builds matched the ISO SHA-256 `71e9ecb9a49ec41d1c4a264e1230642981f25277fa781f3b85693ebb4bf2ba`, initramfs `9950113d473766911fffd19dad50e49cca1a390c21de846fc9b4e82bf862189b`, and kernel ELF `942979a55c872a1e98c65d9150b41e2253f532287fed93d701e7b209df5e383a`. The next storage task uses a separate DMA fixture for a known LBA. There is no native disk I/O or VFS acceptance in this wave.

The integrated `a0d1c9c` AP Ring 3 profile passed four QEMU cases (`qemu64` and `max` at 2/4 vCPUs). Each consumed a private user-stack witness, used the AP's guarded RSP0, restored the AP kernel root and recovered the process frames. Both ordinary interactive images passed afterward. Commands and serial evidence are indexed by `target/bnix/team-m4-ap-ring3.log`.

Candidate `605c12f` adds a bounded VM-only AP queue and read-only VirtIO block transfers. The AP worker completed two jobs in separate user roots after a hardware IPI on `qemu64` and `max` at 2/4 vCPUs. The device-present profile compared all 512 bytes of LBA 7 and recovered its DMA frame and MMIO mappings after acknowledged reset. Independent QA confirmed the absent profile and compared the entire 2 MiB backing image after the run. The GPT profile independently confirmed matching copies (67 reads), primary CRC failure with backup recovery (35 reads), and rejection of both corrupted headers (2 reads). Each focused GPT guest exited 33. See `target/bnix/team-gpt-focus-v2.log` and [independent QA](coordination/agents/06-qa.md).

The first broader replay stopped in `pci-hotplug-present` after 48 cases when QEMU closed QMP before delivering the `device_add` reply. QA reproduced the same connection reset in five of twelve exact replays of `79cc6dd`, where guest serial recorded both real BAR measurements and their restoration. The QMP helper distinguishes reply loss only after sending the complete device request. The runner waits for the unforced QEMU exit and still requires the exact hardware and cleanup evidence. Other attachment errors still fail immediately. Production storage, VFS, durable writes and general SMP scheduling remain open.

Clean archive `605c12f` passed the exact locked CI host step with 235 Rust and Python cases, strict Clippy and formatting, then passed 104 distinct QEMU cases with `cargo xtask test` and `cargo xtask test --suite memory-high`. Both commands exited zero. Local logs are `target/bnix/team-m4-gpt-{ci-host,qemu,repro}.log`. Two independent builds matched the ISO SHA-256 `2b50d8f51825de0fded9a24516a0a6c83bdb8ab3c394acad9bf04fb6c28a91b0`, initramfs `9950113d473766911fffd19dad50e49cca1a390c21de846fc9b4e82bf862189b`, and kernel ELF `f3db7fe625ce0df58d6dcd1e8738fb4550762b3a52975cefea47f102b37dcde0`.

Q-628 passed all 24 guests in 12 exact hotplug replays. A separate controlled QMP relay forwarded the actual `device_add` to QEMU and dropped its response. The original runner accepted the positive guest only after full hardware evidence and its unforced exit 33. The negative relay withheld the request and the runner rejected the absent device despite the same guest exit. [QA evidence](coordination/agents/06-qa.md)

Clean archive `42c56bf` passed 252 host cases and strict Clippy, 112 distinct QEMU guests and clean-source reproducibility. `cargo xtask test` and `cargo xtask test --suite memory-high` both exited zero. P-423 read all 1,101 bytes of `EVIDENCE.BIN` through the matched GPT and FAT32 ESP using the live VirtIO queue. Its damaged FAT mirror control preserved the output buffer. Independent QA repeated seven guests and found all six read-only raw images unchanged. K-407 passed all six `qemu64` and `max` profiles at 2/4/8 vCPUs. Each eight-vCPU profile dispatched 14 real Ring 3 jobs across seven APs and checked FS-relative TLS, XMM0 and frame recovery.

The reproducible ISO SHA-256 is `b9fcf0cca1442f28b9b7650dc793c5e5fecd91e97684d30f79a27b6d16fefcdf`, initramfs `9950113d473766911fffd19dad50e49cca1a390c21de846fc9b4e82bf862189b`, and kernel ELF `6a94a15dd447f9f8af9759f3c77c874c946889a5442324a22569c192c6ec3a29`. Evidence is under the `codex/team-virtio-fat32` worktree in `target/bnix/team-fat32-ap-{host,qemu}.log` and `target/bnix/team-fat32-repro.log`. The portable descriptor table passed isolation, seeking, bounds and transfer tests. Native VFS, writable storage and general SMP scheduling remain open. [QA evidence](coordination/agents/06-qa.md)

Clean archive `e74aecc` passed 258 host cases and 118 distinct QEMU guests. It reproduced the ISO, initramfs, and kernel ELF across two clean builds. K-408 verified two ordered hardware xAPIC wakes on each AP at 2/4/8 vCPUs with `qemu64` and `max`. P-424 verified feature-gated VirtIO FLUSH descriptor and response handling in portable tests. Exact local logs are `target/bnix/team-wake-flush-{host,qemu,repro}.log` in the `codex/team-m4-wake-flush` worktree. The independent specialist reports retain the individual exit codes and negative cases.

Clean archive `1be5362` passed 262 host cases, strict Clippy, and 122 distinct QEMU guests from `cargo xtask test` and `cargo xtask test --suite memory-high`. The two FLUSH guests completed a real command on disposable media and refused a read-only device before queue activation. The two VFS guests exercised independent Ring 3 descriptor owners, invalid destinations, cursor stability, seek, EOF, closure and frame recovery. Both normal CPU guests served `cat /etc/motd` and reported a missing file. The earlier combined release build hit a duplicate `.Lexit` assembly label before the memory guest booted. The repaired archive gives every label in the VFS fixture its own namespace. QA independently reproduced the old failure and passed seven repaired memory, VFS and FLUSH guests. [Independent QA evidence](coordination/agents/06-qa.md)

Two clean builds matched ISO `23d9d2344e2f3fca36593c4fd693a51d2a1a18d074b0b3d94d89287338ce3001`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693`, and kernel ELF `808b4f5e0d7f9c6f176b9d64393b07fbd54b0ed8ee872525b10728345f483a67`. See `target/bnix/team-native-io-v2-{host,qemu}.log` and `target/bnix/team-native-io-repro.log` in the `codex/team-virtio-flush` worktree. The writable fixture and restart validation are separate work on `codex/team-virtio-write`. Persistent mounts and production SMP remain open.

## Native VirtIO write and fresh-process readback

Clean archive `4e20aea` passed 268 host cases, strict Clippy, 124 distinct QEMU guests, and reproducible ISO, initramfs and kernel builds. Both `virtio-write` guests exited 33. The first wrote one 512-byte sector at LBA 7 and received a real FLUSH completion. The second opened the same disposable disk read-only in a new QEMU process and verified the payload and both guard sectors. Independent QA compared all 2 MiB and found only LBA 7 changed. A separate incorrect guard-sector fixture produced the expected guest exit 35 and remained byte-identical. This verifies restart under the tested QEMU writeback configuration. Power-loss recovery and a persistent filesystem remain open. [QA evidence](coordination/agents/06-qa.md)

Clean-build SHA-256 values are ISO `60921fd2e92aae50fc1c2ae80e43998a3f0131fcf02fa27f1c7d44330881c8b6`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693`, and kernel `912e47733b8636a186e41980e3a2c4fe319bf3a14efc6a89d3052ad9ce4a3cab`. See `target/bnix/team-write-fresh-{host,qemu}.log` and `target/bnix/team-write-repro.log` in the `codex/team-virtio-write` worktree.

## M4 checked root checkpoints and AP owners

Clean archive `462d217` passed 293 host cases, 133 distinct QEMU guests and reproducible boot artifacts. Three `virtio-root` guests checked the selected root bytes, recovered the older root after checksum failure, and refused two damaged roots. Independent QA confirmed all raw disk images remained identical. Six `ap-owner` guests on `qemu64` and `max` at 2, 4 and 8 vCPUs proved one claim per grant, wrong-owner and duplicate rejection, and exact frame recovery after the final acknowledgement. The 4- and 8-vCPU cases exercised a different real AP as the wrong owner. [Independent QA](coordination/agents/06-qa.md)

The experimental checkpoint package verifies two ordered flush barriers in a volatile/stable device model, including eight before/after cuts and 1,026 persisted-prefix cases. QA found that an unrecognized alternate record could be overwritten. The fix distinguishes unsupported versions, invalid layouts and mismatched geometry, and tests zero writes or flushes on these conditions. Actual native checkpoint writes and persistent mounts remain separate. See `target/bnix/team-rootfs-ap-{host,qemu,repro}.log` in `codex/team-rootfs`.

Clean builds matched ISO `e581029e712276a524946b71bdaa990a39f0529e296d53b3b12d0baf4d54dbac`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693`, and kernel ELF `5568462918f5008dad2730e76e857d737f362344a5ce76622b297e76eac1dad5`.

## M4 native checkpoint publication and range shootdown

Clean archive `9a725d7` passed 303 host cases and 141 distinct QEMU guests. The `virtio-root-commit` pair submitted real WRITE, FLUSH, WRITE and FLUSH commands, then reopened the same test image read-only. The guests verified generation 13 and both earlier roots. Independent QA compared every byte and found changes only at LBAs 64 and 91. The six `apic-tlb-range` guests on `qemu64` and `max` at 2/4/8 vCPUs verified both pages across two hardware epochs, rejected old acknowledgements and recovered both backing frames. [Independent QA](coordination/agents/06-qa.md)

The ISO, initramfs and kernel matched across clean builds. SHA-256 values were `05b74a25b27ecd1f81c8aa7ffe08fb676fa8a6824957dc7fa9699681039d9fa5`, `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693` and `e107442e42b533a7da2bcea78b702b430f3d77f49a77b82a9e210b575d72565b`. See `target/bnix/team-root-commit-tlb-{host,qemu,repro}.log` in `codex/team-root-directory`. Native mounting, power-cut injection against real QEMU storage and production SMP scheduling remain open.

## M4 native large-file reads and concurrent AP syscalls

Clean source archive `c1f329d` passed 321 host cases and 146 distinct q35/TCG OVMF scenarios. The locked host step, default `cargo xtask test`, and `cargo xtask test --suite memory-high` returned zero. `virtio-file` read all 33,554,432 bytes through 65,536 native VirtIO commands, with the expected full CRC-32 `6a64d240` and all guard sectors. An unauthorized request issued zero reads. The disposable read-only image was byte-identical after the test. The verified path begins with a supplied inode, so this evidence leaves named-file volume mounting open.

The four dedicated `ap-syscall` guests on qemu64 and max exercised private per-AP CR3, RSP0 and entry scratch. The 4-vCPU cases confirmed overlapping hardware syscall handlers on two APs, preservation of FS, GS and XMM state, and frame recovery. Normal production process scheduling remains on the BSP.

Separate clean builds matched the ISO `9a0296b7bb479e960b7f24d29f97c67c00edceb1aba3b36aab2d20c4b463810f`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693` and kernel ELF `32c01134cde1b4999e475eba262481cf9d61a46965d8059349b9b8c051bd6368`. See `target/bnix/team-native-file-ap-{host,qemu,repro}.log` in the `codex/team-root-directory-reader` worktree and [independent QA](coordination/agents/06-qa.md#q-643-native-32-mib-file-and-overlapping-ap-syscalls).

## M4 named root reads and common syscall entry

Clean archive `47632e4` passed 330 host cases and 148 distinct QEMU guests. `bash tools/qa/host-checks.sh`, `cargo xtask test` and `cargo xtask test --suite memory-high` returned zero. Both `virtio-volume` cases exited QEMU with status 33. The matched case resolved the name `report` through GPT, checkpoint 12, root directory, inode index and inode, then read 12 bytes spanning two physical fragments. Root search denial submitted zero commands. A missing name read only the directory. The CRC-valid aliased file extent was refused with zero fragment reads and an unchanged output buffer. Byte comparison verified that both disposable images remained unchanged.

The BSP kernel owner now binds to a verified hardware CPU slot. The BSP and isolated AP entry paths share the aligned scratch and register-frame layout. Both normal console profiles and dedicated AP syscall, VFS, IPC and nested IRQ profiles passed. Applications remain scheduled on the BSP in normal images.

The ISO `78273c0dd6a1370bd600a8604f4bc642a5ca5527c02f1ec3eb70b472848a61f3`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693` and kernel `4632716f2646628684341fa3ac7f6be43d2d7c7589fdd41a9edd32ed6088e997` matched across separate clean builds. Evidence is under `target/bnix/team-volume-native-{host,qemu,repro}.log` in the `codex/team-root-volume-native` worktree. Persistent mounting, mutable namespaces and production AP scheduling keep M4 open.

## M4 hardware AP ELF execution and interrupted root recovery

The clean candidate `360d2f3` passed 156 distinct q35/TCG OVMF guests, including the separate high-memory case. Four `ap-elf` guests verified real archived ELF execution on a registered AP. Four `ap-elf-wake` guests ran two separate roots on the same AP, acknowledged two fixed-vector interrupts and rejected an earlier generation before reclamation. Both used qemu64 and max at 2 and 4 vCPUs. The shared verifier now requires the exact CPU registry marker before SMP readiness. Normal interactive production process scheduling remains on the BSP.

The clean source with the host-only module harness fix `3fdef0b` passed all 358 host checks. The original invocation compiled the CPU registry file as a crate root and failed because its types have module-local visibility. The corrected harness loads that file as a child module and preserves the existing compiler and lock checks. Two clean builds produced ISO `a355190700ea79e64615d772a6cf5702c0a04a03d1e9c2ca033d95752d9c2621`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693` and kernel `d7795c61d2787f3031774b03b4bcd8561aa17f074a451f781b5a3370f7184c29`.

The native interruption suite passed two healthy controls and eight distinct interruption/reopen pairs on disposable regular-file images. Interruption before or during the root write and before its flush retained generation 12 with no changed sectors. After the root flush and before the final checkpoint flush, generation 12 remained selected and only LBA 91 had changed. After the final flush, the fresh read-only guest verified generation 13 and exactly LBAs 64 and 91 changed, even though the commit guest received no successful reply. All interrupted commits exited 35 and all fresh reopens exited 33. The verified model is a staged NBD backend with completed flushes. Physical power loss and named-file replacement interruption remain separate scopes.

The host checker verified every indexed file and directory in a 1,000-file, 40-child-directory tree and refused overlapping extents across unrelated directories. The portable replacement stages bounded data and metadata before checkpoint publication. Production mounts, mutable path operations and SMP scheduling keep M4 open. See `target/bnix/team-durability-{host-fixed,qemu,crash,repro}.log` in `codex/team-root-durability` and the [independent crash evidence](coordination/agents/06-qa.md#q-646-native-checkpoint-interruption-and-read-only-reopen).

## M4 native namespace inventory, file replacement and AP IRQ recovery

The clean candidate `9e3f49c` passed 358 host checks and 169 distinct q35/TCG OVMF guests, including high memory. The positive inventory guest checked 1,000 files and 41 directories including the root, verified all 1,166 owned blocks, then read one correct byte from a nested file through actual VirtIO. The negative guest rejected a CRC-valid overlapping sibling leaf before reading any file payload. Both complete disposable images remained identical.

The replacement guest wrote the new `report` data, inode, index and root, flushed, wrote the inactive checkpoint and flushed again. Fresh QEMU reopened the same image read-only and verified all 700 bytes at generation 13. The host checked the entire image, with changes confined to absolute LBAs 64 and 78–82. Both earlier physical trees remained intact. A separate pinned-reservation exhaustion guest returned Full before submitting writes or flushes and did not change the backing image. This verifies controlled reservation exhaustion with protected snapshots. Normal persistent mounts, user-visible file mutations and the replacement interruption matrix remain separate integration work.

Four guests verified an exact AP user-mode invalid-instruction fault, a guarded exception frame, acknowledged teardown and a successful archived ELF on the same AP afterward. Four more executed real AP-local timer interrupts, acknowledged both EOIs and resumed the same Ring 3 task with preserved register state. Both used qemu64 and max at 2 and 4 vCPUs. Ordinary process scheduling remains on the BSP.

Two clean builds produced identical ISO `b5955611e37757886574273e0692943ce83ebcb42cea9f26992a72c6359fcce1`, initramfs `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693` and kernel `029066a925bf214af6d4aa3dcc044a26f9cf352e764bdf4e2bb77db5cece72a1`. See `target/bnix/team-native-namespace-{host,qemu,repro}.log` in `codex/team-root-native-namespace`.

## Experimental checkpoint integrity finding

Q-650 reproduced a version-zero checkpoint integrity weakness on `b245a15`. Two different, correctly encoded `BNIXVOL0` roots at the same location with the same record layout had different inner IEEE CRC-32 values and the same complete-sector IEEE CRC-32. The stored inner CRC forms a fixed residue with its own message. A checkpoint therefore could accept the other root without detecting that substitution. The existing recovery and interruption evidence applies to the tested sector transitions and payload checks. It does not establish association for arbitrary valid same-layout roots.

The December 20 M4 candidate uses checkpoint version 1 with Castagnoli CRC-32C for the outer root binding. The typed data and record-header checks remain IEEE. Native read-only alternate-root fallback and legacy refusal passed, as did eight interrupted commit/read-only restart pairs. Production mounting remains disabled. See [M4 integration](M4_RESUME_AND_INTEGRATION.md) and the [current checkpoint](checkpoints/2026-12-20.md).

## Workspace lockfile regression

P-410 added a path dependency from `bnix-virtio-pci` to `bnix-virtio-block`. Integration regenerated `Cargo.lock`, but the specialist branch retained the previous dependency graph, so `a4954de` and `81aa6de` failed the host CI step with Cargo exit 101. Platform repaired the missing edge at `926520e` without changing package versions. Independent QA checked 16 captured local and remote refs representing 12 unique snapshots. Only the two captured platform tips failed; the repaired snapshot passed on pinned Cargo 1.88.0. The platform worker also replayed its complete locked CI host step from an archive. [Failed GitHub Actions run](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49895823109) · [QA evidence](coordination/agents/06-qa.md)

CI now checks lockfile resolution before linting. The repository-local pre-push hook validates the exact outgoing Git snapshots, including branches whose working files have uncommitted fixes. The installed hook rejected `81aa6de` with exit 101 and accepted `926520e` with exit zero. See [TESTING.md](TESTING.md) for the repository-local setup and standalone check.

The repair passed the complete [platform workflow](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49897535559). The new dedicated lockfile and existing lint/test steps both passed on [platform](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49898390142) and [main](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49898391079).

## M3 production supervisor and serial shell

- Integration `629332a` launched a separate archived ELF under the ordinary process owner and reaped it after releasing its root. The clean archive passed strict Clippy, 168 host cases (including independent QA fixtures and Python tests), the default QEMU matrix and `memory-high` with 62 distinct VM cases. The 6 GiB guest still wrote and read back the allocated frame above 4 GiB. The case logs are indexed by `target/bnix/team-supervisor-{host,qemu}.log` and `target/bnix/team-supervisor-clean-path.txt`.
- Integration `d0f95d8` attached an interactive shell to COM1. Both lead `cargo xtask test --suite production` guests passed on q35/TCG/OVMF, one vCPU, 256 MiB, `qemu64` and `max`. Both copied 27 real UART bytes, handled three commands, and reaped shell status 23 exactly once. The logs reported 67 and 49 idle ticks and recovered both roots before `BNIX_BOOT_OK`. The release ISO SHA-256 was `573d88b22335150e989d8ecae58fdd2878d6974a6be8f5f293445a6b8cd81e9a`. See `target/bnix/team-interactive-production.log` and `target/bnix/normal/production-{qemu64,max}.serial.log`.
- Independent Q-616 observed a successful interactive guest with zero foreground timer preemptions. This exposed an overconstrained host verdict. The production check now accepts any measured foreground preemption count, while requiring positive idle IRQ progress, a truly blocked parent wait, all input bytes, the exit status and frame recovery. CPU-bound preemption retains its separate positive assertion in `scheduler`.
- Q-617 independently replayed `0ca645d`. Both `nested-syscall` guests exited 33 with two consecutive supervisor IRQs on guarded RSP0, the original process CR3, masked IF, clear AC and intact guest register sentinels. The production ELF omitted the recorder and probe, and both ordinary interactive guests passed. The working evidence is in `target/bnix/qa/q617-*` and [the QA handoff](coordination/agents/06-qa.md).

## M3 native command execution and PIT preemption

The initramfs contains the separate freestanding ELF64 `/bin/shell` and `/sbin/init`. A userspace runtime provides bounded native console output and exit. The shell runs bounded `help`, `echo`, and `exit` commands via `-c`. The five guest invocations emitted real output, returned 0, 0, 37, 127 and 2, and restored 53,415 frames. `cargo xtask test --suite shell` exited zero. See `target/bnix/shell/shell-256m.serial.log`.

The scheduler VM uses real PIT IRQ0 ticks to switch across 16 simultaneously resident independent address spaces. The owner copies the whole CPL3 interrupt and general-register frame off the shared interrupt stack, saves x87/SSE and FS/GS, restores the kernel root and selects another continuation from a bounded FIFO. An independent review found that CPL3 AC survives the interrupt boundary. The fix clears it before supervisor execution while preserving the user's saved flags. The integrated guard refuses a preemption with missing context pointers. See [the QA handoff](coordination/agents/06-qa.md).

`cargo xtask test --suite scheduler` passed on QEMU `max`, q35/TCG, OVMF, 256 MiB and one vCPU with SMEP and SMAP. One integrated run observed 865 hardware preemptions with a minimum of 14 for each task, one attributed CPL3 #UD, 15 native exits, and recovery of all 54,422 frames. QEMU exited 33. See `target/bnix/scheduler/scheduler-256m.serial.log`.

The integration passed 82 host tests, format and bare-metal Clippy checks, a clean-source reproduction of the ISO, initramfs and kernel hashes, and 45 distinct QEMU cases from `cargo xtask test` plus `cargo xtask test --suite memory-high`. See [the integration record](coordination/INTEGRATION.md) and `target/bnix/team-six-qemu.log`.

## M3 deadline and idle wakeup

`cargo xtask test --suite wakeup` exercised two guest profiles under QEMU `max`, 256 MiB and one vCPU. One suspended a user context while an independent sibling made progress. The other parked both contexts and waited for PIT IRQ0 on the BSP using a contiguous `sti; hlt; cli` sequence. Both rejected early wakes and resumed the saved contexts at the serviced-tick deadline. Both focused runs exited 33 and restored 54,423 and 54,413 frames. See `target/bnix/deadline/`, `target/bnix/idle-wake/`, and [independent QA](coordination/agents/06-qa.md).

The wakeup integration passed 100 host tests and 47 distinct QEMU cases including physical readback above 4 GiB. See `target/bnix/team-wake-{host,qemu}.log`.

## M3 native sleep and normal scheduler ownership

The experimental sleep path saves the full IRET/GPR frame at syscall suspension and restores it after the deadline. A process with a bad return RSP terminates before it can park. Ordinary images retain ENOSYS for this call. `cargo xtask test --suite sleep`, `cargo xtask test --suite syscalls`, and `cargo xtask test --suite scheduler` all exited zero after the merge. See `target/bnix/team-sleep-qemu.log`.

Normal images now load `/sbin/init` into the production scheduler owner after PIT setup. The guarded IRQ path clears live AC without requiring CLAC. Each guest at 256 MiB recorded one serviced user-timer preemption, completed init, and recovered its frames. The `max` guest reported active SMEP and SMAP. `cargo xtask test --suite production` exited zero after the host stopped both ready guests. See `target/bnix/normal/production-{qemu64,max}.serial.log`.

The combined production checkpoint passed 117 host tests, including two independent QA cases, and strict Clippy. A clean rebuild of `20f3f5b` reproduced all three checksums. Normal ISO SHA-256 is `5fc34337cdeffe5473408b590fe1456b0ae63304f8a2bbe0e15798fd36b4bc6b`. See `target/bnix/team-production-{host,repro}.log`.

The combined `cargo xtask test` and `cargo xtask test --suite memory-high` exited zero across 50 distinct QEMU cases. The 6 GiB VM verified a physical frame above 4 GiB. [GitHub kernel CI](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49874131131) passed for `20f3f5b`.

## M3 scheduler-owned child outcomes

The VM scheduler owns the task root and a separate bounded PID record. It destroys the child's private root before publishing exit or fault status. The process table authorizes only the parent to consume the recorded status, adopts orphaned children into init, and allocates a new PID when it reuses a process slot. The experimental wait call brings that behavior from Ring 3, parking the waiting parent until a child result becomes available.

`cargo xtask test --suite lifecycle` and `cargo xtask test --suite wait` passed under both `qemu64` and `max` at 256 MiB and one vCPU. The real parent parked twice, resumed with normal and fault status, and rejected foreign, duplicate and zero-PID waits. Both returned QEMU exit 33. The current wait case recovered 53,379 and 54,405 frames. The ordinary syscall and production profiles also passed. See `target/bnix/team-wait-{host,qemu}.log` and the [QA handoff](coordination/agents/06-qa.md).

## M3 COM1 input and single-message IPC

`cargo xtask test --suite console-read` passed on both CPU models. The host injected ASCII `AZ` only after the Ring 3 reader was suspended and an independent sibling made progress. The guest verified both reads, a pending byte preserved through six invalid requests, and recovery of 53,398 and 54,424 frames. The independent replay also verified a bounded failure when the host supplied no input.

`cargo xtask test --suite ipc` passed on both CPU models with 53,374 and 54,400 frames restored. A scheduler-owned mailbox allowed two real processes to exchange two copied messages. It preserved a queued message after a full send, a short receive and invalid requests, rejected a foreign endpoint, and woke a parked receiver after peer exit. Both focused suites returned QEMU exit 33 for all four guest profiles. All 134 Rust host tests passed on the combined branch. See `target/bnix/team-input-ipc-{host,qemu}.log` and [the independent QA handoff](coordination/agents/06-qa.md).

The complete local regression passed 58 distinct QEMU cases on `9cc44c8`, including readback above 4 GiB. Rebuilding a clean Git archive matched the ISO, initramfs and kernel hashes. The normal ISO SHA-256 is `8df78207f15ae5e4838dfeb7a5c59af0b1f274f895d0999029e30dbc79d1309f`. See `target/bnix/team-input-ipc-repro.log` and [kernel CI](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49879036549).

## M3 ELF spawn from initramfs

The first native spawn profile snapshots a checked user pathname, resolves it in the validated archive, loads the actual ELF, and publishes a child PID only after admission. Both QEMU CPU profiles ran the archived shell and init as separate children. The parent observed PIDs 3 and 4 and waited for statuses 2 and 0. Missing or malformed paths, an unreadable pointer and exhausted admission were rejected, and all pages returned. The combined `spawn`, `wait` and normal `production` suites exited zero. Independent QA repeated spawn on both CPU models. See `target/bnix/team-spawn-qemu.log` and the [QA handoff](coordination/agents/06-qa.md).

The follow-up snapshot profile executes a real `/bin/shell -c` command from user-supplied arguments and reaps status zero. The lead's `qemu64` and `max` runs returned 33 and restored 53,372 and 54,398 frames. Three pointer failures, three limit failures and an embedded NUL are rejected before admission consumes a PID. The integrated run passed 145 host tests, including two independent QA cases. The first integrated run exposed QA's old VirtIO queue constructor after P-409 changed the reservation API. The fixture now supplies non-overlapping ring addresses and reruns the same known-answer request. See `target/bnix/team-argv-{host,qemu}.log`.

`cargo xtask test` and `cargo xtask test --suite memory-high` both exited zero. They covered 62 distinct guest cases, including the expected malformed-initramfs refusals and readback at physical address `0x100001000` in the 6 GiB guest. Six focused cases were repeated in the same transcript. All artifacts matched a clean-source build of `faed069`. Normal ISO SHA-256 is `bcec7333c0c5c4f9feadd643211b735c3a97934dbda5cb43dbab45422ca5850f`. See `target/bnix/team-argv-repro.log` and [kernel CI](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49883340177).

## M3 synchronous extended state

The HAL initializes kernel-owned FS/GS selectors and gates FSGSBASE through CPUID. The synchronous Ring 3 transition resets legacy state for each new context, preserves it across returning syscalls, and restores the owner after an exit or user fault. XSAVE and AVX remain disabled. The first VM run exposed inherited Limine selectors referencing the retired GDT. The HAL now initializes its selectors and bases before first user entry. See [ADR 012](DECISIONS.md#adr-012--eager-legacy-state-isolation-at-the-synchronous-ring-3-boundary).

`cargo xtask test --suite extended-state` exited zero. Both 256 MiB OVMF/q35 TCG one-vCPU cases required a CPL3 #UD with selector `0x23` followed by exact recovery. `qemu64` restored 53,415 frames with FSGSBASE disabled. `max` restored 54,441 frames with FSGSBASE, SMEP and SMAP enabled. See `target/bnix/extended-state/*.serial.log` and `target/bnix/team-combined-qemu.log`.

The production 256 MiB, one-vCPU ISO ran native init and reached `BNIX_BOOT_OK` before an external timeout returned 124. A clean Git archive of `ae82e1c` rebuilt in a separate source directory and matched the ISO, initramfs, and kernel hashes. The normal ISO hash is `aea12af8f047ed5932eb207aa02b8382ae141e711e6eb585bc9a24be904d39f0`. See `target/bnix/team-production.log`, `target/bnix/team-repro.log`, and `target/bnix/team-sha256.txt`.

Formatting, strict host and bare-metal Clippy, and 45 host tests passed on the integrated branch. Those tests include 10 renderer cases, 9 GPT cases and 4 experimental GUI framing cases. See `target/bnix/team-final-host.log` and the [component records](coordination/INTEGRATION.md).

`cargo xtask test` and `cargo xtask test --suite memory-high` both exited zero. The combined regression passed 43 distinct cases across 256 MiB, 1 GiB and 6 GiB, with debug exit 33 for 36 cases and expected exit 35 for seven malformed initramfs cases. The 6 GiB VM read back `0xface4badf00dcafe` from physical frame `0x100001000`. See `target/bnix/team-combined-qemu.log` and the [kernel CI run](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49864714927).

## M3 read-only initramfs and native init

The Limine boot contract now requires one bounded archive module. The kernel checks its page-rounded physical range against the memory map and kernel image, keeps those frames reserved, and reads back the supervisor R/NX leaves before switching CR3. `bnix-initramfs` checks the CRC, complete records, canonical paths, ordering, and uniqueness before exposing immutable slices. The normal image packages the separately linked native `/sbin/init` and passes its bytes to the existing static ELF64 loader.

Formatting, strict Clippy for the host crates, normal and VM-test kernels, and native init exited 0. `cargo test --locked -p bnix-initramfs -p bnix-elf -p bnix-memory -p xtask` passed 21 tests. The first host test run rejected the older runner fixtures because they lacked the new mandatory init markers. The fixtures now model those markers and check that missing init evidence fails the host verdict.

`cargo xtask test --suite initramfs` exited 0. One 256 MiB, one-vCPU q35/TCG OVMF VM enabled SMEP/SMAP, emitted init's native console message, recovered the process frames, and returned QEMU exit 33. Seven altered ISOs returned expected exit 35 with case-specific diagnostics and without starting init or emitting boot readiness. Logs are in `target/bnix/initramfs/` and `target/bnix/m3-initramfs-focused.log`.

`cargo xtask image` exited 0. The production 256 MiB one-vCPU VM emitted `BNIX_INITRAMFS_READY`, `init: native userspace started`, `BNIX_INIT_READY`, and `BNIX_BOOT_OK`. The external timeout ended the idle VM with exit 124. `readelf -h -l -W` identifies init as a static x86-64 ELF64 EXEC. The ISO SHA-256 is `bc2ea38a26e218e80a6e3f6bbf4ccd62aad298602b1dbe55e0b895190b8865dc`. The archive SHA-256 is `db3e77a70b43b3d81dd1646fd09f82a746d6a0172aea3bcdb6cb982c649d4bf4`. The kernel ELF SHA-256 is `6936d20a7a174a89ea7ba4c51be584f6886a878b5d9de4ecf4f66cdfb9a9b601`. See `target/bnix/m3-initramfs-normal.log`, `target/bnix/m3-initramfs-readelf.log`, and `target/bnix/m3-initramfs-sha256.txt`.

A clean staged Git archive built from a separate WSL source directory with the same verified inputs. `sha256sum -c` matched the ISO, archive and kernel. See `target/bnix/m3-initramfs-repro.log`.

The full `cargo xtask test` and `cargo xtask test --suite memory-high` regression exited 0 on Ubuntu 24.04 under WSL2. All 41 QEMU cases passed across 256 MiB, 1 GiB, and 6 GiB. Thirty-four returned QEMU exit 33 and seven planned initramfs refusals returned 35. The 6 GiB VM verified write and readback at physical frame `0x100001000`. The ELF and native syscall regressions recovered 53,401 and 53,410 frames respectively. See `target/bnix/m3-initramfs-regression.log`.

## M3 static ELF64 and initial stack

`crates/bnix-elf` validates static little-endian x86-64 `ET_EXEC` images before allocation. The loader checks headers, file and virtual ranges, page alignment congruence, segment-page overlap, stack collision, W^X, mapped-page budget, and entry in file-backed executable bytes. The process mapper initializes the file bytes in writable NX pages, keeps BSS and padding zero, then installs final segment permissions. Failed mapping consumes the incomplete root through the existing teardown path.

`kernel/src/process/elf.rs` builds a 16-byte-aligned guarded RW/NX stack with `argc`, `argv`, `envp`, and the native auxiliary vector. The boot image embeds a separately linked freestanding Rust ELF built by the pinned toolchain from `userspace/elf-probe/`. Its Ring 3 code checks the loaded data, two BSS pages, arguments, environment, and auxiliary entries before exiting through the native syscall ABI.

`cargo test --locked -p bnix-elf -p bnix-memory -p xtask` passed 18 host tests. Host Clippy and Clippy for both kernel configurations passed with warnings denied. `cargo xtask test --suite elf` passed a 256 MiB, one-vCPU q35/TCG OVMF VM with SMEP/SMAP and QEMU exit 33. The VM verified two successful ELF executions after boot, rejected 11 malformed images and an argument containing NUL, and recovered its exact frame budget after forced OOM following the first loaded segment. See `target/bnix/elf/elf-256m.serial.log` and `target/bnix/m3-elf-focused.log`.

The normal 256 MiB ISO emitted the ELF probe marker and `BNIX_BOOT_OK`. The external timeout returned 124 after the kernel idled. `readelf -h -l -W` identified the user file as static ELF64 x86-64 EXEC with entry `0x410000`, separate RX, R/NX and RW/NX segments, and an NX stack request. The normal ISO SHA-256 is `2106b45d73cfbbe93d32e40e22e3cb8f42f4991d2d1eb2f0a44e7a659ec3fc8c`. The kernel ELF SHA-256 is `54d9eb3414c18a100656cefe05d3a7e7bc979e291792f83a1c13e3a65f570e0b`. See `target/bnix/m3-static-elf-normal.log` and `target/bnix/m3-static-elf-readelf.log`.

The first fixture build failed because the inline assembly section declaration did not quote its attributes correctly. The declaration was corrected before the focused run. The full `cargo xtask test` and separate `cargo xtask test --suite memory-high` exited 0 on Ubuntu 24.04 WSL2. All 33 cases returned QEMU exit 33. The ELF case restored 53,418 free frames. The 6 GiB case confirmed readback at physical frame `0x100001000`. See `target/bnix/m3-static-elf-validation.log`.

## M3 native syscalls and process teardown baseline

At this checkpoint the normal boot image executed one fixed Ring 3 process that issued native `exit`. The syscall VM tests bounded COM1 writes through checked copies, valid cross-page reads, five invalid pointer cases, an oversized length, an invalid handle, and an unsupported call. The user test checks preserved registers and flags on return. The kernel rejects a noncanonical return RSP and handles hardware `#PF` and `#UD` as process-local outcomes. An independently allocated sibling exits successfully after those faults.

The first focused run exited QEMU with 33, but the host verdict used the wrong expected CR2 for the unmapped page. The test now requires observed CR2 `0x602000` and has a host regression for hardware privilege and frame recovery evidence.

`cargo fmt --all -- --check`, host and kernel Clippy with warnings denied, `cargo test --locked -p bnix-memory -p xtask`, and `cargo xtask image` exited 0. All 15 host tests passed. The normal ISO SHA-256 is `beee2b0cd4cbb25f8f83fde65b306906a64dd75b487c4b07a64e8c1e7a0ec332` and ELF SHA-256 is `d1cae92f8f8605b761aac5efeac6dd26cfcfc3f4897a574ddf7d1b0efeff624a`. The normal 256 MiB VM emitted `BNIX_NATIVE_READY` and `BNIX_BOOT_OK`, and the external timeout returned 124. Its ELF contains the native entry and excludes the private VM gate. See `target/bnix/m3-native-normal.log`.

`cargo xtask test --suite syscalls` exited 0 with QEMU exit 33, one vCPU, 256 MiB, and SMEP and SMAP active. Serial verification required the native call results, CPL3 `#PF` with error `0x04` and CR2 `0x602000`, CPL3 `#UD`, invalid-return cleanup, sibling exit 23, and exact frame accounting after 1,000 exit cycles and partial setup rollback. See `target/bnix/syscalls/syscalls-256m.serial.log`.

`cargo xtask test` and `cargo xtask test --suite memory-high` exited 0 under Ubuntu 24.04 WSL2 with q35/TCG and OVMF. All 32 regression cases returned QEMU exit 33. The native case restored all 53,437 available frames. The separate 6 GiB case verified readback at physical frame `0x100001000`. The command transcript is `target/bnix/m3-native-validation.log`.

This baseline preceded checked ELF64 loading and construction of the native entry stack.

## M3 process address-space verification baseline

`kernel/src/memory/paging/space.rs` owns process roots and user frames, validates byte ranges and effective page permissions, and reclaims private mappings. The shared supervisor branches keep kernel code, stacks, and the physical direct map available. The BSP restores the kernel CR3 after each process probe or checked copy.

The two new 256 MiB, one-vCPU cases exercise real CR3 isolation. `address-spaces` interleaves three Ring 3 entries in two roots with independent data at the same virtual address. Kernel copies validate the whole range before touching memory, including cross-page writes to an absent or read-only second page, RX write rejection, overflow, and the upper user boundary. The case also checks that the surviving root stays readable after the other root is destroyed. `ring3-foreign` requires a user `#PF` with error `0x04` and CR2 `0x602000` when a second root reads a private page.

The `address-spaces` VM uses `qemu64,+smep,+smap`. Both protections are read back from CR4. Reuse tests require zero-filled data and exact frame recovery after 1,000 create/map/destroy cycles. The exhaustion phase checks that root allocation fails cleanly and an incomplete mapping publishes no leaf and returns its provisional frames.

On Ubuntu 24.04 under WSL2 with q35/TCG and OVMF, `cargo xtask test` and `cargo xtask test --suite memory-high` exited 0. All 31 cases returned QEMU exit 33. The process test logged roots `0x118000` and `0x119000` with kernel root `0x3000`, retained exactly 53,431 free frames after teardown and exhaustion, and restored the full baseline after each cycle. The 6 GiB case again verified data readback at physical frame `0x100001000`. The new serial logs are `target/bnix/address-spaces/address-spaces.serial.log` and `target/bnix/ring3-foreign/ring3-foreign.serial.log`.

`cargo fmt --all -- --check`, Clippy with warnings denied for both kernel profiles and the host crates, `cargo test --locked -p bnix-memory -p xtask`, and `cargo xtask image` exited 0. The host suites passed 14 tests. Normal ISO SHA-256 is `cbb6ef00399ef164eba172d4bdce987da45e159f7af539e4f0a28eed50479a51`. ELF SHA-256 is `7ce7f09cb9711109c0c3c5f1226c7060d480479cf89ba2f614723a79e124af02`. The normal 256 MiB VM reached `BNIX_BOOT_OK` before its external timeout returned 124. Its ELF excludes the private test gate. See `target/bnix/m3-address-spaces-validation.log` and `target/bnix/m3-address-spaces-normal.log`.

This baseline preceded native syscall entry and synchronous process fault handling.

## M3 Ring 3 hardware boundary baseline

The private VM probe uses the existing TSS.RSP0 and user GDT selectors. Its low-half code becomes RX only after removing the writable direct alias. Its stack stays RW/NX with an unmapped lower guard. The successful case entered from CS `0x23` twice on RSP0, returned to the user code through IRETQ, then restored the original BSP stack and the physical frame count.

The 256 MiB one-vCPU cases observed page fault errors `0x05` and `0x07` on attempted user read and write at supervisor address `0xffffffff80024000`, page fault error `0x15` with RIP and CR2 at the user NX stack `0x402000`, and general protection error `0x00` on user CLI. Each fault had CS `0x23` and a frame on RSP0. The runner requires one matching hardware exception before accepting each case.

`cargo fmt --all -- --check`, Clippy with warnings denied for host crates and both kernel profiles, `cargo test --locked -p bnix-memory -p xtask`, and `cargo xtask image` exited 0 on Ubuntu 24.04 under WSL2. All 13 host tests passed. Normal ISO SHA-256 is `84cabaa88416786a9a3e934e6d693c287a70d13867d9d63195ff47e5f607d72c`. ELF SHA-256 is `8df4a80d5f5bd6d0d65124e881bca97575da0a24b741ac3be43236008b84db3c`.

`cargo xtask test` and `cargo xtask test --suite memory-high` exited 0. All 29 QEMU cases returned 33, including the five new Ring 3 cases, the previous boot, exception, memory, paging, and heap cases, and verified readback from physical frame `0x100001000` in the 6 GiB VM.

The normal 256 MiB VM emitted `BNIX_BOOT_OK` and idled until its external timeout returned 124. The normal ELF symbol table excludes the private probe entry and payload. Verification output is in `target/bnix/m3-ring3-validation.log`, `target/bnix/m3-normal-256m.log`, and the `target/bnix/ring3*` case directories.

This baseline preceded process-owned roots and checked user copies. It continues to serve as the initial privilege-boundary evidence.

## M2 kernel heap evidence

The 256 KiB supervisor heap starts at `0xffff_fe80_0000_0000` and uses guarded RW/NX mappings. A buddy allocator with external metadata serves Rust `Layout` requests, coalesces blocks, and tracks live bytes, allocation count, and peak bytes.

The 256 MiB `cargo xtask test --suite heap` case completed 10,000 varied allocation cycles, checked overlap and payloads, reached full exhaustion, rejected a fragmented allocation, and recovered a single zeroed 256 KiB block. QEMU returned 33. Final accounting reported zero live bytes, zero live allocations, and a 262,144-byte peak. See `target/bnix/heap/heap-256m.serial.log`.

Formatting, Clippy with warnings denied for host and both kernel profiles, and all 12 host tests passed. A separate-source build matched the normal ISO SHA-256 `4a2f5cbd507ef018565edcd057d7f4366383e22f871c4bb6fc797a3743a699a3` and the ELF SHA-256 `00673fa8086a5212069263b2b3d0847ad9278f2bac29012612bf9a2dab3b689b`. See `target/bnix/heap-validation.log` and `target/bnix/heap-repro.log`.

The production image booted at 256 MiB with one vCPU and emitted `BNIX_HEAP_READY` and `BNIX_BOOT_OK`. It ran until the external timeout returned 124. See `target/bnix/heap-normal-256m.log`.

`cargo xtask test` and `cargo xtask test --suite memory-high` passed all 24 QEMU cases on the configuration below. Each case returned 33 and both host commands returned zero. The paging operations profile checked heap page permissions, absent aliases and guards, and recovery after failure partway through a range mapping. The 6144 MiB profile rejected a duplicate free, recovered from frame exhaustion, and wrote and read back `0xface4badf00dcafe` at physical frame `0x100001000`. The minimum verified VM size is 256 MiB. Next is the first M3 privilege-boundary test, a controlled Ring 3 transition and return through a kernel-owned entry point.

## M2 guarded stacks baseline

The kernel enters Rust on its own 64 KiB BSP stack and leaves the Limine stack unmapped in the new root. The BSP, RSP0, double fault, NMI, and machine-check stacks have one unmapped lower page each. Boot verifies the five guards and the RW/NX stack mappings before switching roots.

`cargo xtask test --suite exceptions` passed four QEMU cases, including a push into the BSP guard that faulted at `0xffffffff8000fff8` in the armed range `0xffffffff8000f000..0xffffffff80010000`. The processor delivered double fault with error code zero on IST1 and the host accepted QEMU exit 33. The case writes its serial log to `target/bnix/stack-guard/stack-guard.serial.log`.

Formatting and Clippy passed for host, bare-metal, and VM-test profiles. `cargo test --locked -p bnix-memory -p xtask` passed 10 tests. `cargo xtask test` and `cargo xtask test --suite memory-high` passed 23 QEMU cases in total, each with exit 33, on the WSL2, q35/TCG, and OVMF configuration described below. `cargo xtask image` rebuilt the normal ISO and ELF with identical checksums in a separate source directory. The normal ISO SHA-256 is `991a6859c12c307c1db241d6d1e4380e4baa29e693a28e27c392761577c77f52`. The ELF SHA-256 is `82089c4ed490c4839f5a49afc9a315a3662e310707b74e193956ab5d17762969`. See `target/bnix/stack-validation.log` for commands and host output.

## M2 kernel paging baseline

This baseline preceded the guarded stack switch. The BSP loaded a new PML4 built from allocator frames, preserved the Limine stack mapping, and used local TLB invalidation. Current page permissions and the managed virtual window are documented in [ARCHITECTURE.md](ARCHITECTURE.md).

| Command or check | Observed result |
|---|---|
| `cargo fmt --all -- --check`, Clippy with warnings denied, and `cargo test --locked -p bnix-memory -p xtask` | Exit 0. Nine host tests passed. |
| `cargo xtask test --suite paging` | Five QEMU cases passed with exit 33. The operations case confirmed reads/writes, execution after RW to RX, W^X rejection, unmap, empty-table reclamation, and allocation rollback. |
| `cargo xtask test` and `cargo xtask test --suite memory-high` | 22/22 QEMU cases passed. The 6144 MiB case allocated physical frame `0x100001000` and read back the written value through the kernel-owned HHDM. |
| Hardware protection faults | NX fetch reported `0x11`, supervisor write to RX reported `0x03`, read after unmap reported `0x00`, and write through the removed direct alias reported `0x02`. All matched the armed CR2 address. |
| Production `cargo xtask run --memory 256 --cpus 1` | Serial showed CR3 change `0xe38c000` to `0x3000`, NXE/WP enabled, two timer interrupts, and `BNIX_BOOT_OK`. The external timeout ended the idle VM with 124. |
| `cargo xtask image` and `sha256sum -c` | Repeated builds and a clean archive built in a separate source directory produced identical ISO and ELF hashes. |

Normal ISO SHA-256 is `fd64d52b41b5076a71544523cc4860aa1a85305f255b42ffcdc043f6d7ceec0a`. ELF SHA-256 is `f84ab586cf7c9d2f18706ca254aafee787d1ea5b6e872033b8c678ce2889c79b`. Local evidence is in `target/bnix/paging-verification.log`, `target/bnix/paging-normal-256m.log`, and the `target/bnix/paging*` case directories.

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

M1 used the initial Limine mappings. The current production kernel runs on the BSP with its own page hierarchy and a temporary PIC/PIT probe. ACPI tables, APIC, production userspace, physical hardware, and project licensing remain open. See [LEGACY_AUDIT.md](LEGACY_AUDIT.md) for the preserved legacy baseline.
