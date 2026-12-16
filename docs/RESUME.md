# Session handoff

Development resumed from checkpoint `0fedaf1`. The kernel and presentation tracks have independent restart points.

| Track | Current state | Resume documentation |
| --- | --- | --- |
| Kernel | M0–M2 verified in QEMU. M3 has private roots, checked user copies, native syscalls, and process-local exit and fault handling. The next slice is checked ELF64 loading. | [Kernel handoff](RESUME_KERNEL.md) · [Status](STATUS.md) · [Specification](SPEC.md) |
| Branding and website | Final brand and GitHub Pages published. Verified draft release attachments and OS artwork integration remain open. | [Branding handoff](RESUME_BRANDING.md) · [Status](BRANDING_STATUS.md) · [Specification](BRANDING_SPEC.md) |

1. Read [AGENTS.md](../AGENTS.md), verify the GitHub identity `andrew-berezovskyi`, and confirm `origin` is `https://github.com/andrew-berezovskyi/B-nix-OS.git`.
2. Inspect the active branch and all active worktrees, fetch current remote refs, and read the relevant handoff before starting changes. Git Credential Manager selects the protected credential in this Windows checkout. Keep credentials outside tracked files.
3. Preserve the legacy refs and the open [legacy Linux hybrid PR](https://github.com/andrew-berezovskyi/B-nix-OS/pull/1) separately. Its latest legacy checks passed. The branch predates the active independent Rust architecture.
