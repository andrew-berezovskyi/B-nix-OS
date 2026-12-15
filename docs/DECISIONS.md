# Архітектурні рішення

## ADR 001 · незалежне ядро та збереження v1

Міграція від `main` у `feature/rust-x86_64`. SHA старої версії закріплено гілкою й тегом. Linux/Buildroot з іншої гілки збережено в Git як окремий історичний напрям. Новий runtime завантажується через UEFI/Limine і виконує власний kernel у Ring 0. Компоненти GUI й складні парсери передбачені для userspace після перевіреного privilege boundary.

## ADR 002 · відтворюваний стартовий профіль

Rust 1.88.0 stable з офіційним `x86_64-unknown-none`. Хостовий xtask використовує `std` і звичайний Linux target. Limine v10.6.6 binary commit і SHA-256 EFI assets та ліцензії зафіксовано. Для M1 обрано UEFI El Torito ISO, дозволений критеріями M1. Він містить EFI boot image та fallback EFI path. Xorriso використовує фіксовані часові мітки і детермінований GPT GUID. Debug paths ядра перевідображаються на `/bnix`. Writable GPT/ESP-диск для встановленої системи потребує окремого тестування.
