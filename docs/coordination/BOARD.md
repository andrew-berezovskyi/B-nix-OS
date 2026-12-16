# Task board

The starting baseline is `0d2d8b7`. M0–M2 are verified. M3 is in progress. M4–M9 preparation runs in parallel under the [owner's execution plan](EXECUTION_PLAN.md). Milestone acceptance follows [the master specification](../SPEC.md) and [the M5 specification](../M5_DESKTOP_SPEC.md).

| Task | Owner | State | Writable paths and acceptance |
| --- | --- | --- | --- |
| I-301 | 01 | IN PROGRESS | Coordination docs, shared workspace, CI and VM runner. Review worker changes and validate the combined build and prior QEMU cases before main integration. |
| K-301 | 02 | IN PROGRESS | `kernel/**`, `agents/02-kernel.md`. Preserve individual process x87/SSE and FS/GS state at user transitions. Verify state preservation, clean sibling state and cleanup in QEMU. |
| P-401 | 04 | VERIFIED COMPONENT | `crates/bnix-gpt/**`, `agents/04-platform.md`. Six cases and an independently generated regular-file image verified bounded GPT decoding at `5b17813`. Native device integration is pending. |
| P-402 | 04 | IN PROGRESS | `crates/bnix-gpt/**`, `agents/04-platform.md`. Read-only block interface with exact reads and deterministic GPT copy selection. |
| D-501 | 03 | VERIFIED COMPONENT | `crates/bnix-render/**`, `agents/03-desktop.md`. Six host reference tests and the freestanding compile passed at `95a6540`. Native graphics integration is pending M3 and M4. |
| D-502 | 03 | VERIFIED COMPONENT | `crates/bnix-render/**`, `agents/03-desktop.md`. Four damage tracking cases passed at `d175a6c`. Native integration is pending. |
| D-503 | 03 | IN PROGRESS | `crates/bnix-gui-protocol/**`, `agents/03-desktop.md`. Bound and validate versioned GUI frame headers and handshake encoding. |

After K-301, build scheduler-owned contexts and verify real preemption, waits and independent processes. After P-401, prepare the typed block device interface for the first disposable VirtIO storage VM. After D-501, prepare bounded damage tracking. Kernel integration of those platform or desktop components follows the corresponding milestone entry requirements.
