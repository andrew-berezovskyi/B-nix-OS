# Branding and publication status

The [branding specification](BRANDING_SPEC.md) incorporates the final approved leaf. See [brand guidelines](BRAND_GUIDELINES.md) for usage and the [asset inventory](../branding/README.md) for export commands.

| Area | Evidence and current state |
| --- | --- |
| Approved logo | The original PNG is preserved. The approved asymmetrical leaf is traced as a Bézier SVG with a transparent central vein. Four approved colorways and standalone, horizontal, and stacked SVGs are available. |
| Asset package | Includes 40 transparent icon PNGs, SVG/PNG/ICO favicons, light and dark interface assets for boot, system menu, taskbar, Dock, and installer, a GitHub banner, and a 1280 × 640 preview used for website Open Graph. Interface assets are prepared for future kernel and desktop integration. |
| Repository presentation | The README and website use the final leaf. The GitHub description, topics, Discussions with default categories, and private vulnerability reporting were verified. |
| Website | Eleven static pages under the GitHub Pages project subpath. The site reads milestone status from the kernel documentation and the downloads index from GitHub Releases. |
| GitHub repository Social Preview | The upload still requires an authenticated repository settings browser session for the approved account. The available browser showed a signed-out 404. Use the prepared `branding/social/preview.png`. |
| Public binaries | Release synchronization returned zero published releases. The manual workflow targets an existing draft. Upload into a real draft remains unverified. |
| Performance | Lighthouse is a target per the specification. See the [handoff](RESUME.md) for publication and remaining checks. |

## Verification

| Command or check | Observed result |
| --- | --- |
| `npm run lint`, `npm run check`, `npm run build` | Exit 0. Astro checked 28 files with zero diagnostics and built 11 pages. |
| `npm run check:links` | Exit 0. Validated 296 local links and assets. |
| `npm test` | Exit 0. Nine Chromium tests passed. Coverage includes 390, 768, 1440 and 1920 px, light and dark accessibility smoke tests, keyboard navigation, theming, and documentation filtering. |
| `npm run export:brand`, `node scripts/verify-brand.mjs` | Exit 0. Validated 40 transparent PNGs, seven ICO layers, transparent vein samples, and 98.25% silhouette overlap with the approved source. |
| Visual comparison | Inspected the raster and vector together and checked the 16–64 px marks in light and dark themes. The original silhouette is used at all sizes. The verifier generates `website/test-results/brand/comparison.png`. |
