# Task board

The starting baseline is `0d2d8b7`. M0–M2 are verified. M3 is in progress. M4–M9 preparation runs in parallel under the [owner's execution plan](EXECUTION_PLAN.md). Milestone acceptance follows [the master specification](../SPEC.md) and [the M5 specification](../M5_DESKTOP_SPEC.md).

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
| K-304 | 02 | CHECKPOINTED | Bounded event/deadline membership at `ce14e07`. Eight combined queue tests passed. Device input, timeout and reap are not connected. |
| K-305 | 02 | IN PROGRESS | Actual sleeper and sibling execution through the PIT deadline path in a distinct VM. No public sleep ABI in this assignment. |
| I-302 | 01 | VERIFIED VM SLICE | Native runtime and `/bin/shell -c` run through the existing ELF64 loader. QEMU checked five actual exits and exact frame recovery at `606b892`. |
| P-403 / P-404 | 04 | VERIFIED COMPONENT | Read-only VirtIO block wire contract and split-ring ownership policy. Eight host tests at `a283f99` include 65,536 completion cycles. Native PCI and DMA remain open. |
| D-504 / D-505 | 03 | VERIFIED COMPONENT | Checked surface descriptions and bounded damage payloads at `023d660`. Twelve GUI protocol tests and a freestanding build passed. |
| D-506 | 03 → 05 | VERIFIED COMPONENT | Silver Birch theme tokens at `d89cd73`. Apps takes design system ownership after this checkpoint. |
| D-507 | 03 | VERIFIED COMPONENT | Window stacking, clipping and focus fallback at `5ef73f8`. Four new renderer tests passed. |
| P-405 | 04 | IN PROGRESS | Modern VirtIO PCI capability traversal and BAR range validation from bounded config bytes. |
| A-501 | 05 | VERIFIED COMPONENT | Calculator engine `7a02b41`. Four host tests and a freestanding build passed. |
| A-502 | 05 | VERIFIED COMPONENT | Focus traversal and modal restoration `68797ce`. Four host tests and a freestanding build passed. |
| Q-601 / Q-602 | 06 | VERIFIED REVIEW | Independent clean builds, memory-high, extended state and corrected scheduler VM evidence. QA handoff at `767a648`. |
| Q-603 | 06 | IN PROGRESS | Independent review of storage and graphics component ownership and validation invariants. |

Next, wire resumable per-thread state and the K-302 queue to the BSP timer, then verify real preemption and independent processes. Platform's next eligible integration is the first real VirtIO storage read through the portable block interface after M3 acceptance. Desktop can design bounded surface descriptors independently before the M5 entry gate. Keep native integration behind the corresponding milestone requirements.
