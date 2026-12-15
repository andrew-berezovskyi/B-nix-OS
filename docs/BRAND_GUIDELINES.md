# B-nix OS brand guidelines

## Name and voice

Use **B-nix OS** in titles, navigation and prose. Describe it as an independent x86-64 operating system in development. Explain the Rust kernel and verified capabilities directly. Use English for public presentation. The operating system still plans multilingual support. Read [BRANDING_SPEC.md](BRANDING_SPEC.md) for the approved direction.

## Temporary identity

The final artwork is owner-supplied. The approved direction combines the Latin B and a restrained birch reference. The current typographic identity is temporary and makes no claim to be the final mark.

| Asset | Canonical source | Use |
| --- | --- | --- |
| Wordmark | [wordmark.svg](../branding/logos/wordmark.svg) | Primary repository presentation |
| Typographic favicon | [favicon.svg](../branding/icons/favicon.svg) and [favicon.png](../branding/icons/favicon.png) | Browser tabs and PNG fallback |
| Social artwork | [preview.svg](../branding/social/preview.svg) and [preview.png](../branding/social/preview.png) | GitHub Social Preview and Open Graph, 1280 × 640 |

Keep clear space around the wordmark of at least half the height of the capital B. Use the full wordmark at 112 CSS pixels wide or larger. Use the square typographic favicon at 16 pixels and above, and review its final replacement at both 16 and 32 pixels. Keep proportions fixed. Do not add effects, decorative outlines, unapproved colors, or artwork implying an approved logo.

## Replacing the wordmark

1. Review the supplied source and confirm permission to distribute it. Verify the artwork on light and dark surfaces and at favicon sizes.
2. Replace `branding/logos/wordmark.svg` with the approved horizontal lockup, or add explicit variants and update the README and site header/footer together. Keep alternative text **B-nix OS**.
3. Replace `branding/icons/favicon.svg`. Update `branding/social/preview.svg` with the approved mark and export PNGs using `npm run export:social` from `website/`. The website copies from `branding/` at build time. Upload the same 1280 × 640 PNG in the GitHub repository Social Preview setting.
4. Add final black, white, stacked, standalone, theme and PNG variants as approved. Application icons and the boot logo belong to their relevant OS milestones. Update the asset inventory and verify type checking, links, rendering, and theme contrast.

Use the [Silver Birch tokens](DESIGN_SYSTEM.md). Keep a single canonical source per asset and treat PNGs as exports.
