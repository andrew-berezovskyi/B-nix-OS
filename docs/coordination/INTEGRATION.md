# Integration record

## Starting checkpoint

The coordinator verified the protected `andrew-berezovskyi` account, fetched the stated origin and confirmed that `origin/main` and the active checkout matched at `0d2d8b73ae19566fd664e9be7716a696ce2f4ec2`. The existing main and branding worktrees were preserved. The three specialist branches started from that same baseline.

The archived execution plan SHA-256 is `602305dbc4ab69ed0f9656b97cf494052c7e8a54c35b8ef0e97592f9afc8abef`. [The separate desktop specification](../M5_DESKTOP_SPEC.md) contains Appendix A from its title through its end marker.

## Merge order

Review and test desktop and platform preparation as freestanding libraries. Integrate the kernel slice with the guest verifier after reviewing feature gating and every exit path. Run shared host, build and relevant guest regressions against the combined tree. Record tested commits here and update [project status](../STATUS.md) before advancing any milestone gate.
