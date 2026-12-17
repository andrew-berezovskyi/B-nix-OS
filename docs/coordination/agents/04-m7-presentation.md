# P-704 package release notes and Store screenshots

The dependency-free `bnix_package::presentation` module parses a bounded presentation document for one exact package ID, numeric release version, and release channel. The consumer authenticates the original metadata bytes and supplies the expected key, typically from an authenticated catalogue selection and its manifest. The parser checks the key and returns borrowed plain text and typed image references. A consumer must still verify any loaded image against the declared byte length, SHA-256, format, and dimensions before rendering. The module performs no network, filesystem, decoder, renderer, or signature operations.

## Canonical version 1

The document is UTF-8, uses tab-separated fields, and ends each line with LF. The first line contains `BNIX-PRESENTATION`, `1`, the package ID, the version, and one of `stable`, `beta`, and `development`.

Remaining lines use these field sequences.

| Record | Fields after the record name |
| --- | --- |
| `note` | Locale, position, note text |
| `screenshot` | Locale, position, format, width, height, encoded bytes, SHA-256, relative asset path, alt text |

All notes precede screenshots. Within each record type, `en` precedes `uk`, and positions start at 1 and increase without gaps in each locale. Requests fall back to English independently for notes and screenshots when the requested locale has no records of that type. A missing English section yields an empty iterator. Unknown records, formats, locales, blank lines, and surplus fields fail validation.

The document is limited to 24 KiB, 24 notes, and 12 screenshots, with at least one record. Note text is limited to 768 bytes, and every screenshot has nonempty alt text of at most 192 bytes. All numbers use canonical unsigned decimal. Image declarations accept PNG and WebP with matching lowercase extensions, each dimension within 1–4096, at most 8,388,608 pixels, and an encoded byte length within 1–8,388,608. SHA-256 uses 64 lowercase hexadecimal characters. The relative asset path follows the package manifest path grammar. Treat the path as a case-sensitive logical asset key. Each locale may reference a path once, and localized references to the same path must agree on its format, dimensions, byte length, and digest.

## Verification

The pinned WSL toolchain returned exit code 0 for `cargo fmt --all -- --check`, `cargo metadata --locked --offline --format-version 1`, `cargo test --locked --offline -p bnix-package`, host and `x86_64-unknown-none` Clippy with `-D warnings`, and the locked offline freestanding build. The package test suite passed 22 cases, including six new cases covering identity, independent locale fallback, canonical record order, input bounds, typed references, and duplicate or conflicting asset declarations. There is no VM test for this data-only slice.
