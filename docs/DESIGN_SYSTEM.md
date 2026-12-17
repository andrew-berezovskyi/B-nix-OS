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

B-nix Desktop uses the approved Silver Birch palette as the basis for independent light, dark, and high-contrast semantic color roles. The portable Toolkit gets its color roles from `bnix-ui-theme::Mode` and its shared spacing, radii, control heights, focus width, and text metrics from `bnix-ui-theme::tokens`. UI text selects Inter and code selects JetBrains Mono. The metrics are logical design values. The Toolkit adapter applies output scale to geometry and text before presentation.

| Token group | Initial values |
| --- | --- |
| Spacing | 4, 8, 12, 16, 24, 32 logical px |
| Corner radius | 4 for menu rows, 8 for controls, 12 for menus, 16 for panels |
| Control and menu row | 36 and 32 logical px |
| Body, caption, heading | 14/20, 12/16, and 20/28 size/line-height |
| Border and focus width | 1 and 2 logical px |

`bnix-ui-theme::controls` resolves button, text field, switch, menu, and menu item appearance from caller-owned state. It paints bounded software surfaces with `bnix-render` and clips writes to damage. Disabled state suppresses focus decoration. Error fields retain their error outline when focused. Checked switches move the thumb. Selected menu rows retain the semantic selection pair. The host tests check text, borders, focus, indicator contrast, and pixel placement in light and dark modes with odd stride.

Native Toolkit integration still needs text rasterization, per-output scaling, input routing, and display presentation. The controls accept state from that adapter and leave labels, carets, text editing, and actions to it. See [the approved M5 design](M5_DESKTOP_SPEC.md).

Text Editor pointer selections, its left/right keys and its backspace operation
use extended grapheme boundaries from the shared UTF-8 buffer. The Find field
uses the same boundary logic for motion and deletion. Storage and literal
search retain exact byte offsets. The current rasterizer still positions
logical scalar glyphs. Grapheme-aware editing is independent of shaping and
visual bidirectional layout.
