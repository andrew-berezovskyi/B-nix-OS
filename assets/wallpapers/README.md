# Liquid Silver wallpapers

These original B-nix OS wallpapers use curved silver and graphite surfaces with a restrained sage ribbon. The light and dark palettes are defined independently in the source. The composition contains no lettering, symbols, scenery, or borrowed art. It is desktop artwork, not a screenshot.

## Offline export

The generator uses Python 3 and its standard-library zlib. It needs no network, font, renderer, or external assets. All geometry, palette interpolation and dithering use integer arithmetic.

```sh
python3 assets/wallpapers/export_liquid_silver.py --size 4k --output target/wallpapers/4k
python3 assets/wallpapers/verify_liquid_silver.py --size 4k --input target/wallpapers/4k
```

Use `--size 1080p` or `--size preview` for 1920×1080 or 960×540. The exporter saves opaque RGB PNGs and a manifest of output dimensions, byte lengths and hashes in the supplied output directory. The source, documentation and [reference metadata](liquid-silver-reference.json) are tracked. Generated images belong in ignored build output.

| Profile | Light PNG | Dark PNG | Decoded RGB bytes per image |
| --- | ---: | ---: | ---: |
| 3840×2160 | 1,602,363 | 1,313,300 | 24,883,200 |
| 1920×1080 | 496,000 | 419,778 | 6,220,800 |
| 960×540 | 165,805 | 140,676 | 1,555,200 |

Verification independently checks the PNG profile, checksum, bounded decoded dimensions, exact RGB hash and expected light/dark separation in the upper desktop area. Add `--exact-png` when reproducing the recorded Python/zlib environment to compare the compressed file bytes. Decoded hashes are the artwork identity across zlib versions.

Prefer an output-appropriate variant and a centered fill crop. The 4K version requires 33,177,600 bytes if expanded to a premultiplied RGBA surface. It is a reference master rather than a requirement to ship all generated sizes. Render actual panels and text with their semantic surfaces and contrast rules; the artwork is not an accessibility guarantee. Native packaging, decoding and display timing still require integration.
