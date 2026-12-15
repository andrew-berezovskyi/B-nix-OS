# Залежності

| Компонент | Перевірена версія | Роль |
|---|---|---|
| Rust / Cargo | 1.88.0 | xtask та ELF для `x86_64-unknown-none` |
| Limine | v10.6.6, binary commit `e0e61c9` | UEFI boot image, pinned SHA-256 |
| QEMU | 8.2.2, Ubuntu `1:8.2.2+ds-0ubuntu1.13` | q35 / TCG |
| OVMF | Ubuntu Noble, 4 MiB CODE/VARS | UEFI для QEMU |
| Xorriso | 1.5.6 | UEFI ISO |
| binutils | 2.42 | ELF inspection |
| curl / coreutils | Ubuntu Noble, coreutils 9.4 | HTTPS fetch і SHA-256 |

Власні пакети Cargo не потребують сторонніх crates. `Cargo.lock` зберігається в Git. Див. [notices](../THIRD_PARTY_NOTICES.md), версії пакунків VM у [HARDWARE.md](HARDWARE.md).
