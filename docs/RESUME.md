# Session handoff

Development is paused. The last implementation baseline is `4901df6` on `main`. The kernel and presentation tracks have independent restart points.

| Track | State at pause | Resume documentation |
| --- | --- | --- |
| Kernel | M0–M2 verified in QEMU. M3 begins with a controlled Ring 3 transition and return. | [Kernel handoff](RESUME_KERNEL.md) · [Status](STATUS.md) · [Specification](SPEC.md) |
| Branding and website | Final brand and GitHub Pages published. Verified draft release attachments and OS artwork integration remain open. | [Branding handoff](RESUME_BRANDING.md) · [Status](BRANDING_STATUS.md) · [Specification](BRANDING_SPEC.md) |

1. Read [AGENTS.md](../AGENTS.md), verify the GitHub identity `andrew-berezovskyi`, and confirm `origin` is `https://github.com/andrew-berezovskyi/B-nix-OS.git`.
2. Inspect the active branch and all active worktrees, fetch current remote refs, and read the relevant handoff before starting changes. Git Credential Manager selects the protected credential in this Windows checkout. Keep credentials outside tracked files.
3. Preserve the legacy refs and the open [legacy Linux hybrid PR](https://github.com/andrew-berezovskyi/B-nix-OS/pull/1) separately. Its latest legacy checks passed. The branch predates the active independent Rust architecture.

The pause checkpoint updates `AGENTS.md`, `ROADMAP.md`, `docs/STATUS.md`, `docs/BRANDING_STATUS.md`, and these three handoff files. Implementation and release assets are unchanged.
