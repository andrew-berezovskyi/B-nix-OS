# Session handoff

The kernel and presentation tracks have independent restart points.

For M4, start with the [December 30 capacity pause](checkpoints/2026-12-30.md#capacity-pause) on `codex/m4-dec30-handoff` and the [kernel handoff](RESUME_KERNEL.md). Verify available space before any build. Do not promote the review stack or change main.

Historical references include the [December 21 M4 checkpoint and resumption](checkpoints/2026-12-21.md), [December 20 M4 evidence](checkpoints/2026-12-20.md), [December 20 M4 reference inventory](checkpoints/2026-12-20-refs.md) and the [December 17 stabilization checkpoint](checkpoints/2026-12-17.md) and its branch inventory. They record the owner priorities, verified revisions, retained branches, actual failed verdicts and integration sequence.

| Track | Current state | Resume documentation |
| --- | --- | --- |
| Kernel | M0–M3 verified in QEMU. The owner resumed M4 implementation and requires candidate review before merging into main. Production SMP and persistent VFS acceptance remain open. | [M4 integration handoff](M4_RESUME_AND_INTEGRATION.md) · [Kernel handoff](RESUME_KERNEL.md) · [Status](STATUS.md) · [Specification](SPEC.md) |
| Desktop, packages, installer and SDK | Interactive M5 host session, M7 offline Store and transaction models, M8 fixture setup and M10 SDK examples. Native acceptance is open. | [High-level handoff](RESUME_HIGH_LEVEL.md) · [Native integration master plan](NATIVE_INTEGRATION_MASTER_PLAN.md) · [Owner's parallel plan](coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) |
| Branding and website | Final brand and GitHub Pages published. Verified draft release attachments and OS artwork integration remain open. | [Branding handoff](RESUME_BRANDING.md) · [Status](BRANDING_STATUS.md) · [Specification](BRANDING_SPEC.md) |

1. Read [AGENTS.md](../AGENTS.md), verify the GitHub identity `andrew-berezovskyi`, and confirm `origin` is `https://github.com/andrew-berezovskyi/B-nix-OS.git`.
2. Inspect the active branch and all active worktrees, fetch current remote refs, and read the relevant handoff before starting changes. Git Credential Manager selects the protected credential in this Windows checkout. Keep credentials outside tracked files.
3. Preserve the legacy refs and the open [legacy Linux hybrid PR](https://github.com/andrew-berezovskyi/B-nix-OS/pull/1) separately. Its latest legacy checks passed. The branch predates the active independent Rust architecture.
4. Read the [team roster](coordination/TEAM.md), [task board](coordination/BOARD.md), and [integration record](coordination/INTEGRATION.md) before restarting parallel work. Verify checkpoint commits before starting any replacement workers.
