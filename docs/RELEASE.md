# Release status

`2.0.0-dev` is a kernel development build. Create a QEMU image with `cargo xtask image`. The ISO contains the pinned Limine license. A release requires approval from the owner, verified checksums, acceptance evidence, and current notices. See [STATUS.md](STATUS.md).

For an authorized release, create a Git tag and a matching draft GitHub release. Dispatch [Verify draft release assets](https://github.com/andrew-berezovskyi/B-nix-OS/actions/workflows/release-assets.yml) with the tag. The workflow builds the tagged source, runs QEMU regressions, verifies SHA-256, and attaches the image, checksum and source metadata to the existing draft. Review the assets before publishing the draft. Publishing refreshes the website's release index. Current development images in CI are separate from published releases.
