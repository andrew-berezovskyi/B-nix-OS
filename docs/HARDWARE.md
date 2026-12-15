# Обладнання та VM

Базовий профіль M1 — q35, TCG, qemu64, OVMF UEFI CODE/VARS (4 MiB layout), SATA CD-ROM, COM1 і 1024 MiB. Профілі CI запускають 1 та 2 vCPU. Графічний профіль використовує std VGA, headless використовує `-vga none`. Фактичні результати наведено в [STATUS.md](STATUS.md).

Локальний OVMF — Ubuntu `2024.02-2ubuntu0.7`. SHA-256 CODE — `4f3197348f45f06d078c79836fc5041a983e335868d00568f037a2c2169d2a08`, шаблон VARS — `5d2ac383371b408398accee7ec27c8c09ea5b74a0de0ceea6513388b15be5d1e`.

Фізичні ПК, KVM, Hyper-V guest profiles, Secure Boot, USB, NVMe, Wi-Fi, GPU acceleration, TPM і SMP execution ще не перевірено. Версії локальних хостових утиліт наведено у [DEPENDENCIES.md](DEPENDENCIES.md).
