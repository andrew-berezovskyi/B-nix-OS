# B-nix OS 2.0

Експериментальна незалежна ОС на власному 64-бітному Rust-ядрі. Поточна збірка запускається в QEMU/OVMF, перевіряє пам’ять, надану Limine, друкує COM1-діагностику й тестує IRQ та винятки CPU. Можливості рівня userspace і desktop описані в дорожній карті.

```bash
cargo xtask fetch
cargo xtask doctor
cargo xtask image
cargo xtask run --memory 1024 --cpus 2
cargo xtask test
```

[Підготовка Linux / WSL](docs/TESTING.md) · [Поточний стан](docs/STATUS.md) · [Архітектура](docs/ARCHITECTURE.md) · [Технічне завдання](docs/SPEC.md) · [Дорожня карта](ROADMAP.md)

32-бітний прототип і відтворення його збірки описані в [аудиті legacy](docs/LEGACY_AUDIT.md). Рішення про [ліцензію B-nix](docs/LICENSING.md) очікується.
