# Brand assets

The owner-supplied image is preserved as [approved-logo.png](source/approved-logo.png). Its SHA-256 is `bfa75abb56c4a741691cb63fafd04b8c96f8017de0f15c2a53a68cd5ca148acd`. The approved leaf was traced into Bézier segments from the dark raster silhouette. The thin upper vein was joined into a continuous transparent channel and minor edge noise was removed. See [the guidelines](../docs/BRAND_GUIDELINES.md).

Edit the [master SVG](logos/birch-leaf.svg) only to incorporate explicitly approved corrections. The wordmark outlines come from Manrope Latin, weight 700, and retain the exact **B-nix OS** lettering. The upstream license is in [source/manrope-OFL.txt](source/manrope-OFL.txt). Source artwork and export tooling are separate from the OS build.

```sh
cd website
npm ci
npx playwright install chromium
npm run export:brand
node scripts/verify-brand.mjs
```

The exporter regenerates monochrome SVGs, light/dark adaptive lockups, transparent PNGs, ICO, banners, social art, and OS integration assets. The verifier measures native-resolution silhouette overlap against the untouched original and prepares a comparison sheet with actual-size samples. Playwright's pinned Chromium is the reference rasterizer. Set `BROWSER_PATH` to use another Chromium executable for local checks.

| OS surface | Target PNG size | Variants |
| --- | ---: | --- |
| Boot screen | 512 px | Carbon Black and Pure White |
| System menu | 24 px | Carbon Black and Pure White |
| Taskbar | 32 px | Carbon Black and Pure White |
| Dock | 128 px | Carbon Black and Pure White |
| Installer | 256 px | Carbon Black and Pure White |

Each OS surface also has a scalable SVG. These assets are available for later integration. Current kernel, boot media, and graphical milestones retain their existing behavior.
