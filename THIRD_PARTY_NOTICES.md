# Third-party notices

The UEFI image includes Limine v10.6.6 from binary commit `e0e61c946933696453f591da525ab1f8a66a553d`, licensed under BSD-2-Clause. The downloaded file hashes are in `boot/limine.sha256`. The image includes the original `LICENSE` from the binary release. [Limine v10.6.6](https://github.com/limine-bootloader/limine/tree/v10.6.6)

The official Rust target distribution supplies `core` and compiler builtins. Upstream toolchain materials include the applicable Rust licenses and LLVM exception. QEMU, OVMF, binutils, and Xorriso are host test dependencies. Their executables are outside the B-nix ISO. [Rust licensing information](https://github.com/rust-lang/rust/blob/1.88.0/COPYRIGHT)

The website bundles Manrope Variable from `@fontsource-variable/manrope` 5.3.2 under SIL Open Font License 1.1. The approved lockups use outlined Manrope lettering. The complete font copyright and license are preserved in [branding/source/manrope-OFL.txt](branding/source/manrope-OFL.txt) and shipped with the website. [Manrope upstream](https://github.com/sharanda/manrope)

The desktop asset package includes unmodified Inter Regular 4.1 by The Inter Project Authors and JetBrains Mono Regular 2.304 by The JetBrains Mono Project Authors. Both are available under the SIL Open Font License 1.1. The source archives, exact file versions and SHA-256 hashes are recorded in the [font manifest](assets/fonts/manifest.json). The complete original licenses are preserved with the respective [Inter](assets/fonts/Inter-OFL.txt) and [JetBrains Mono](assets/fonts/JetBrainsMono-OFL.txt) font files. The desktop asset build must ship these notices alongside the fonts. [Inter release](https://github.com/rsms/inter/releases/tag/v4.1) · [JetBrains Mono release](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304)

The portable text layout library uses fontdue 0.9.3 and foldhash 0.1.5 under Zlib. It uses allocator-api2 0.2.22, equivalent 1.0.3, hashbrown 0.15.5, and ttf-parser 0.21.1 under MIT. The original texts and copyright notices are kept in [the Rust text notices](docs/third-party/rust-text/). Distribution of the text renderer must include those notices.

The text buffer uses unicode-segmentation 1.13.3 under MIT or Apache-2.0 for extended grapheme boundaries. The [original license notices](docs/third-party/rust-text/) are retained with the Rust text dependencies. [Registry release](https://docs.rs/crate/unicode-segmentation/1.13.3)

The desktop asset package includes 18 original Fluent System Icons Regular SVGs from Microsoft release 1.1.348 under MIT. Exact revisions and source file hashes are recorded in the [Fluent manifest](assets/icons/fluent/manifest.json). Preserve the original [LICENSE](assets/icons/fluent/LICENSE) and [NOTICE](assets/icons/fluent/NOTICE) with distributions. [Microsoft Fluent System Icons](https://github.com/microsoft/fluentui-system-icons/tree/b9d852d0c2b4d4a8e3c23873b83afae8964d74e1)
