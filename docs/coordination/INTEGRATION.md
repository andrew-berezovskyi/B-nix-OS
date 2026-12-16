# Integration record

## Starting checkpoint

The coordinator verified the protected `andrew-berezovskyi` account, fetched the stated origin and confirmed that `origin/main` and the active checkout matched at `0d2d8b73ae19566fd664e9be7716a696ce2f4ec2`. The existing main and branding worktrees were preserved. The three specialist branches started from that same baseline.

The archived execution plan SHA-256 is `602305dbc4ab69ed0f9656b97cf494052c7e8a54c35b8ef0e97592f9afc8abef`. [The separate desktop specification](../M5_DESKTOP_SPEC.md) contains Appendix A from its title through its end marker.

## Merge order

Review and test desktop and platform preparation as freestanding libraries. Integrate the kernel slice with the guest verifier after reviewing feature gating and every exit path. Run shared host, build and relevant guest regressions against the combined tree. Record tested commits here and update [project status](../STATUS.md) before advancing any milestone gate.

| Task | Worker checkpoint | Evidence |
| --- | --- | --- |
| D-501 | `95a65409c4d3299ba9554510849068de549ea41d` | Six renderer reference tests, formatting, host and freestanding Clippy, and `x86_64-unknown-none` library build exited zero in the desktop worktree. See [the desktop handoff](agents/03-desktop.md). |
| D-502 | `d175a6cce5d394e3666b38e2b3802058ffe1be14` | Four additional damage tracking cases passed with host and freestanding builds. |
| P-401 | `5b17813e301fc147457a36c061ca2f58c20ddf1e` | Six host cases, strict Clippy, freestanding build, and independently generated primary/backup GPT fixture passed. See [the platform handoff](agents/04-platform.md). |

On the lead worktree, `cargo xtask fetch`, `cargo xtask doctor`, and `cargo xtask test --suite initramfs` exited zero against the starting kernel. All eight QEMU cases passed in the 256 MiB, one-vCPU OVMF profile. See `target/bnix/team-baseline.log`.
