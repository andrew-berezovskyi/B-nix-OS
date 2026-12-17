# Fluent System Icons for B-nix OS

This is a pinned subset of Microsoft's [Fluent System Icons 1.1.348](https://github.com/microsoft/fluentui-system-icons/tree/b9d852d0c2b4d4a8e3c23873b83afae8964d74e1). The 18 SVGs are byte-for-byte upstream originals with their original filenames. The accompanying [LICENSE](LICENSE) and [NOTICE](NOTICE) are from the same commit.

| Upstream group | B-nix desktop use |
| --- | --- |
| Search | App launcher and search affordances |
| Settings | System menu and settings affordances |
| Dismiss | Close |
| Subtract | Minimize |
| Square | Maximize |
| Square Multiple | Restore |

Each group has Regular artwork at 16, 20, and 24 pixels. Prefer the matching upstream optical size. Use the shapes as masks when applying semantic Silver Birch colors in light and dark themes. Accessible labels and actual action availability belong to the view that uses the icon.

The [manifest](manifest.json) records the immutable Git commit, paths, sizes, style and SHA-256 for every original. Retrieve a file from the official upstream commit by appending its `source` path to `https://raw.githubusercontent.com/microsoft/fluentui-system-icons/b9d852d0c2b4d4a8e3c23873b83afae8964d74e1/` with URL path components encoded. Preserve upstream bytes and both notice files when repinning.

Run the local verification with Python 3.

```sh
python3 assets/icons/fluent/verify.py
```

The verifier checks the manifest and original bytes, matching viewport sizes, and a strict path-only SVG profile with no scripts, linked resources, embedded images, or external declarations. Runtime rasterization, keyboard labeling and native presentation are separate integration work.
