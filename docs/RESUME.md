# Session handoff

## Start here

1. Confirm the checkout, local changes, and current `origin/main`. Read [AGENTS.md](../AGENTS.md), [SPEC.md](SPEC.md), [STATUS.md](STATUS.md), and the current architecture decisions before changing the kernel. Read [BRANDING_SPEC.md](BRANDING_SPEC.md) and [BRANDING_STATUS.md](BRANDING_STATUS.md) before changing presentation.
2. Verify the GitHub account is `andrew-berezovskyi` and the remote is `https://github.com/andrew-berezovskyi/B-nix-OS.git`. This Windows checkout uses repository-local Git identity and Git Credential Manager. Keep protected credentials outside tracked files.
3. Resume at the earliest unverified item in each track and update this handoff with tests, remaining work, and publication evidence.

## Kernel

M2 is verified. Guarded-stack commit `d841d5d` establishes an independent 64 KiB BSP stack and five lower guard pages. Heap commit `3b4fa5e` adds a guarded 256 KiB RW/NX mapping and a layout-aware buddy allocator with coalescing, accounting, and recoverable exhaustion. Changes span `crates/bnix-memory/src/heap.rs`, `kernel/src/memory/`, `kernel/src/main.rs`, `xtask/src/`, and the architecture, security, and verification notes.

All 12 host tests and 24 QEMU cases passed. The 6 GiB case used real physical frame `0x100001000`. The 256 MiB heap case completed 10,000 allocation cycles and recovered the entire arena with zero live allocations. The production 256 MiB image booted and both ISO and ELF hashes matched between separate source paths. The initial OOM probe was corrected to call `GlobalAlloc` directly before the full regression rerun. [Kernel CI for M2](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49770756601)

See [STATUS.md](STATUS.md) for commands, profiles, checksums, and log paths. Start M3 with a controlled Ring 3 transition and return through a kernel-owned entry point. Then verify user/kernel memory permissions, a checked syscall entry, and task lifecycle against [the M3 acceptance criteria](SPEC.md). M3 implementation has yet to start.


## Branding and website

The original branding pause checkpoint is `6323e93`. The updated website, final leaf asset package, and export verification are integrated into `main` at `d72918e`. The [official site](https://andrew-berezovskyi.github.io/B-nix-OS/) was deployed through [GitHub Pages](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49769946210). The [brand status](BRANDING_STATUS.md) records verified results and remaining items.

- Changed `AGENTS.md`, `README.md`, `branding/`, `website/`, the website and kernel workflow filters, and branding, website, release, design-system, and handoff documentation.
- The logo raster is `branding/source/approved-logo.png`; `branding/logos/birch-leaf.svg` is the vector master. Use the commands in [WEBSITE.md](WEBSITE.md) to verify the project subpath and reproduce the assets.
- Uploaded `branding/social/preview.png` with the approved account and verified the saved image in repository settings.
- Release asset upload awaits an owner-prepared draft. Do not publish unverified binaries. The Pages deployment passed HTTP checks for the project routes and branding assets and all nine Chromium tests. The deployed URL is set as the repository homepage. Lighthouse scored 100 for performance, accessibility, best practices, and SEO in the local and live mobile and desktop audits.
- The previous failed website run on `codex/branding-site` was ESLint failing to parse Astro frontmatter and TypeScript. The explicit TypeScript parser configuration fixes all seven reported errors. [Failed checkpoint run](https://github.com/andrew-berezovskyi/B-nix-OS/actions/runs/49669885443)

## Other branch history

The open [legacy Linux hybrid PR](https://github.com/andrew-berezovskyi/B-nix-OS/pull/1) uses `codex/stabilize-b-nix`. Its latest Linux and legacy boot workflows passed. Preserve it separately because it predates the independent Rust architecture in the current specification.
