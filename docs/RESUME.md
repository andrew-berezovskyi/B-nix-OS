# Session handoff

The kernel and presentation tracks have independent restart points.

| Track | Current state | Resume documentation |
| --- | --- | --- |
| Kernel | M0–M3 verified in QEMU. M4 proves real AP dispatch and VirtIO DMA with GPT recovery. Next steps are multi-AP state stress, FAT32 over the verified block path, production SMP scheduling and VFS. | [Kernel handoff](RESUME_KERNEL.md) · [Status](STATUS.md) · [Specification](SPEC.md) |
| Branding and website | Final brand and GitHub Pages published. Verified draft release attachments and OS artwork integration remain open. | [Branding handoff](RESUME_BRANDING.md) · [Status](BRANDING_STATUS.md) · [Specification](BRANDING_SPEC.md) |

1. Read [AGENTS.md](../AGENTS.md), verify the GitHub identity `andrew-berezovskyi`, and confirm `origin` is `https://github.com/andrew-berezovskyi/B-nix-OS.git`.
2. Inspect the active branch and all active worktrees, fetch current remote refs, and read the relevant handoff before starting changes. Git Credential Manager selects the protected credential in this Windows checkout. Keep credentials outside tracked files.
3. Preserve the legacy refs and the open [legacy Linux hybrid PR](https://github.com/andrew-berezovskyi/B-nix-OS/pull/1) separately. Its latest legacy checks passed. The branch predates the active independent Rust architecture.
4. Read the [team roster](coordination/TEAM.md), [task board](coordination/BOARD.md), and [integration record](coordination/INTEGRATION.md) before restarting parallel work. Verify checkpoint commits before starting any replacement workers.
