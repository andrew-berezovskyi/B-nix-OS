# Task board

## Capacity hold

All three specialists finished. No active assignments. [Read the owner pause record](../checkpoints/2026-12-30.md#capacity-pause) before reopening this board. After space is available and work is authorized, use the [Kernel, Platform and QA handoffs](agents/2026-12-30-m4-stop.md) for live receiver ownership, combined writes and FLUSH evidence respectively. Keep timing-sensitive VM work serialized.

## December 30

[Current handoff](../checkpoints/2026-12-30.md#exact-review-evidence-at-9f5936f). Check host capacity first. Review [the native pair cause branch](../checkpoints/2026-12-30.md#native-precommit-cause-and-integration-gate) and [the critical path](../checkpoints/2026-12-30.md#release-conditions-after-the-readback-review). The earlier `codex/m4-dec30-sealed-readback` stack is distinct from the integration prefix. Retain [the failed restart](../checkpoints/2026-12-30.md#restart-incident-at-the-second-commit) and keep subsequent work separate from the accepted integration prefix. QA should compare the failing writer's trace and frozen image with new CI evidence before time-sensitive local runs.

[Candidate and gates](../checkpoints/2026-12-30.md). Kernel owns the transition from the [two directed invalidations](../checkpoints/2026-12-30.md#published-integration-and-active-review) to a full holder barrier before AP dispatch. Require exact join before reuse. Platform owns physical readback after each successful barrier and the combined-volume write gate. Keep 0x43 read-only until independent transport and recovery checks pass. QA owns independent traces and negative controls. Lead serializes VM runs and publishes exact validated commits. Preserve the archived December 29 handoff outside the stack.

## Previous work

[Return ownership and remount capacity](../checkpoints/2026-12-29.md#return-ownership-and-remount-capacity). Lead owns root edits and integration. Kernel owns the ELF edit boundary against execution loans. Platform owns nested shrink and rename. QA owns file-write admission and independent incident analysis. Serialize guest timing runs.

[Slot retirement and split root](../checkpoints/2026-12-29.md#slot-retirement-and-split-root). Lead owns service identity lookup and serial guest verification. Kernel owns the close-to-inspection gap. Platform checks retained directory generations. QA binds each export to its own manifest and reviews slot reuse. Leave ordinary AP entry and combined write admission disabled.

[Service ownership](../checkpoints/2026-12-29.md#reducer-and-service-ownership) follows the 21f2acf promotion. Lead owns the disjoint archive service rows and native regression. Kernel narrows root retirement to one slot. Platform checks the report stage and checkpoint gates. QA verifies lifecycle rejection and exact boot evidence. Keep VM runs serial.

Latest [drain checks](../checkpoints/2026-12-29.md#completion-delivery-and-barriers) follow integration at 76c2265. Lead runs the exact combined export. Kernel reviews the watchdog IRQ and dispatch close. Platform isolates native snapshot retirement. QA audits transport counts and recovery images. Earlier allocations below are historical.

[Active candidate work](../checkpoints/2026-12-29.md#completion-delivery-and-barriers) covers exact publication phases (lead), the linked two-owner return test (Kernel), failed sync ownership (Platform) and process heap class validation (QA). Preserve all prior evidence. Require native dispatch, storage and failure/reopen suites before acceptance.

Current [repeat wake checkpoint](../checkpoints/2026-12-29.md#repeat-wake-handoff). Lead owns BSP/AP rendezvous and guard runner. Kernel separates child destination from parent execution. Platform checks both prospective data sectors without device writes. QA verifies owned return, guest receipts and fresh media independently. Serialize VM suites.

Integration reached e81be41. See the [current handoff](../checkpoints/2026-12-29.md#dispatch-and-storage-handoff). Kernel owns AP idle and context entry. Platform owns bounded read-only placement. QA checks root withdrawal, guest returns and exact storage images. The lead owns IPC close, shutdown preflight, integration and guard verdicts. Pair the verdict with the matching kernel before publication.

See the [December 29 dependency list](../checkpoints/2026-12-29.md#dependencies) for active Kernel, Platform, QA and integration work. Serialize timed storage guests and preserve the main approval gate.

Kernel must verify the parked secondary CPU handoff before ordinary process dispatch. Platform checks exact current and retained metadata, claims and scratch for the combined large fixture before adding any new writable scope. QA checks acknowledgment ordering, skip paths and retained raw images independently. Integration validates the [combined ownership candidates](../checkpoints/2026-12-29.md#dispatch-and-volume-ownership) in order. Keep the intermittent streaming barrier open. Never infer a native multi-page write path from portable image tests.

The starting baseline is `0d2d8b7`. M0–M3 are verified. Native M4 work and later portable preparation run in parallel under the [owner's execution plan](EXECUTION_PLAN.md). Milestone acceptance follows [the master specification](../SPEC.md) and [the M5 specification](../M5_DESKTOP_SPEC.md).

## December 20 M4 lane

The owner resumed M4 from `fda17bd`; unrelated higher-level features are deferred. The lead owns `codex/m4-dec20-integration`. Preserve the owner review gate before main merge. See the [current checkpoint](../checkpoints/2026-12-20.md).

### Current rotation and critical path

The current integration baseline is the independently reproduced, green `23db4d5` checkpoint. Three specialist slots are available concurrently. Each lane retains its own branch, focused logs, and acceptance handoff. The lead serializes general ABI, runner registration, and integration changes. Use a single active storage timing-sensitive VM workload when local contention could invalidate a verdict.

| Dependency | Current work and acceptance boundary | Next independent result |
| --- | --- | --- |
| Native scheduling and memory | Kernel: ordinary cooperative yield, balanced admission, active Run capacity and logical drain passed their focused regressions. Frame batch and ordinary page-table allocation caller verify exact allocation, IRQ-serialized physical owner verifies 26 ordinary/VM/fixture guests, per-context accounting `e50b866` verifies 18 guests, ordinary scoped root activation `a68dbcc` verifies 22 guests. | Private exact root/continuation lifetime identity, then shared CPU/root mapping ownership and IRQ-safe external operations before production multi-CPU placement, migration, IPC, TLS/FPU and IRQ stress. Retain the unresolved AP observation and do not repeat the interrupted diagnostic. |
| Existing-file COW | Platform: multi-page rename, partial range write and mounted descriptor adapter verified on host; separately scoped native fixed-range `e2fd20b` six actual commit/reopen/refusal and four lifecycle guests pass exact oracle. Portable root multi-page unlink `7c8add1` passes 183 host tests. | Portable bounded multi-page create and subsequent scalable mutable inventory, then larger separately admitted native volumes and bounded durable transactions. No general device authority follows from current fixtures. |
| Full-volume behavior and release | QA: ordinary full-volume, 42 healthy logical release guests and four deterministic ordinary pre-publication EIO/recovery guests pass, including exact failed state and immutable fresh restart. The initial EIO harness failure and measured range timeout remain retained. | Verified scoped PCI resource claim/retirement before general device/volume lifecycle and wider ordinary persistent services. Preserve exact original errors and physical teardown evidence. |
| Device and recovery | Lead: exact CI and clean build evidence for `23db4d5`; preserve the archived direct-file FLUSH failure and original deadlines. | General device/volume ownership and native recovery design, then exact controlled interruption and restart behavior on disposable media. |

The critical path runs through production shared-resource ownership and scalable ordinary persistent VFS. A green focused test or portable layer does not close either dependency. Integrate disjoint verified slices as they finish and assign the next feasible dependency without waiting for unrelated work. Reserve exact combined CI and owner review for each integration candidate and the final acceptance gate.

Resumed at owner's direction on December 21. See the [checkpoint and evening resumption record](../checkpoints/2026-12-21.md) for exact refs and outcomes. Verified ordinary ownership prerequisites through retained-root frame handoff and actual bounded native 32 MiB publication/full fresh RO verification (8/8) are integrated at `d9db21e`, with the original measured host timeout preserved. The additive CI gate was published at `dbacf3e`. Kernel's independently verified ordinary parent/child ready publication is integrated at `b4e84f0`; its next dependency is bounded pending runnable admission. Platform assesses the next concrete combined large mutable namespace fixture without broadening current device authority; QA reviews exact source and evidence. Full host and CI gates remain mandatory including the separate ordinary-large storage job. Serialize timing-sensitive storage guests and reuse exact evidence.

Evening owner-directed stop: verified ordinary console wake reservation and portable mount-workspace are integrated through `a0f2f72`; exact previously published `900f054` passed 1,087 Rust and 23 Python host tests, while prior exact `dbacf3e` CI passed 7/7. The three paused specialist tips are Kernel `d718a36` (parent wait, unverified), Platform `4263031` (native workspace loan, uncompiled), QA `20235294` (final durable FLUSH EIO/fresh published RO test-only, 10/10 actual controls/pairs and Python 12/12; separate integration review pending). See the [final evening checkpoint](../checkpoints/2026-12-21.md) for exact refs, logs, acceptance and ordered next work. All three lanes are stopped. General ordinary multicore execution, device/volume lifecycle, and combined large native mutation are still required. Owner review before main remains mandatory.

| Work | Role | Current focused state |
| --- | --- | --- |
| Baseline / integration | Lead | Required baseline checks passed; combined regression and owner review pending. |
| K420–K425 | Kernel | Retained isolated SMP/AP tests replayed at `46443e0`, production scheduler remains incomplete. |
| K426 / K427 | Kernel | Verified ordinary BSP alternate GS stack and CPU-selected continuation, integrated focused candidates. Native AP production placement still open. |
| K428–K430 | Kernel / QA | Verified ordinary AP context in private workload, ordinary AP registration and two control generations, and live LAPIC hardware/MADT agreement with supervisor UC/NX mapping. Integrated `284c13c`; K431 local timer ownership under independent validation. |
| K431 / K432 | Kernel / QA | Ordinary local hardware timer IRQ/EOI and isolated common native AP #UD/#PF paths verified in `1647f7d` / `de36fd9`; exact combined `f181a8c` independent replay passed. K433 common AP preemption is next. |
| Q-650/Q-651 | Storage / QA | RootFS v1 portable/native and crash/restart verified at `68dfba8` and `14d5122`. |
| RootFlush | Lead / QA | Timeout class reproduced with intentional delayed completion; elapsed deadline `4ab8a58` passed strict 40 ms/300 ms controls and original pairs. Exact `8978bfd` CI recurred at gap before-8 after NBD durable reply, 23 previous pairs passed. The terminal used-index resample and timing capture at `4b9e440` passed 37 local pairs, and `5e81bb5` passed the full instrumented 34-pair CI job. No timeout or successful final resample was observed in these runs; historical cause remains open. |
| Namespace and descriptors | Storage | Shallow rename/unlink native at `38e348a`; snapshot handles at `90cdf3c`; scoped mounted descriptor owner at `442024a`; ordinary persistent mount remains open. |
| Native empty directories | Storage | `6b0f737` verified 10 native namespace guests and 80 portable cases; integrated `50559e4`. Ordinary read-only service authorization and lifetime are next. |
| Ordinary read-only RootFS | Lead / Storage / QA | `f181a8c` passed two independent 12-guest ordinary storage suites, exact raw stock-shell file bytes and whole-image preservation, including all refusal controls. Scoped credentials and one-BSP device ownership remain explicit. Mutable native file service is next. |
| Native supervision and regression | Lead / QA | One attributable user fault restart verified in both CPU models. Exact `50559e4` independently passed the previously failing nested/extended assembly profiles. |
| Ordinary writable RootFS | Lead / Storage / QA | `ded66f7` six ordinary QEMU guests plus three independent replays passed bounded write, fresh reopen and read-only device refusal. General namespace operations and device/credential lifetime remain open. |
| Streaming 32 MiB publication | Lead / QA | Portable streaming and exact raw publication verified. The initial guest failed selected-handle verification read; diagnostic result and strict repeat are recorded in the dated checkpoint. |
| Range-write interruption | Storage / QA | Separate `4bec779` retains eight passing selected publication-barrier pairs, one failed clock calibration, and 26 unexecuted pairs. Independent source review complete. |
| K433–K436 AP deferred ownership | Kernel / QA | Separate experimental lane. K433 initial wake timeout remains unclassified; K434 and K435 verified deferred syscall/owned slot proofs. K436 validates overlapping scoped AP ownership, cancellation, finite wake authorization and identity reuse. Ordinary production AP placement remains open. |
| K437 permanent table owner | Kernel / QA | Separate verified default owner integrated for normal-image testing, with strict ordered root and reclamation witness. Storage profiles retain scoped mutable lease. General concurrent mapping ownership remains open. |
| Native namespace rename | Lead / Kernel / Storage / QA | Ordinary descriptor-bound syscall 13 and exact single-rename Q35 profile passed six native guest cases. Both read-only reopens verified old path absence, rejected further rename and returned the exact original file. General native namespace and device owner remain open. |
| Native path unlink | Lead / Storage / QA | Syscall 14 and exact single-unlink Q35 profile passed six native guest cases after moving the read-only descriptor inventory away from the guarded BSP stack. Busy open handle, type, bad pointer, readonly and missing controls verified. Positive native rmdir and create remain open. |
| Production queue ownership | Kernel / QA | Actual BSP scheduler uses the single existing owner table at `889b0c7`; 16 strict host checks, 24 actual focused QEMU passes and normal/VM/storage lint passed. Integrated `b80789f`; exact blocked-wake token refinement is next. No AP native production admission yet. |
| Native creation | Lead / Storage / QA | Trusted generation-bound inode owner independently passed 112 RootFS cases. Integrated `3537266` passed twelve actual empty-file/create and mkdir native commit/reopen/refusal guests plus four independent replays. General device policy remains open. |
| Native empty-directory removal | Lead / Storage / QA | Six actual rmdir commit/reopen/refusal cases pass after correcting bounded admission scratch for a child directory. Exact gen14 publication reuses only unretained gen7 sectors and preserves the two retained physical trees. General multi-operation device/volume service remains open. |
| Repeated ordinary RootFS publications | Lead / Storage / QA | Exact `e48f1fd` passes six native commit/reopen/refusal guests, eight publications on each writable volume, 37 writes and 16 flushes, with complete independent image equality. Native scope remains a shallow explicitly admitted 1984-block partition. A separate 32-guest clean restart-after-every-publication matrix passes on exact 77f6e50. General device authorization, integrated large/nested I/O and interrupted multi-publication recovery remain open. |
| Ordinary scheduler heap owner | Kernel / QA | Exact `02387be` passes 14 ordinary QEMU guests, with stable fallible allocation, measured 16 KiB reservation and exact reclamation. Owner shutdown transaction is a separate candidate under validation. |
| Process-owned credentials and teardown | Kernel / QA | Exact `f402bda` inactive owner shutdown passes 22 guests. `85b6da8` immutable process-owned UID/GID passes 20 guests and independent host/source review. General account authentication and production AP admission remain open. |
| Controlled existing nested regular-file write | Storage / Lead / QA | Independent portable 128/128 and exact `f5af7c2` six native commit/reopen/refusal guests pass. Both retained checkpoint trees and sibling bytes preserved. Nested namespace changes, general admission and larger mutable inventories remain open. |
| Boot storage observation / active CPU grant | Lead / Kernel / QA | Eleven direct PCI host cases and 23 scheduler host checks independently pass. `c92e17d` passes 18 native guests including the existing AP-owner cases. Combined `b71820b` passes 44 ordinary storage/lifecycle/normal guests with the required boot observation witness and unchanged cold refusal behavior. General device authorization and ordinary AP dispatch remain open. |
| Nested file creation | Storage / Lead / QA | Portable `f7483ba` passes 135 RootFS tests, including relocated child descriptor and empty parent controls. Exact `a8ab029` passes six actual native create/reopen/refusal and independent full-image digests. |
| Nested regular-file unlink | Storage / QA | Portable `8b9eec2` passes 140 RootFS tests, including last-entry/empty-parent and busy/denied/uncertainty controls. Exact integrated `d919a88` six actual dynamic nested create/write/unlink/reopen/refusal guests pass, 17 writes and six real FLUSHes with independent image equality. |
| Same-parent nested regular-file rename | Storage / Lead / QA | Portable `c774cf6` passes 147 RootFS tests, including source-parent binding before I/O. Exact `79366a9` passes six actual native commit/reopen/refusal guests with one real publication, five writes, two FLUSHes, preserved access/cursors and independent complete-image comparison. Cross-parent and nested directory mutation remain outside this scope. |
| Nested empty-directory creation/removal | Storage / Lead / QA | Portable `e6c3125` passes 152 RootFS tests. Exact `2e0451f` six actual tag0x3e guests pass commit, fresh read-only reopen and refusal on both CPU models. Two actual publications, 11 writes/four FLUSHes, stable parent, retained generation13 folder and exact generation14 image. Wider directory and volume policy remain open. |
| Ordinary direct-file FLUSH recurrence | Lead / QA | Exact `218f4ea` CI shallow rename failed with unchanged used index at the deadline. Matching local ISO repeat passes six; successor `2e0451f` adds passive trace and failure phase evidence and passes six traced shallow rename guests. Preserve the actual CI failure and raw/trace limits. |
| Failure and retirement classification | Lead / Storage / QA | Resumed from `f972a28` (six successful CI jobs). Separate mounted recovery-required and live-owner errors; propagate read-only callback failures through verified teardown. Independent portable test extends the failed-root-barrier retirement checks at `7127601`. The historical FLUSH cause remains open. |
| Ordinary BSP deadline sleep | Kernel / QA | `4cac706` and independently tested combined `f37671c` provide native syscall 16 and real typed deadline membership. Both ordinary private guests pass peer progress, idle and exact retirement; experimental call 2 remains ENOSYS. Integrated at `8a92326`. Separate `3777533` negative cancellation guests verify canceled deadline and drained roots/owners/resources with the original terminal init policy error; original positive pair passes. General production AP task placement remains open. |
| Terminal mounted read failure | Storage / Lead | `5f2c77c` latches explicit backend read/short-transfer/geometry failures after preflight, preserving typed errors, handle cursors and pure retirement. Eight deterministic error variants and routine refusal controls pass; complete RootFS 154/154. Integrated at `e188c12`. The ordinary historical timeout is still unclassified. |
| Ordinary read-only 1,000-file inventory | Storage / QA | Exact `e9facb6` passes six actual tag0x3f guests with full independent immutable media hashes, exact owner/descriptor retirement, alias and writable-device refusal; four lifecycle guests pass and stock refuses all 28 private commands. Integrated at `ce9057a`. General mutable multi-page VFS and ordinary 32 MiB operation remain open. |
| Canonical INIT retirement | Kernel / QA | Exact `0d74273` passes seven lifecycle tests and 14 actual normal/supervision/wait/lifecycle guests, including a real supervised shell restart. The early terminal-error cleanup control remains host-only. |
| Firmware and PCI | Lead / Storage | Live MADT matched 1/2/4/8 CPU profiles and ordinary PCI observational inventory at `35e23c1`; no device owner or IRQ routing claim. |
| Display aperture | Lead | Six isolated display guests and two normal-image boots at `5595c65`; compositor and user ownership remain open. |

| Task | Owner | State | Writable paths and acceptance |
| --- | --- | --- | --- |
| I-301 | 01 | VERIFIED SLICE | Coordination docs, shared workspace, CI and VM runner. The combined implementation at `ae82e1c` passed 45 host tests, 43 distinct QEMU cases and clean-source reproducibility. |
| K-301 | 02 | VERIFIED SLICE | `kernel/**`, `agents/02-kernel.md`. Both focused QEMU CPU models checked isolated x87/SSE and FS/GS state and process cleanup at `725e51a`. |
| K-302 | 02 | CHECKPOINTED | The bounded ready queue passed four host tests and a freestanding compile at `1dca8f5`. It remains on `codex/team-kernel` until a production timer and resumable context use it. |
| P-401 | 04 | VERIFIED COMPONENT | `crates/bnix-gpt/**`, `agents/04-platform.md`. Six cases and an independently generated regular-file image verified bounded GPT decoding at `5b17813`. Native device integration is pending. |
| P-402 | 04 | VERIFIED COMPONENT | `crates/bnix-gpt/**`, `agents/04-platform.md`. Nine total host tests and a disposable independent image verified exact reads, copy comparison and defined read-only fallback at `a1450ee`. |
| D-501 | 03 | VERIFIED COMPONENT | `crates/bnix-render/**`, `agents/03-desktop.md`. Six host reference tests and the freestanding compile passed at `95a6540`. Native graphics integration is pending M3 and M4. |
| D-502 | 03 | VERIFIED COMPONENT | `crates/bnix-render/**`, `agents/03-desktop.md`. Four damage tracking cases passed at `d175a6c`. Native integration is pending. |
| D-503 | 03 | VERIFIED COMPONENT | `crates/bnix-gui-protocol/**`, `agents/03-desktop.md`. Four host cases and a freestanding compile verified bounded handshake framing at `16e02cb`. |
| K-303 | 02 | VERIFIED VM SLICE | Corrected PIT preemption at `a172385`. Two independent runs confirmed AC isolation and full frame recovery. The lead owns the combined regression and integration. |
| K-304 | 02 | VERIFIED POLICY | Bounded event/deadline membership at `ce14e07`. Eight combined queue tests passed. |
| K-305 / K-306 | 02 | VERIFIED VM SLICE | `cde4349` and `32b8306` verify peer-progress and all-blocked scenarios. The combined `wakeup` suite passed both cases. |
| K-307 | 02 | VERIFIED VM SLICE | Experimental sleep at `a55a33f`; invalid delays and return state are rejected. Both tasks resume and release frames. |
| K-308 | 02 | VERIFIED PRODUCTION SLICE | Scheduler-owned init at `edaf1fc` verified in normal `qemu64` and `max` images. |
| K-309 | 02 | VERIFIED VM SLICE | Scheduler-owned VM processes, allocated IDs, parent-only reaping and orphan adoption at `646eeaf`. Worker and QA verified both CPU models. |
| K-310 | 02 | VERIFIED VM SLICE | `c876913` parks a real Ring 3 parent and returns two child statuses; guest and independent QA passed both CPU models. |
| K-311 | 02 | VERIFIED VM SLICE | Real blocking COM1 read at `444d5b2`. The integrated runner and QA both sent bytes only after confirmed parking. QA verified the bounded no-input failure path. |
| K-312 | 02 | VERIFIED VM SLICE | Authorized one-message IPC at `4c6179b`, with preserved data on rejection and wake on peer exit. Integrated runner and QA passed both CPU profiles. |
| K-313 | 02 | VERIFIED VM SLICE | `3fa1ba8` launches and reaps real archived shell and init ELFs. Both CPU profiles pass, including failed admission rollback with no leaked frames. |
| K-314 | 02 | VERIFIED VM SLICE | Bounded argv snapshot and a real child shell command at `8959bc5`. Both integrated and independent CPU pairs passed. |
| I-303 | 01 | VERIFIED COMPONENT | Bounded PID/reap policy at `f2ddc5c`; three host tests and a bare-metal compile passed. |
| I-302 | 01 | VERIFIED VM SLICE | Native runtime and `/bin/shell -c` run through the existing ELF64 loader. QEMU checked five actual exits and exact frame recovery at `606b892`. |
| P-403 / P-404 | 04 | VERIFIED COMPONENT | Read-only VirtIO block wire contract and split-ring ownership policy. Eight host tests at `a283f99` include 65,536 completion cycles. Native PCI and DMA remain open. |
| D-504 / D-505 | 03 | VERIFIED COMPONENT | Checked surface descriptions and bounded damage payloads at `023d660`. Twelve GUI protocol tests and a freestanding build passed. |
| D-506 | 03 → 05 | VERIFIED COMPONENT | Silver Birch theme tokens at `d89cd73`. Apps takes design system ownership after this checkpoint. |
| D-507 | 03 | VERIFIED COMPONENT | Window stacking, clipping and focus fallback at `5ef73f8`. Four new renderer tests passed. |
| P-405 | 04 | VERIFIED COMPONENT | PCI capability traversal and BAR range validation at `ba7cf68`. Six host cases and a freestanding build passed. |
| P-406 | 04 | VERIFIED COMPONENT | Feature and status negotiation at `4ae11b1`; 12 total VirtIO block host tests passed. |
| P-407 / P-408 | 04 | VERIFIED COMPONENT | Typed VirtIO PCI registers and checked partition-relative reads at `a1e169c`. Native MMIO/DMA integration is pending. |
| P-409 | 04 | VERIFIED COMPONENT | DMA extent disjointness at `756f8c7`, including reservations retained after malformed completion. Known-answer QA fixture updated for its new constructor. |
| A-501 | 05 | VERIFIED COMPONENT | Calculator engine `7a02b41`. Four host tests and a freestanding build passed. |
| A-502 | 05 | VERIFIED COMPONENT | Focus traversal and modal restoration `68797ce`. Four host tests and a freestanding build passed. |
| A-503 | 05 | VERIFIED COMPONENT | Terminal stream decoding at `82a8886` with bounded state and allowlisted terminal controls. Four host tests passed. |
| A-504 | 05 | VERIFIED COMPONENT | UTF-8 text buffer `2fceec2` passed four host cases. Filesystem and UI integration are open. |
| A-505 | 05 | VERIFIED COMPONENT | Versioned settings format with compositor-aligned scale range at `53f447c`. Four host tests passed, with no disk persistence yet. |
| A-506 | 05 | VERIFIED COMPONENT | Bounded lexical path normalization at `b3bfe6a`. VFS and authorization remain separate. |
| D-508 / D-509 | 03 | VERIFIED COMPONENT | Window damage and rational output scaling at `770eb5e`; 22 renderer cases passed. |
| D-510 | 03 | VERIFIED COMPONENT | Surface generation and stale damage rejection at `9ed7634`. Native display and IPC integration remain open. |
| Q-601 / Q-602 | 06 | VERIFIED REVIEW | Independent clean builds, memory-high, extended state and corrected scheduler VM evidence. QA handoff at `767a648`. |
| Q-603 / Q-605 | 06 | VERIFIED REVIEW | Independent GUI and VirtIO boundary cases, exact idle wake replay, and an M3 acceptance matrix at `685a46c`. |
| Q-606 / Q-607 | 06 | VERIFIED REVIEW | Direct sleep, ordinary syscall and two exact normal image replays at `8228d01`. |
| Q-608 through Q-610 | 06 | VERIFIED REVIEW | Boot sample statistics and independent two-CPU lifecycle/wait reviews through `d9a96a3`. No timing benchmark is claimed. |
| Q-611 | 06 | VERIFIED REVIEW | Independent two-CPU serial-input replay and no-input deadline case at `428b7ed`. |
| Q-612 | 06 | VERIFIED REVIEW | Independent two-CPU IPC replay and owner/queue validation review at `1c9a427`. |
| Q-613 | 06 | VERIFIED REVIEW | Independent two-CPU native spawn replay and admission review at `f4c886b`. |
| Q-614 | 06 | VERIFIED REVIEW | Independent two-CPU argument snapshot checks and real child shell replay at `f19e015`. |
| P-410 | 04 | VERIFIED COMPONENT | Checked PCI BAR adapter and bounded stable VirtIO block configuration reads at `35f8086`. The platform suites passed 28 tests after integration. Native I/O is pending. |
| D-511 / D-512 | 03 | VERIFIED COMPONENT | Stride-aware RGB output and end-to-end dirty scene composition through `baab280`. All 29 renderer host tests passed, including full-frame comparisons. Native display is pending. |
| A-507 | 05 | VERIFIED COMPONENT | Bounded Task Monitor samples and checked CPU deltas at `19b6dfe`. Four host cases passed. Native counters and GUI wiring are pending. |
| P-411 | 04 | VERIFIED COMPONENT | Verified portable VirtIO split-queue register sequencing and readback at `05a3f04`. Fifteen PCI tests passed. |
| D-513 | 03 | VERIFIED COMPONENT | Bounded keyboard and pointer event framing and transition validation at `70e9036`. Twenty GUI protocol cases passed. |
| A-508 | 05 | VERIFIED COMPONENT | Bounded Terminal command history at `f935dda`. Eight Terminal model cases passed. |
| K-315 | 02 | VERIFIED PRODUCTION SLICE | `629332a` packages a native init supervisor, authorized archived spawn/wait, and real child output. Both production CPU profiles passed and QA independently replayed the same commit. |
| K-316 | 02 | VERIFIED PRODUCTION SLICE | `d0f95d8` adds a production interactive shell. Both CPU models read 27 real bytes with idle PIT progress, reaped child status 23, and recovered both roots. |
| Q-615 / Q-616 | 06 | VERIFIED REVIEW | Independent production replay and correction of the host verdict for successful sessions with zero foreground preemptions. Evidence at `b13a6b3` and `839a856`. |
| K-317 / Q-617 | 02 / 06 | VERIFIED VM SLICE | Two hardware timer IRQs interrupt the same native syscall under both QEMU CPU models. QA required a complete five-word hardware-frame check at `68270c7` and independently replayed `0ca645d`. |
| K-318 / Q-618 | 02 / 06 | VERIFIED PRODUCTION SLICE | `7163ee1` verifies real directional IPC before opening the console. Independent QA replayed production, IPC and nested-syscall on both models at `c3a197e`. |
| P-412 | 04 | VERIFIED COMPONENT | Bounded VirtIO queue execution and reset-required handling at `a4954de`. Eighteen PCI tests passed. Actual QEMU disk data remains a native integration task. |
| K-401 / Q-620 | 02 / 06 | VERIFIED VM SLICE | `f71f99c` verifies bounded Limine AP rendezvous and guarded per-CPU state on `qemu64` and `max` at 1/2/4 vCPUs. The worker also exercised 8. QA replay is recorded at `4312e16`. |
| P-413 / Q-619 | 04 / 06 | VERIFIED VM SLICE | `d00d47f` detects a real modern VirtIO PCI function and verifies its absence in a control guest. QA replay is recorded at `7d6f7de`. |
| P-414 | 04 | VERIFIED COMPONENT | `81aa6de` validates 32/64-bit BAR assignments and independently supplied resource apertures. No BAR is mapped or sized by this decoder. |
| D-514 | 03 | VERIFIED COMPONENT | `bcfd41d` rejects stale input and requires client-state resynchronization after queue overflow. Twenty-five protocol tests passed. |
| K-402 | 02 | VERIFIED VM SLICE | `67553cb` verifies hardware fixed-vector xAPIC IPI with supervisor UC mapping and local EOI on two CPU models at 2/4 vCPUs. |
| K-403 | 02 | VERIFIED VM SLICE | `658ebb1` observes stale AP translations, invalidates one fixed VA, verifies the replacement and restores both backing frames after all acknowledgements. General-purpose shootdown is pending. |
| P-415 / P-416 | 04 / 06 | VERIFIED VM SLICE | The cold probe refused OVMF-enabled bus mastering. `224ccb7` uses a separate late QMP attachment and verifies restoration of 32-bit and 64-bit unassigned BARs, plus the absence case. |
| P-417 / P-418 | 04 | VERIFIED VM SLICE | `1b7199a` verifies restored BAR assignments in QEMU with the firmware's low and above-4-GiB windows. Closing the non-prefetchable window refuses assignment. |
| K-404 | 02 | VERIFIED VM SLICE | `dcc46e5` proves genuine contention and known-checksum shared writes on 2/4 vCPUs, and tests restoration of each CPU's interrupt state. |
| K-405 | 02 | VERIFIED VM SLICE | `4958e84` verifies one AP-local CPL3 context, a private completion gate on guarded AP RSP0, restoration of CR3 and exact frame recovery. AP scheduling and production syscalls remain open. |
| P-419 | 02 / 04 | VERIFIED VM SLICE | `bf5d7df` reads live VirtIO common registers through a checked UC/NX MMIO lease, verifies reset and restores BAR and kernel frame state. |
| P-420 / Q-626 | 01 / 04 / 06 | VERIFIED VM SLICE | `79cc6dd` passed independent positive and absent QEMU cases with exact DMA and mapping cleanup. The backing disk remained byte-identical. |
| P-421 | 01 / 04 | VERIFIED VM SLICE | `0726927` verified matching GPT copies, backup recovery and rejection of both CRC failures in physical VirtIO reads. Broader integration evidence is tracked in [STATUS.md](../STATUS.md). |
| K-406 | 01 / 02 | VERIFIED VM SLICE | `c96001a` exercised two isolated jobs after a hardware IPI. Four dedicated profiles and the preceding AP, IPI, TLB and interactive profiles passed. |
| Q-627 / Q-628 | 01 / 06 | VERIFIED REVIEW | Twelve repeats of `605c12f` passed. A controlled QMP reply loss passed after real attachment and failed without it, despite unforced guest exit 33 in both cases. |
| P-422 | 04 | VERIFIED COMPONENT | `e71470f` passed bounded FAT32 and GPT tests and read 73,123 bytes from an independently formatted ESP. Native use remains in P-423. |
| P-423 / Q-630 | 01 / 04 / 06 | VERIFIED VM SLICE | `42c56bf` reads a complete fragmented ESP root file through native VirtIO and rejects mirror damage, with unchanged disks and recovered mappings. |
| P-424 / Q-632 | 04 / 06 | VERIFIED COMPONENT | `c3061bd` negotiates portable FLUSH and verifies the exact completion, reset-required failures and existing read behavior. |
| P-425 | 01 / 04 | VERIFIED VM SLICE | `170508a` passed positive real FLUSH and read-only refusal with exact teardown and unchanged disposable media. |
| P-426 / Q-635 | 01 / 04 / 06 | VERIFIED VM SLICE | `4e20aea` writes one sector to an exclusive disposable disk, verifies FLUSH and fresh QEMU readback, and excludes all other byte changes. An independent bad fingerprint is refused before writing. |
| P-427 / Q-637 / Q-638 | 01 / 04 / 06 | VERIFIED COMPONENT | `462d217` verifies checkpoint parsing, space selection, ordered publication in a fault model and fail-closed alternate formats. |
| P-428 / Q-639 | 01 / 04 / 06 | VERIFIED VM SLICE | `462d217` selects and rereads the current root over native VirtIO and GPT, recovers an older root and refuses two damaged roots. The disks remained unchanged. |
| P-429 / Q-641 | 01 / 04 / 06 | VERIFIED VM SLICE | `9a725d7` executes both actual VirtIO FLUSH barriers and verifies fresh read-only restart, changing only absolute sectors 64 and 91. |
| K-407 | 02 | VERIFIED VM SLICE | `42c56bf` verifies 14 Ring 3 jobs across seven APs at 8 vCPUs, including TLS, SIMD and exact frame recovery. |
| K-408 | 02 | VERIFIED VM SLICE | `e74aecc` verifies real AP park/wake with IPI, saved HLT return address and two acknowledged payloads per AP in the shared QEMU runner. |
| K-409 | 02 | VERIFIED COMPONENT | `4164d49` verifies one run owner, bounded migration, stale-grant rejection and FIFO rollback in host tests. Production AP ownership remains open. |
| K-410 / Q-639 | 01 / 02 / 06 | VERIFIED VM SLICE | `462d217` validates exact AP grant claims, rejection of the wrong CPU and duplicate claims, and frame retention until acknowledgement. |
| K-411 / Q-641 | 01 / 02 / 06 | VERIFIED VM SLICE | `9a725d7` verifies two real TLB shootdown epochs, rejection of stale acknowledgements and frame retention on 2/4/8 vCPUs. |
| K-412 / Q-643 | 01 / 02 / 06 | VERIFIED VM SLICE | `c1f329d` verifies four dedicated per-AP hardware SYSCALL guests and overlapping first handlers with independent replay. |
| V-401 / Q-631 | 01 / 06 | VERIFIED COMPONENT | `743b9ac` provides process-local descriptor tables and checked read offsets. The read-only archive adapter is verified in isolation at `10234a0`. Native copy rollback and lifecycle remain next. |
| V-402 / Q-633 / Q-634 | 01 / 02 / 06 | VERIFIED VM SLICE | `1be5362` passes production `cat` and dedicated two-process VFS isolation, user destination, cursor and cleanup checks in a complete 122-guest regression. |
| D-515 | 03 | VERIFIED COMPONENT | `e2cc5b8` adds a bounded software cursor and clipped old/new scene damage with an odd-stride reference test. |
| A-509 | 05 | VERIFIED COMPONENT | `3bbf764` verifies bounded Files pane navigation with confirmed directory opens. No VFS or GUI wiring is implied. |
| A-510 | 05 | VERIFIED COMPONENT | `aacf3a3` renders terminal decoder events into bounded viewport state. Host tests and freestanding checks passed. |
| A-511 | 05 | VERIFIED COMPONENT | `51aa5e2` verifies bounded UTF-8 deletion and LF/CRLF line movement. Native text input remains pending. |
| A-512 | 05 | VERIFIED COMPONENT | `f0e5ce0` sorts bounded Task Monitor rows and preserves selection by PID and generation. Native telemetry remains pending. |
| P-430 / Q-640 | 01 / 06 | VERIFIED COMPONENT | `fc127ee` validates bounded directory leaf sectors and exact UTF-8 lookup across 1,000 host fixture entries. Full-tree indexing and native paths remain open. |
| P-431 | 04 | VERIFIED COMPONENT | `e6f1761` validates inode layout, file length, permissions and ordered extents. The 32 MiB case at this checkpoint checks metadata. |
| P-432 | 01 | VERIFIED COMPONENT | `ffcfc67` reads a complete directory across fragmented blocks in a fresh reopened host image and rejects ownership or ordering errors. |
| P-433 | 04 | VERIFIED COMPONENT | `0a6232c` reads 32 MiB from a reopened disposable image, checks every byte and guard, and denies unauthorized reads before device I/O. Native file and mount checks remain open. |
| P-434 / Q-643 | 01 / 04 / 06 | VERIFIED VM SLICE | `c1f329d` reads 32 MiB through native VirtIO, checks the full checksum, and rejects unauthorized reads without touching disk. Namespace integration remains separate. |
| P-435 / Q-644 | 01 / 04 / 06 | VERIFIED VM SLICE | `47632e4` reads a named fragmented file through a recovered GPT volume and rejects a CRC-valid metadata alias before reading file data. |
| K-413 / K-414 | 01 / 02 | VERIFIED VM SLICE | `47632e4` binds the native BSP owner to a CPU slot and shares checked SYSCALL scratch and frame layout with AP entry. |
| K-415 / K-416 | 01 / 02 | VERIFIED VM SLICE | `360d2f3` validates dense CPU registration and private AP stacks and runs a native initramfs ELF on a registered AP, then reclaims it after acknowledgement. |
| K-417 | 01 / 02 | VERIFIED VM SLICE | `360d2f3` verifies two AP ELF jobs on distinct roots with fixed-vector wake and stale-generation rejection. |
| K-418 / K-419 | 01 / 02 | VERIFIED VM SLICE | `9e3f49c` verifies AP user fault recovery, two AP-local hardware timer interrupts and resumptions. |
| K-420 / K-421 | 02 | VERIFIED WORKER SLICE | `1750750` detaches an AP IRQ continuation into its dispatcher. `bc29099` executes a separately owned peer ELF before resuming it. Shared candidate replay is in progress. |
| Q-645 / Q-646 | 01 / 06 | VERIFIED VM SLICE | `360d2f3` verifies eight native guest interruption and read-only restart pairs through a staged NBD backend. |
| P-436 / P-437 / Q-647 | 01 / 04 / 06 | VERIFIED VM SLICE | `9e3f49c` covers 1,000 files, 41 directories, an exact nested read and cross-directory alias refusal before payload I/O. |
| P-438 | 01 / 04 | VERIFIED VM SLICE | `9e3f49c` verifies native 700-byte replacement, two FLUSH barriers, read-only restart and reservation exhaustion on disposable files. |
| Q-649 | 06 | VERIFIED WORKER SLICE | `5b95b7f` verifies sixteen replacement interruption and restart pairs. Shared candidate replay is in progress. |
| P-439 / P-440 | 04 | VERIFIED WORKER SLICE | `e8c03e5` verifies ordinary read-only PCI identity discovery. `5c4651e` validates assigned BAR evidence without granting device ownership. |
| A-513 | 05 | VERIFIED COMPONENT | `3988063` preserves applied preferences on backend refusal and retains the draft for retry. Native preferences persistence remains open. |
| A-514 | 05 | VERIFIED COMPONENT | `3f39193` retains text, selection and acknowledged baseline when a save callback refuses the exact bytes. |
| D-518 | 03 | VERIFIED COMPONENT | `f3aa2da` verifies pointer capture for the authenticated topmost window owner, including cancellation and occlusion behavior. |
| D-519 | 03 | VERIFIED COMPONENT | `57685e0` preserves existing geometry until the current owner commits a correctly sized replacement frame. |
| D-517 | 03 | VERIFIED COMPONENT | `b65578a` removes a disconnected client's windows, preserves survivor paint order and restores focus. The exposed-pixel reference passed. |
| D-516 | 03 | VERIFIED COMPONENT | `f7a96b8` verifies portable buffer generations and exact commit/read completion ownership. Native compositor mappings remain open. |
| A-518 | 01 | VERIFIED COMPONENT | Silver Birch control tokens and clipped software painting cover buttons, fields, switches and menus. Host pixel and contrast checks cover both themes. The native Toolkit adapter remains open. |

Native work follows the [kernel handoff](../RESUME_KERNEL.md). Platform and Kernel share the scoped MMIO contract for the first live VirtIO register reads. Desktop and Apps can continue verifying the software scene and application data models while the M4 gate is open.

## Current high-level cycle

| Task | Owner | State | Evidence or next check |
| --- | --- | --- | --- |
| D-521 / D-522 / D-523 / D-525 | 03 | VERIFIED COMPONENT | Shell composition, mirror order, Snap/restore, reduced-motion transitions and workspace focus. Integrated workspace checkpoint `0aff187`. |
| D-524 | 03 | VERIFIED COMPONENT | 18 pinned Fluent SVGs in `2080311` with checks and notices. Bibata import remains conditional. |
| A-517 / A-519 | 05 | VERIFIED COMPONENT | Declarative layout and focused tab activation at `3c3c6c1` and `903b2f2`. |
| A-520 / P-701 / P-702 | 05 / 04 | VERIFIED COMPONENT | Offline Store, manifest/resolver and channel selection. Localized browsing at `83c8518`. |
| Q-654 / Q-655 | 06 | VERIFIED HOST PREVIEW | Five exact PNG replay profiles, dimensions, encoding, reference colors and independent visual checks. Verifier at `3e6e2ea`. |
| A-521 / A-522 / A-523 | 05 | VERIFIED COMPONENT | Progress, slider, bounded viewport and modal keyboard policy at `4ef8ec3`, `2292990` and `a35017e`. |
| D-526 | 03 | VERIFIED COMPONENT | Supplied launcher catalog, Unicode search and stable keyboard selection at `3e703da`. |
| P-703 / P-704 | 04 | VERIFIED COMPONENT | Manual/periodic update check state and localized release/screenshot metadata at `811ffba` and `40eb372`. |
| I-507 | 01 / 06 | VERIFIED HOST PREVIEW | Local Store metadata rendering and filtering at `03e5d7d`; exact reversed-input replay, malformed/duplicate rejection and independent visual check. |
| A-524 / A-525 | 05 / 06 | VERIFIED COMPONENT | Checked Terminal viewport selection and Files list/tile ordering at `527b317` and `f831a83`. Native clipboard and directory binding remain open. |
| D-527 | 03 / 06 | VERIFIED HOST EXPORT | Original light/dark Liquid Silver, 4K replay and independent preview verification at `7668a04`. |
| P-705 | 04 / 06 | VERIFIED COMPONENT | Final installed graph, reverse dependencies and same-scope path collisions at `f9205ca`. Native transactional snapshot binding remains open. |
| D-528 | 03 | VERIFIED COMPONENT | Normalized Hybrid contour stages and explicit readiness at `8f3d6eb`. Approved artwork binding remains open. |
| A-526 | 05 | VERIFIED COMPONENT | Localized search links four implemented control routes to the existing Settings panel at `b5160f7`. System service gating remains explicit. |

## Parallel M5, M7, M8 and M10 queue

| ID | Owner | Priority | Dependencies | Writable scope | Deliverable and acceptance |
| --- | --- | --- | --- | --- | --- |
| I-508 | 01 | P0 | M5 renderer, Toolkit, application models | xtask desktop preview, renderer backdrop, CI and evidence | Run and capture the same Rust software compositor from a loopback viewer. Verify window input, theme changes and deterministic captures. |
| A-527/A-528 | 05 | P0 | Files listing, terminal model, preferences, package catalog | Host preview application views and Apps handoff | Four usable fixture-backed panels, Store details and applied Settings state. Test browser interaction and verify preview status labels. |
| D-529 | 03 | P0 | Silver Birch and renderer surfaces | Renderer artwork module and Desktop handoff | Original Files, Terminal, Settings, Store and pointer artwork with size, clipping and contrast tests. |
| Q-663/Q-664 | 06 | P0 | I-508 release command | Desktop QA harness and QA handoff | Independently replay launch, input rejection, drag, lock, resume and theme changes. Verify rendered PNGs. |
| P-706 | 04 | P1 | M7 authenticated input contract and graph validation | Package snapshot binding module and Platform handoff | Bind exposed plan actions to original catalog and installed snapshot. Verify alternate catalog, scope, channel and final-graph cases. |
| P-801 | 04 | P1 | M8 independent planning only | Installer model crate and scoped handoff | Typed screens, checked fixture identity and confirmation, Live mode, Back and cancel outcomes. Verify no plan after Live mode or cancel. |
| I-801 | 01 | P1 | P-801 and M5 shared Toolkit/renderer | Installer preview adapter, asset registry and tests | Render review and results from real installer model transitions. Mark fixture-only planning and exercise both themes. |
| S-1001 | 05 | P2 | Checked x86-64 static ABI and M7 manifest format | SDK source, examples and SDK handoff | Build a genuine ELF64 developer sample and generate and validate a package manifest using existing parsers. |
| I-509 | 01/03/05 | P0 | I-508 and available portable models | Preview/application views and capability adapters | Cover Snap, workspaces, overview and more native-app views, then carry the same components into the Ring 3 compositor after provider gates. |
| P-707 | 04 | P1 | P-706 catalogue binding | Package transaction model and tests | Verified component at `46d8bcd`. Typed commit/rollback receipts and uncertain-commit reconciliation. Authorization and actual storage remain service tasks. |
| S-1002 | 05 | P2 | Toolkit controls and software renderer | SDK UI example | Verified host example at `27607b7`. Renders reference pixels for three theme profiles from the shared Toolkit. |
| I-509 / D-530 | 01 / 03 | P0 | Workspace, placement and art contracts | Desktop session, raster targets and renderer artwork | Verified host workspace switching, Snap input/reflow and new application icons. |
| A-529 / A-530 | 05 | P0 | Calculator, text buffer and task-monitor models | Host preview application views | Verified localized Calculator, Editor and Task Monitor panels. Editor stores changes in the session and Monitor identifies its fixture data. |
| I-510 / Q-666 | 01 / 06 | P0 | Rust preview and Windows WSL2 | Launcher scripts, loopback transport and QA | Verified detached Windows launch and stop, 720p and 1080p profiles, and browser/session interactions. |
| P-708 | 04 | P1 | Bound plan and manifest | Package payload validation | Verified exact borrowed payload bytes and complete manifest matching in `a305f77`. |
| P-802 | 04 | P1 | Approved fixture plan and future native executor | Installer execution boundary | Verified fixture/lease revalidation and execution receipt coordination in `238199a`. |
| S-1003 | 05 | P2 | Both SDK examples | SDK verification command | Verified real native sample and Toolkit outputs, including tamper rejection and source-archive replay at `be27e9f`. |
| D-531 | 03/06 | P0 | Shared renderer and immutable frames | Scene compositor | Verified opaque damage coverage fast path in `3dd392a`; paired host frames remain byte-identical. |
| A-531 / A-532 | 05/06 | P0 | Text buffer and save model | Text Editor model | Verified UTF-8 literal search and the document API in `a8266ea` and `7db6197`. |
| P-709 | 04/06 | P1 | Package manifest and catalog snapshot | Bounded catalogue index | Verified byte binding in `7a3d874` and format coverage in `96f8014`. Trusted signature and freshness provider remain open. |
| I-802 | 01/06 | P1 | Typed installer wizard | Live session handoff | Verified preference preservation and absence of installer execution authorization in `d34b540`. |
| S-1004 | 01 | P2 | S-1003 | SDK and CI | Verified checksums across two clean local builds; `4e32663` enforces replay in CI. |
| Q-667 / Q-668 | 06 | P0 | Native test baseline and portable Rust changes | Independent verification | Local paired RootFS replay passed after a CI RootFlush timeout. Scoped renderer and catalogue archive checks passed. |
| Q-669 | 06 | P0 | Normal-image production profile | Independent verification | Exact `375e37e` passed the native shell and lifecycle checks on both QEMU CPU profiles. |
| D-532 | 03 | P0 | Workspace and compositor policy | Workspace window navigation | `e259b18` selects visible active-workspace windows in stable order despite restacking. Input binding remains open. |
| P-803 | 04 | P1 | P-802 execution ticket | Installer progress | `2594690` checks monotonic progress against the exact running ticket. Terminal status remains separately acknowledged. |
| S-1005 | 01 | P2 | M7 manifest and SDK verifier | SDK developer tools | `ec07860` verifies relocated launch entries and retains the exact ELF and payload checks. |
| A-533 | 05 | P0 | Terminal command history | Terminal application model | `0eaa512` preserves an unfinished UTF-8 draft and cursor across recall, and keeps the command on failed submission. Native command transport and key binding remain open. |
| D-533 | 03 | P0 | Versioned GUI framing | GUI protocol | `6dfbb07` validates the header and bounded extent before payload reservation. Native IPC binding remains open. |
| A-534 | 05 | P0 | Toolkit focus and tabs | Toolkit focus policy | `95e3a1d` provides Home/End with modal scope and independent tab activation. |
| P-804 | 04 | P1 | Installer plan and fixture geometry | Installer capacity | `283cdf7` checks supplied component sizes and reserve against declared capacity. Storage geometry verification remains a service responsibility. |
| D-534 | 03 | P0 | Bounded surface and damage messages | Compositor damage | `6a95ba0` validates and translates batch damage to output pixels and preserves exact output under overlap. |
| A-535 / I-511 | 05/01 | P0 | Portable app models | Editor and Terminal | `33b689a` adds the search controller. `4675886` routes Terminal typing, recall and explicit submission through the shared model. |
| P-710 | 04 | P1 | Bound catalogue index | Catalogue trust | `c6f3c9d` verifies freshness and orders activation through a durable checkpoint provider. Native providers remain open. |
| I-803 | 01 | P1 | M8 wizard and executor handoff | Installation confirmation | `f0c6837` rejects stale approval after the reviewed plan changes, even with the same fixture. |
| D-535 | 03 | P0 | Per-session buffer ownership | GUI teardown | `2f21c77` blocks new work and requires exact queued/read completion before detach. |
| A-536 | 05 | P0 | A-535 find controller | Editor app | `662d746` binds visible bilingual search, selection and keyboard navigation to the host-rendered Rust view. |
| I-512 | 01 | P0 | Versioned settings | Window controls | `432707a` persists side in v2 with v1 compatibility. Live Settings binding is next. |
| P-710 / P-711 | 04 | P1 | Trusted catalogue statement | Catalogue encoding and use | `5f9af1c` encodes the signed payload; `26c6b9f` scopes each verified use to live durable state and time. |
| S-1006 | 01 | P2 | SDK sample package | SDK verification | `6066b12` proves matching manifest digest does not bypass ELF validation. |
| I-513 | 01/06 | P2 | Host input regression | Viewer transport | `98d93ff` separates pasted text from explicit Enter; verified by the event test and headless Chrome. |
| I-514 | 01 | P0 | I-512 window preference | Settings and compositor view | `0558c9e` binds staged placement, Apply and hit testing. Native persistence verification remains open. |
| D-536 | 03/06 | P0 | Compositor output lifecycle | Software scene output | `1f3dfcf` replaces output geometry atomically and preserves live window state. |
| P-806 | 04/06 | P1 | Installer execution phase and lease | Reconciliation | `a6cf500` checks conclusive service outcomes after ambiguity without retry or write authorization. |
| A-537 | 05/06 | P0 | Existing glyph fitting and alignment | Toolkit text geometry | `a19ccd3` adds optional scalar caret positions and hit testing without adding work to ordinary text layout. |
| I-515 | 01/06 | P0 | Settings and Control Center | Applied preference synchronization | `045a717` retains edited draft fields and observes unrelated applied changes. |
| P-712 | 04/06 | P1 | Trusted catalogue and update ranking | Store offers | `9885531` selects an exact compatible release and distinguishes unavailable from incompatible choices. |
| D-537 | 03 | P0 | Resize offer and work area | Window placement | `2c11795` checks negotiated minimum and maximum dimensions before moving or restoring a window. |
| D-538 | 03 | P0 | Local shell history | Notification inbox | `060c189` stores bounded source-tagged notices and applies locked redaction and DND policy. |
| A-538 | 05 | P0 | Caret layout | Text selection geometry | `3e95308` yields visible per-line selection rectangles and source ranges. |
| P-713 | 04 | P1 | P-712 | Store fixture view | `0e358f3` consumes shared admission rules, keeping compatible fixtures offline and incompatible offers explicit. |
| I-804 | 01 | P1 | Approved plan and revalidated fixture | Installer dispatch | `1c7742c` refuses capacity mismatches before any execution request is emitted. |
| S-1007 | 01 | P2 | Single executable template | SDK verification | `7c9f7ea` checks the complete staged directory against the manifest. |
| A-539 | 05/06 | P0 | A-538 text geometry | Editor selection | `93272e0` renders semantic selection and caret pixels and preserves visible UTF-8 mappings. |
| D-539 | 03/06 | P0 | D-538 inbox | Notification admission | `5ada45c` enforces per-source time windows through dismissal and clear. |
| I-516 | 01 | P0 | Session focus and resync | Clipboard model | `17bc1ee` gates explicit text copy/paste under trusted focus. Native endpoints and gesture routing remain open. |
| P-714 | 04 | P1 | Existing manifest and payload verification | Package archive | `c11a0b0` validates complete framing and exposes exact borrowed slices for digest checks. |
| A-540 | 05/06 | P0 | A-539 editor geometry | Editor pointer input | `63c75fd` maps rendered hits to checked document scalar offsets in floating or snapped windows. |
| D-540 | 03 | P0 | D-538 and D-539 | Notification Center | `97c6647` binds trusted local notices and rejects stale overlay actions before repaint. |
| P-715 / S-1008 | 04/01 | P1 | P-714 package archive | Packing and SDK | `42670b8` validates then writes the exact frame; `39e736b` exports and round-trips the SDK example. |
| A-541 | 05 | P0 | Editor find model | Keyboard focus | `3910804` binds scoped Tab and Shift+Tab and direct query focus without intercepting other browser focus paths. |
| D-541 | 03 | P0 | D-536 output and D-537 limits | Snap and restore | `bc290cf` validates placement against the current software output and rejects too-small slots atomically. |
| I-517 | 01 | P0 | Text buffer and clipboard contract | Editor model | `5a1e06a` checks clipboard acknowledgement before cut; `359dca7` adds logical word navigation. |
| P-807 | 04 | P1 | Disposable fixture geometry | Guided layout planning | `63da0a4` computes bounded aligned EFI/root ranges and metadata reservations. Native validation and writes remain open. |
| A-542 | 05/06 | P0 | I-517 and A-541 | Document keyboard navigation | `b8db6a7` routes line and word movement only to the active document and supports selection extension. |
| P-716 | 04/06 | P1 | P-709 through P-715 | Archive verification | `f540b8a` checks the exact catalogue-authorized manifest before payload verification. Installation authorization remains separate. |
| I-805 | 01 | P1 | P-807 guided layout | Installer GPT fixture | `c884770` materializes both checked GPT copies in a new regular-file fixture. |
| I-518 | 01 | P0 | I-516 and input resync | Session lock routing | `77ade9b` isolates focused lock input and closes routes on authentication endpoint loss. |
| A-543 | 05 | P0 | A-540 pointer geometry | Editor range selection | `c31b983` captures document drag and cancels on stale geometry or lock. |
| P-717 | 04 | P1 | V1 catalogue index | Catalogue encoding | `3e62659` emits exact unsigned index bytes and leaves the caller buffer intact on validation failure. |
| I-806 | 01/04/06 | P1 | I-805 checked GPT fixture | Native prepared-disk boot | The boot-size fixture and FAT32 ESP reached the production shell under OVMF without an ISO on `qemu64` and `max`. Installer service and restart persistence remain open. |
| D-542 | 03/06 | P0 | Client window ownership | Modal routing | `70e176d` isolates pointer and focus to a visible same-owner modal chain. QA independently exercised the 32-window bound. |
| S-1009 | 01 | P2 | Validated SDK ELF and normal kernel | Isolated native CLI | `9c5064d` exercises SDK output, exit and frame recovery under QEMU on both CPU models. Installation into a running guest remains open. |
| P-718 | 04/06 | P1 | Canonical catalogue statement | Detached signature envelope | `b1b7897` validates the envelope and passes exact bytes to the scoped verifier. Trust keys and native providers remain open. |
| A-544 | 05/06 | P0 | Portable Text Editor | Undo and redo | `bb520d9` implements bounded edit transactions and `b59bb56` binds Undo and Redo in the shared Rust app. |
| A-545 | 05/06 | P0 | A-544 and locale typography | Editor keyboard and toolbar | `690f1af` fits the labels in both locales at 720p and 1080p and scopes shortcuts to the active Editor document. |
| D-543 | 03 | P0 | D-542 modal routing | Workspace focus | `e3c0fd7` tracks roots and resolves the current modal leaf. Atomic family visibility is next. |
| I-519 | 01 | P0 | Shell UI and approved fonts | Shell locale | `408468c` changes rendered panel and overlay labels while retaining exact click bounds in English and Ukrainian. |
| P-719 | 04/06 | P1 | P-718 and trusted public-key input | Local detached-signature tool | `3148afa` checks the RFC vector and verifies a real externally signed index under a pinned scope. Native trust and activation are open. |
| D-544 / D-545 | 03/06 | P0 | D-543 root focus | Workspace activation | `cd7130e` and `72243a0` keep modal families intact and preflight visibility and activation. `68d7a5e` binds the operation to the Rust Desktop session. |
| A-546 | 05/06 | P0 | Directory identity and Files list | Files navigation | `b793ec7` and `a9906e1` restore exact fixture visit state through rendered Back and Forward controls. VFS lookup remains a dependency. |
| A-547 | 05/06 | P0 | Terminal viewport | Scrollback | `0c32cd5` and `cd8c6e3` retain styled rows and isolate the live draft during history browsing. |
| I-520 | 01/06 | P0 | Glyph coverage and software composition | Text paint | `91ac93b` removes temporary pixel buffers for glyphs and passed five byte-exact profile replays. |
| P-808 | 04/06 | P1 | Typed Live Mode | Session receipt model | `3d796ed` binds Live launch/cancel receipts to exact attempts. Native service dispatch and session creation remain open. |
| P-720 | 04/06 | P1 | Exact catalogue trust checkpoint | Local compare-and-persist | `de01ec0` anchors a private Linux directory, serializes peers and acknowledges durability after synchronization. Independent QA passed twelve two-process races. |
| D-546 | 03/06 | P0 | Approved leaf artwork | Boot contour | `03a1f65` uses 376 sampled nodes from the existing master. Artwork stays unchanged and CI regenerates the derived contour to compare it. Native presentation is open. |
| A-548 | 05/06 | P0 | Files history and focus | Keyboard access | `c6ccd2a` uses Up/Down and Enter over the current filtered listing. The host fixture labels and provider boundary remain explicit. |
| S-1010 / D-547 | 01/03 | P2 | SDK static ABI and shared Toolkit controls | Native UI SDK proof | `ab101f0` and the QEMU runner exercised the Silver Birch renderer in guest process memory on both CPU models. Native display and IPC remain open. |
| D-548 | 03/06 | P0 | Original pointer artwork | Cursor palette | `65ad862` preserves the arrow and adds eight two-tone shapes with checked hotspots and clipping. Native input routing remains open. |
| P-721 | 04/06 | P1 | P-719 and P-720 | Signed catalogue activation | `57a3793` and `06609af` bind real local Ed25519 verification to exact catalogue content and durable compare-and-persist. Independent Q-702 checks the early signature gate. |
| P-809 | 04/06 | P1 | P-807 and approved capacity | Verified install inventory | `8616e79` binds verified staged bytes and footprint to the existing execution ticket. Traceable storage allocation and native writes remain open. |
| D-549 | 03/06 | P0 | D-548 cursor palette | Trusted cursor resolution | `e88fafa` derives cursor shape from current capture, decoration, visible client ownership and modal state. Wire and native presentation stay separate. |
| I-521 | 01/06 | P0 | Toolkit focus and localized overlays | Keyboard panel navigation | `3ae0245` navigates actionable rows, renders Toolkit focus and prevents stale notice selection or locked activation. |
| D-550 | 03/06 | P0 | D-549 cursor policy and surface generations | Surface preference | `ad2dff5` binds a small cursor preference to the selected GUI session and live surface owner. IDs remain scoped to the matching router and registry. |
| I-522 | 01 | P0 | Editor geometry and bounded UTF-8 | Grapheme editing | Text Editor and Find use extended grapheme boundaries. Host tests verify combining sequences, safe deletion and input ownership. |
| A-549 | 05/06 | P0 | Files history and focus | Independent Files tabs | `97b7dec` adds four tabs. `87c172b` prevents controls rendered for the previous tab from firing before the next frame. |
| D-551 | 03/06 | P0 | Cursor shape and damage | Versioned cursor redraw | `79a6e9e` avoids unchanged cursor damage while preserving parity at output boundaries and reconfiguration. |
| P-810 | 04/06 | P1 | I-806 and EFI readback | Reusable prepared-media export | `a39a2a0` atomically publishes a new verified GPT/FAT32 image; the wrapper booted the exported media on both CPU models. |
| D-552 | 03/06 | P0 | D-546 approved contour | Software startup stroke | `7dcc246` paints bounded, clipped antialias coverage and preserves the approved mark. Native progress input and presentation remain open. |
| D-553 / S-1011 | 03/01/06 | P2 | D-552 and S-1010 | Native boot contour exercise | `a0a7cff` verifies contour and transparency in Ring 3 memory. Q-713 confirmed exact ELF bytes; both UEFI guest CPU profiles passed. |
| A-550 | 05/06 | P0 | A-549 and portable Files listing | Per-tab sorting and localized navigation | `d793861` and `1d81c59` add name/size sort and English/Ukrainian captions. Q-714 and Q-716 checked scales and stale input. Native VFS remains open. |
| P-722 | 04/06 | P1 | P-721 and durable checkpoint | Authenticated read-only offer | `97b1191` performs a bounded sequence-tagged Store lookup. Q-715 verified real Ed25519 input, exact checkpoint admission and unchanged checkpoint data. |
| A-551 | 05/06 | P0 | A-550 and portable Files listing | Per-tab Files view | `07ed69d` adds List and Tiles from the same filtered listing and identity. Q-718 passed ten focused cases. Native VFS remains open. |
| P-811 | 04/06 | P1 | P-810 and deterministic GPT fixture | Prepared media readback | `5fb71d9` verifies the fixed profile's MBR, both GPT copies and four exact ESP payloads before publication. Q-719 independently replayed positive and damaged fixture controls. |
| S-1012 | 01/06 | P2 | S-1010 and exact report verification | Native UI SDK artifact handoff | Two fresh reports agree on all seven hashes. The exact staged UI ELF passed both native smoke profiles, and a changed byte failed the digest gate. Q-717 independently matched separate-source ELF builds. |
| P-723 | 04/06 | P1 | P-722 and indexed archive checks | Local signed archive verification | `b288305` checks a bounded local archive against an exact signed release. Q-720 passed the positive two-file fixture and altered, stale and incompatible controls. |
| D-554 | 03/06 | P0 | Negotiated client resize | Atomic placement | `7756a22` commits frame and geometry together. Q-722 confirmed old/new damage, stale rejection and retained modal focus. |
| A-552 | 05/06 | P0 | Grapheme editing and live focus | Vertical Editor navigation | `2f85fa0` preserves the logical grapheme column and selection through short CRLF lines. Q-723 verified the repair. |
| D-555 | 03/06 | P0 | Shell geometry and stable AppId | Portable Dock grouping | `34c935c` keeps ordered pins and groups live identities. Q-724 confirmed exact visible prefix and transactional rejection. |
| P-812 | 04/06 | P1 | First-run locale and keyboard model | First-run preference draft | `333f4cf` stages exact versioned draft replacement via a caller-owned durable provider. Q-725 passed 39 installer model tests in memory. |
| D-556 | 01/06 | P0 | Fractional output geometry | Shared fitted raster copying | `94e1320` preserves reference pixels and coordinates, preflights extents and reuses the temporary canvas. Q-726 passed six scale and two snapped-window tests. |
| A-553 | 05/06 | P0 | Bounded Terminal scrollback and window focus | Terminal paging | `72dd07d` binds PageUp/PageDown to the uncovered Terminal. Q-727 confirmed retained output and the combined Node input passed at `4c51669`. Native PTY stays open. |
| P-724 | 04/06 | P1 | P-723 and portable update selection | Authenticated local update report | `640e62c` checks explicit installed evidence under the signed durable checkpoint. Q-728 confirmed all five states, incomplete coverage and no partial report on invalid input. |
| A-554 | 05/06 | P0 | A-551 and independent tab state | Dual-pane Files | `2c4e3c3` keeps independent history and view state. Q-729 verified floating and compact hits and tested stale-action retirement. Native VFS remains open. |
| D-557 | 03/06 | P0 | Silver Birch effects and presenter timing | Per-output effects policy | `b30677a` uses measured frame streaks and memory pressure. Q-731 verified recovery and independent accessibility choices. Presenter binding remains open. |
| I-523 | 01/06 | P0 | D-555 and cover privacy | Dock and covered shell rendering | `5c09e73` shares visual and click identity and makes locked and Welcome frames independent of open apps. Q-730 passed both checks. |
| P-813 | 04/06 | P1 | P-812 first-run draft | Confirmed first-run choices | `061422c` checks the exact reviewed draft on confirmation. Q-732 passed retry, stale and uncertain cases with the in-memory provider. |
| A-555 | 05/06 | P0 | Exact Files entry identity and confirmation | Uncertain mutation reconciliation | `e58322c` blocks repeat rename or unlink after unknown completion. Q-733 verified legacy definite failure retry, unknown, cancel and newer selection identity. Native VFS remains open. |
| D-558 | 03/06 | P0 | Bounded raster fit and workspace membership | Privacy-gated thumbnails | `cedf909` samples live immutable frames only for authorized visible windows and clears denied tiles. Q-734 verified four scoped tests. |
| P-725 | 04/06 | P1 | P-724 and final installed graph | Authenticated dependency plan | `f476714` reports an exact-release plan against complete signed catalogue evidence. Q-735 verified deterministic steps and rejected incomplete or invalid plans. |
| A-556 | 05/06 | P0 | Task Monitor identity and current selection | One-time termination review | `68e3eca` checks exact PID and generation before calling a trusted provider. Q-736 passed ten checks and preserved the row until a new snapshot. |
| D-560 | 01/06 | P0 | Curated fonts and pinned segmentation | Grapheme-safe text wrap and clipping | `9cc7aa1` keeps base and combining characters together between rows and retains existing per-glyph placement. Q-737 passed the layout and oversize controls. |
| D-559 | 03/06 | P0 | D-558 and modal Toolkit focus | Active-workspace overview | `c6d4801` binds real rendered thumbnails to exact live window focus actions. Q-738 verified input and covered-frame privacy. |
| P-814 | 04/06 | P1 | P-813 and anchored storage | Durable first-run fixture | `5464a2f` restores and confirms choices across separate Linux processes. Q-739 verified stale inputs, one competing winner and unchanged catalogue behavior. |
| A-557 | 05/06 | P0 | Trusted Toolkit focus and control scope | Accessible control semantics | `d885474` projects bounded labels and role-specific actions in the active scope without reading text-field values. Q-740 passed 26 tests. |
| S-1013 | 01/06 | P2 | D-558 and S-1012 | Native thumbnail pixels and reproducibility | `16797ed` checks exact thumbnail pixels and locked clearing. Q-741 identified cross-root ordering variance and `419e580` pins a reproducible profile that passed both native guests. |
| D-561 | 03/06 | P0 | Stable workspace identities | Workspace names and exact reorder | `22ff968` preserves memberships and focus under reordering. Q-743 passed 13 workspace checks. |
| P-726 | 04/06 | P1 | P-725 and authenticated archive binding | Exact plan archive verification | `93d63a1` verifies every required archive and payload under the active checkpoint. Q-744 passed three execution-plan shapes and negative coverage, integrity and bounds. |
| P-815 | 04/06 | P1 | P-811 and exact install inventory | Measured EFI inventory | `34f218c` exports four exact measurements after verified readback. Q-746 confirmed stable bytes and refusal without output on damage. |
| A-558 | 05/06 | P0 | Modal focus and A-557 semantics | Single-use confirmation | `6351d98` requires deliberate keyboard focus on Confirm after Q-745 identified an implicit-focus gap. Q-747 passed 33 tests. |
| I-524 | 03/06 | P0 | D-559 and D-561 | Workspace rename and reset | `4b4a8d0` renders bounded session names and retires drafts on cover or workspace changes. Q-748 verified the live controls. |
| S-1014 | 01/06 | P2 | S-1013 and cross-root ELF comparison | Stable native SDK crate metadata | `3b42c78` restricts path-independent disambiguation to first-party native SDK crates. Q-749 matched both independent builds. |
| S-1015 | 01/06 | P2 | P-726 and staged SDK export | Signed CLI archive and QEMU smoke | The disposable signed plan verified the recorded CLI, refused same-length tampering, and supplied the exact ELF to both native guests. |
| A-559 | 05/06 | P0 | A-558 and Editor save baseline | Guarded session restore | `3ba52d2` asks for deliberate confirmation on dirty restore and retires stale targets. Q-750 verified preserved edits across lock and dismissal. |
| A-560 | 05/06 | P0 | A-554 and scoped keyboard ownership | Files pane keyboard focus | `9846a7e` switches panes only in focused Split and invalidates old click targets. Q-754 passed Files, Editor, Terminal and Node regressions. |
| P-816 | 04/06 | P1 | P-815 and approved file inventory | Read-only EFI fixture dispatch | `b872d54` feeds real measured files and revalidated capacity into the model. Q-753 verified safe refusal without touching fixture bytes. |
| I-525 | 03/06 | P0 | I-524 and stable workspace lifecycle | Workspace management | `a7ffef5` adds bounded create, select and empty-workspace removal. `aac2517` binds tab hits to the painted identities. Q-755 verified stale identity refusal and covered-frame retirement. |
| A-561 | 05/06 | P0 | A-560 and per-pane navigation | Editable Files locations | `d24a924` routes exact canonical fixture paths to the focused pane. Q-756 passed 14 checks. |
| D-562 | 03/06 | P0 | D-561 and bounded workspace definitions | BNWS v1 record | `c26a205` stores names, order and active ordinal. Q-757 passed 16 cases with fresh runtime identities on restore. |
| P-817 | 04/06 | P1 | P-726 and immutable archive admission | Verified plan payload handoff | `6de92a8` projects borrowed verified payloads with the exact plan. Q-758 passed the signed fixture and scope checks. |
| A-562 | 05/06 | P0 | A-556 and bounded process views | Task Monitor keyboard navigation | `f558e54` moves through sorted visible fixture rows by exact identity. Independent QA verified recycled PID and active overlay behavior. |
| I-526 | 03/06 | P0 | I-525 and D-561 | Desktop reorder | `abf4520` reorders by stable identity with the Rust-rendered panel. Independent QA passed seven cases. |
| D-563 | 01/06 | P0 | GUI registry and live receiver ownership | Receiver-bound surface damage | `e1ac2f9` checks the producer before rectangle decoding and the receiver lifetime again at consumption. Independent QA passed 43 protocol tests. |
| P-818 | 04/06 | P1 | P-817 and provider geometry | Staging capacity preflight | `f3497c5` checks per-file and reserve rounding without old payload credit. Q-759 passed exact-fit, shortfall and overflow cases. |
| A-563 | 05/06 | P0 | A-562 and rendered row map | Stable Task Monitor pointer selection | `bc89044` resolves full painted process identities and retires clicks on stale sort, cover and close. Independent QA passed five exact cases. |
| A-564 | 05/06 | P0 | Toolkit text buffer and Calculator | Editable Calculator expression | `9d4735d` shares caret and bounded grapheme editing between visible controls and text input. Independent QA passed nine tests. |
| D-564 | 03/06 | P0 | D-562 and atomic window family visibility | Workspace move without following | `8319d4d` preserves active workspace and unrelated focus. QA passed 19 renderer workspace tests. |
| A-565 | 05/06 | P0 | Terminal Scrollback and bounded input transfer | Portable visible Terminal selection | `7b398c2` borrows exact UTF-8 visible rows and a caller-owned sink. QA passed 25 unit tests and one compile-fail check. |
| P-819 | 04/06 | P1 | P-816 and exact measured file fit | EFI fixture dispatch record | `6893735` provides repeatable fixed evidence and revalidates capacity. QA passed 46 tests. Native writing remains gated. |
| S-1016 | 01/06 | P2 | P-817 and signed SDK smoke | Direct verified ELF export | `f30b452` exports the exact root executable directly from the guarded plan. Independent OpenSSL replay and both lead QEMU profiles passed. |
| D-566 | 01/06 | P0 | D-563 and the portable buffer pool | Immutable receiver frame queue | `010a57d` binds backing extent and damage to the exact queued serial. Independent QA passed 46 protocol cases. |
| I-527 | 03/06 | P0 | D-564 and authenticated shell state | Workspace transfer selector | `c98464a` moves the exact focused family to a deliberate destination. Independent QA passed ten panel cases. |
| P-820 | 04/06 | P1 | P-818 and the transaction receipt model | Verified Stage admission | `b8f9d5d` supplies immutable plan payloads only to the exact pending Stage ticket. Independent QA passed 81 unit and three compile-fail tests. |
| D-565 / A-566 | 03/05 | P0 | Owner resumes development | Workspace persistence and Terminal selection interaction | Proposals only. The owner stopped active development before either implementation started. |
