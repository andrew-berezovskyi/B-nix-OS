# Session handoff

## Start here

1. Confirm the checkout, local changes, and current `origin/main`. Read [AGENTS.md](../AGENTS.md), [SPEC.md](SPEC.md), [STATUS.md](STATUS.md), and the current architecture decisions before changing the kernel. Read [BRANDING_SPEC.md](BRANDING_SPEC.md) and [BRANDING_STATUS.md](BRANDING_STATUS.md) before changing presentation.
2. Verify the GitHub account is `andrew-berezovskyi` and the remote is `https://github.com/andrew-berezovskyi/B-nix-OS.git`. This Windows checkout uses repository-local Git identity and Git Credential Manager. Keep protected credentials outside tracked files.
3. Resume at the earliest unverified item in each track and update this handoff with tests, remaining work, and publication evidence.

## Kernel

The `d841d5d` guarded-stack change adds an independent 64 KiB BSP stack and unmapped guards for that stack, RSP0, and the double-fault, NMI, and machine-check IST stacks. The Rust memory and architecture code, linker layout, QEMU harness, and acceptance documentation changed. See [STATUS.md](STATUS.md) for commands, checksums, and log paths.

Local verification passed 10 host tests and 23 QEMU cases, including a real BSP guard fault handled on IST1 and a 6144 MiB high-memory profile. The normal ISO and ELF reproduced in a separate source directory. The M2 kernel heap is the next slice. Preserve separate frame and heap ownership, test alignment, memory recovery, and exhaustion, then run the M2 and M1 regression suites before marking M2 verified. [Guarded-stack Actions run](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49768725947)

## Branding and website

The original branding pause checkpoint is `6323e93`. The updated website, final leaf asset package, and export verification are on the branding track. The [brand status](BRANDING_STATUS.md) records verified results and remaining items.

- Changed `AGENTS.md`, `README.md`, `branding/`, `website/`, the website and kernel workflow filters, and branding, website, release, design-system, and handoff documentation.
- The logo raster is `branding/source/approved-logo.png`; `branding/logos/birch-leaf.svg` is the vector master. Use the commands in [WEBSITE.md](WEBSITE.md) to verify the project subpath and reproduce the assets.
- The remaining repository Social Preview operation is uploading `branding/social/preview.png` with the approved account in repository settings. The browser session available during verification was signed out.
- Release asset upload awaits an owner-prepared draft. Do not publish unverified binaries. Check live deployment and Lighthouse separately from the local browser suite.
- The previous failed website run on `codex/branding-site` was ESLint failing to parse Astro frontmatter and TypeScript. The explicit TypeScript parser configuration fixes all seven reported errors. [Failed checkpoint run](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49669885443)
