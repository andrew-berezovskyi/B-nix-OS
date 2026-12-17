# M5 desktop fonts

Inter Regular 4.1 supplies system interface text. JetBrains Mono Regular 2.304 supplies terminal and code text. The pinned upstream TrueType files and their full SIL Open Font License texts are stored here unchanged. Used by a future userspace asset loader, they need no runtime download. The outlined Manrope brand wordmark and website typography remain part of the separate branding package.

Run the offline verifier from the repository root on Linux or WSL2 with Python 3 and Fontconfig's `fc-query`.

```sh
python3 assets/fonts/verify.py
```

An explicit development-only command fetches the versioned releases and reproduces the files in a new directory. The verifier checks archive hashes before opening them, reads only the named ZIP members, and checks their exact sizes and hashes before writing recovered files.

```sh
mkdir -p target/bnix
python3 assets/fonts/verify.py --fetch-to target/bnix/rebuilt-m5-fonts
```

The manifest records per-archive and per-file SHA-256, upstream artifact paths, authors, intended roles, version and license. The verifier checks family, style, TrueType format and 169 mapped characters per font, including printable ASCII, the Ukrainian alphabet, combining acute, breve and diaeresis, the typographic apostrophe and the hryvnia symbol. These checks cover availability of individual glyphs. Native rasterization, shaping, typography measurements, locale screenshots and malformed-font handling in the guest require the userspace font loader.
