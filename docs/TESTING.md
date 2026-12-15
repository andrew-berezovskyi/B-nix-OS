# Збірка та тести

Хост Linux або Ubuntu 24.04 у WSL2. Для WSL працюють Linux-команди з каталогу репозиторію. Встановити `rustup` з офіційного джерела та пакунки:

```bash
sudo apt-get install build-essential binutils ca-certificates curl ovmf qemu-system-x86 xorriso
rustup toolchain install 1.88.0 --profile minimal --component rustfmt,clippy --target x86_64-unknown-none
cargo xtask fetch
cargo xtask doctor
```

`fetch` завантажує pinned Limine й перевіряє SHA-256. Інші команди не завантажують Limine. `BNIX_OVMF_DIR` можна вказати для каталогу з `OVMF_CODE_4M.fd` та `OVMF_VARS_4M.fd`.

```bash
cargo fmt --all -- --check
cargo clippy --locked -p xtask --all-targets -- -D warnings
cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none --features vm-test -- -D warnings
cargo test --locked -p xtask
cargo xtask build
cargo xtask image
cargo xtask run --memory 1024 --cpus 2
cargo xtask test
cargo xtask test --suite boot
cargo xtask test --suite exceptions
```

Штатне ядро виводить serial, пише короткий framebuffer indicator за наявності GOP і зупиняється в HLT. Інтерактивний `run` завершується Ctrl+C. Образ `target/bnix/normal/bnix.iso` і `readelf.txt` створює xtask.

Тестувальник запускає q35/TCG, CPU qemu64, 1024 MiB, 25 секунд на кожну VM. `boot` виконує 5 послідовних запусків з 1 vCPU, 5 з 2 vCPU, і додатковий без VGA. `exceptions` перевіряє #UD, #DE, #DF та фактичний перехід на IST1 для останнього. Кожен case використовує нову копію OVMF VARS. Для PASS потрібні serial identity, metadata, два реальні IRQ0, стан framebuffer, `BNIX_BOOT_OK`, очікувана fault діагностика для fault cases і QEMU exit 33. Exit 35 означає явну помилку ядра в тестовому профілі. Таймаут, несподіваний перезапуск чи неправильний marker спричиняють ненульовий exit xtask.

У `target/bnix/<profile>/` залишаються `*.serial.log`, `*.qemu.log`, `*.result.txt`, `readelf.txt` та ISO. Для legacy див. [LEGACY_AUDIT.md](LEGACY_AUDIT.md). `debug`, `bench`, `clean` і `--suite security` ще не реалізовано. Див. [поточні докази](STATUS.md).
