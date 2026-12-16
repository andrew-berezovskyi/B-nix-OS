# Design system

## Silver Birch

| Brand token | Hex |
| --- | --- |
| Carbon Black | `#0E1013` |
| Midnight Graphite | `#121316` |
| Graphite | `#2B2F36` |
| Birch Sage | `#AAB4A0` |
| Birch Mist | `#C7D0C2` |
| Silver White | `#F6F7F9` |
| Pure White | `#FFFFFF` |

The official standalone leaf uses a transparent vein, with Carbon Black for light backgrounds and Pure White for dark backgrounds. Birch Sage and Birch Mist are secondary variants. See [brand guidelines](BRAND_GUIDELINES.md) for the exact lockups and asset sizes.

The website uses local Manrope Variable and a system monospace fallback for code. Semantic tokens in `website/src/styles/site.css` define light and dark surfaces, panels, text, links, borders, focus, and status. Light semantic text, links, and focus use `#49534F`, `#354B37`, and `#405B42`. Light status colors are `#32553C`, `#744915`, and `#9D2F36` for success, warning, and error. Dark status colors are `#A8CCAE`, `#E6BF88`, and `#F0A5AA`. Keep brand accents restrained and verify WCAG contrast when changing surface or foreground tokens.

## Desktop

B-nix Desktop will use original visual assets, semantic color tokens, keyboard access, light and dark themes, and English and Ukrainian localization. Legacy assets require provenance and license review before reuse. See [SPEC.md](SPEC.md) for the approved design direction. The current image displays a bootstrap indicator through the boot framebuffer.
