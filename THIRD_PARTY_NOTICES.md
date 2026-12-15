# Сторонні компоненти

UEFI boot image Limine v10.6.6, binary commit `e0e61c946933696453f591da525ab1f8a66a553d`, супровідна ліцензія BSD-2-Clause. SHA-256 кожного завантаженого файла наведено у `boot/limine.sha256`. При складанні копіюється оригінальний `LICENSE` з бінарного релізу. [Limine v10.6.6](https://github.com/limine-bootloader/limine/tree/v10.6.6)

Rust toolchain надає `core` і compiler builtins з офіційного target distribution. Ліцензії Rust та LLVM exception супроводжують upstream toolchain. QEMU, OVMF, binutils і Xorriso встановлюються в середовищі тестування. Їхні виконувані файли не входять у B-nix ISO. [Rust license](https://github.com/rust-lang/rust/blob/1.88.0/COPYRIGHT)
