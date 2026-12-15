# Стан B-nix OS 2.0

| Етап | Статус | Доказ |
|---|---|---|
| M0 | VERIFIED | Legacy SHA і refs перевірено. Обидві чисті C-збірки в QEMU досягли login. Rust target і контрольні суми Limine підтверджено `cargo xtask fetch` та `cargo xtask doctor`. |
| M1 | VERIFIED | Чиста збірка ELF64 і UEFI ISO. QEMU 14/14, включно з десятьма послідовними завантаженнями, headless і трьома контрольованими винятками. |
| M2 | PLANNED | Перетворити validated memory map на reservation-checked фізичні діапазони. Реалізувати frame allocator і перевірити exhaustion, повторне звільнення та адреси вище 4 GiB. |
| M3–M11 | PLANNED | Передумови й критерії у [SPEC.md](SPEC.md). |

## Докази приймання M1 · 16 грудня 2026

Ubuntu 24.04.4 у WSL2, QEMU 8.2.2 q35/TCG/qemu64, 1024 MiB, OVMF 2024.02.

| Команда або перевірка | Спостереження |
|---|---|
| `cargo fmt --all -- --check` | 0 |
| `cargo clippy --locked -p xtask --all-targets -- -D warnings` | 0 |
| `cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings` | 0. Варіант з `--features vm-test` також 0. |
| `cargo test --locked -p xtask` | 2 пройшли, 0 помилок, 0 пропущено. |
| `cargo xtask fetch`, `doctor`, `build`, `image` | 0. `readelf -h -l -W` підтвердив ELF64, x86-64, EXEC, без interpreter/dynamic segment чи WX load segment. |
| Повторний `cargo xtask image`, потім `sha256sum -c` | ISO й ELF збіглися за SHA-256. Такий самий результат після чистої збірки Git-архіву в іншому каталозі. |
| `cargo xtask test` | 0. П’ять запусків з 1 vCPU і п’ять з 2 vCPU завершилися з кодом QEMU 33. Окремий `-vga none` також завершився 33 і повідомив `BNIX_FB_UNAVAILABLE`. |
| Контрольовані #UD, #DE, #DF | Вектори 6, 0, 8 дали очікувані serial logs і код QEMU 33. Для #DF підтверджено `df_ist=true`. |
| `timeout 16s cargo xtask run --memory 1024 --cpus 2` з чистого Git-архіву | Штатне ядро видало `BNIX_BOOT_OK` після IRQ0 і framebuffer. Зовнішній timeout завершив VM, яка лишалася в HLT (124). Serial без panic чи exception. |
| Окремий запуск штатного ISO з монітором QEMU | QEMU завершився за `quit` (0). PPM 1280×800 містить три очікувані RGB кольори в потрібних координатах. |

Штатний ISO SHA-256 — `972a7cd75f5dc07642f1cf62db0fca2f8770f8fcdeb108a1dc157c2cf76d5059`. ELF SHA-256 — `2a23aa7864e40e53a22f65b5a4fba432a51feb848ae5b414d441e2db9684db3a`. Локальні журнали й артефакти в `target/bnix/` і `target/legacy/`. Повний журнал команд — `target/bnix/verification.log`, чистої збірки — `target/bnix/clean-source.log`.

Перший ISO зупинився в Limine на зіставленні EFI volume. Розкладку EFI виправлено. Ранні повторні збірки відрізнялися через випадковий GPT GUID Xorriso. GUID і часові поля зафіксовано. Обидві перевірки повторено на виправленій версії.

M1 використовує bootloader mappings, один BSP і тимчасовий PIC/PIT probe. ACPI tables та APIC, allocator, власні page tables, Ring 3 і фізичне обладнання залишаються окремими роботами. Рішення про ліцензію власного коду очікується. Legacy SHA й результати аудиту збережено в [LEGACY_AUDIT.md](LEGACY_AUDIT.md).
