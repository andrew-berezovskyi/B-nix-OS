# Аудит B-nix OS v1

Базовий `main` — `e58de374a9f38bbf6c6c1bcb6809d12dd45279ba`, той самий SHA, що у SPEC. Початкова папка мала тільки порожній Git, без remote і незбережених файлів. Після fetch цей SHA збережено в `legacy/v1-x86` та `legacy-v1-baseline`. Окремий `origin/codex/stabilize-b-nix` був на `3cb87eafaaa2ffd82efa49e4426403d76eb0bb23`. Він містить C-стабілізацію (винятки, serial, пам’ять, ATA, GUI і CI) та альтернативний Buildroot/Linux-проєкт. Обидва SHA залишаються доступними. GitHub-гілка стабілізації не є основою Rust-міграції.

Аудит охопив дерево вихідних кодів та конфігурацій, Multiboot/GRUB, linker scripts, Rust-міграційне ТЗ, GUI, драйвери, пам’ять, FS та ELF. Рядки нижче належать базовому SHA. Згенеровані бінарники й копії ресурсів виявлено через `git ls-tree -lr`.

| ID | Фактичний стан `main` |
|---|---|
| L01 | `core/gdt.c:24`, `drivers/timer.c:33` — три сегменти GDT, стеки задач і CS Ring 0, без TSS. |
| L02 | `mm/vmm.c:15,50,70` — 1024 identity PDE по 4 MiB; каталоги задач копіюють усі PDE. |
| L03 | `core/kernel.c:185–189` — фіксований 16 MiB heap на фізичній 16 MiB. `init_pmm` відсутній у boot path. |
| L04 | `mm/pmm.c:41–56` — bitmap розраховується з розміру RAM у 32 бітах і резервує тільки початковий діапазон без карти GRUB. |
| L05 | `core/idt.c:25–46` — PIC і чотири активні gates. STI перед heap, I/O і timer init. |
| L06 | `grub.cfg:6–8` — три модулі, тоді як `core/kernel.c:198–204` індексує до шести. Calculator та іконки folder/file відсутні у boot handoff. |
| L07 | `fs/fs.c:8–16,232–262` — 4 KiB/файл, 128 inode і 1024 блоки. `calc.bin` у Git має 9752 B. `core/kernel.c:220` ігнорує результат запису. |
| L08 | `fs/fs.c:20,27,103,183–209` — ім’я в масиві 28 B, копіювання без ліміту, глобальні FD, lookup від кореня. |
| L09 | `core/syscall.c:9–20`, `fs/shell.c:277–299` — прямі pointers і розміри, blocking HLT та копіювання рядка без ємності цілі. |
| L10 | `include/timer.h:37`, `core/kernel.c:230–232` — 4 slots, 3 зайняті під час запуску. |
| L11 | `drivers/timer.c:56–80,96–103` — перемикання стеків/CR3 без FPU/SIMD state, звільнення каталогу пропущене. |
| L12 | `fs/shell.c:49–97` — після читання 52-byte ELF32 header loader додає абсолютний `e_phoff` до вже просунутої позиції. Для `e_phoff=52` таблиця читається з 104. `fs/shell.c:131–188` також має overflow/cleanup прогалини. |
| L13 | `gui/login.c:26–39` — hardcoded demo account й некриптографічний hash. |
| L14 | `drivers/vbe.c:36–95`, `drivers/mouse.c:78` — PNG/TTF в ядровому контексті, fixed 1280×720 buffers і bounds курсора. `gui/wm.c` містить корисні ідеї кешування вікон. |
| L15 | `drivers/ata.c:20–26,30–82` — polling без deadline, ATA error/timeout API відсутній. |
| L16 | `build/`, `iso/`, `*.o`, `myos.bin`, `calc.bin`, `b-nix.iso`, `c_drive.img` відстежуються в `main`. CI та project license відсутні в цьому дереві. |

Гілка стабілізації вже має serial, explicit exceptions, шість GRUB-модулів і `make check`. Її C-ядро також лишає задачі в Ring 0. Статичні спостереження про `main` не переносяться автоматично на цю гілку. Linux-варіант оцінено за деревом, ADR, Buildroot-конфігурацією та CI, окрему збірку Buildroot не виконували.

## Відтворення

Ubuntu 24.04.4 під WSL2, GCC 13, binutils 2.42, Xorriso 1.5.6, QEMU 8.2.2 TCG. В архів брали лише джерела й потрібні для legacy ресурси. Кожний тест отримав свій порожній 10 MiB диск. Відстежуваний образ не під’єднували до QEMU.

```bash
repo=$PWD
scratch=$(mktemp -d)
git archive legacy-v1-baseline Makefile linker.ld grub.cfg core drivers fs gui include mm assets apps/app.ld apps/calc.c apps/libc.c apps/libc.h | tar -x -C "$scratch"
cd "$scratch"
make
readelf -h myos.bin
truncate -s 10M scratch.img
{ sleep 8; printf 'screendump screen.ppm\n'; sleep 1; printf 'quit\n'; } |
  timeout 16s qemu-system-i386 -m 256M -accel tcg -cdrom b-nix.iso \
    -drive file=scratch.img,format=raw,if=ide -vga std -display none \
    -serial file:serial.log -monitor stdio -no-reboot -nic none
```

- `main`: `make` 0, `readelf` ELF32/Intel 80386. Компілятор повідомив про unchecked/misleading indentation, signedness і неоднозначний `else`. Linker попередив про відсутність `.note.GNU-stack`. Перший headless запуск завершився за лімітом 12 с (124), COM1 порожній. Повтор із monitor показав екран входу 1280×720 і завершився за `quit` (0). Це доказ досягнення login screen. Вхід, виконання програм і збереження даних окремо не перевіряли.
- `3cb87ea`: `make all check` 0, GRUB перевірив Multiboot. QEMU monitor зафіксував екран входу і завершився за `quit` (0). Serial містить послідовність init і `[BNIX] BNIX_BOOT_OK`.
- Локальні докази в `target/legacy/`: обидва build logs, serial logs, monitor logs та PPM/PNG. SHA-256 PPM — `3fad46aed460ccca96115eb8a40e633331552de1831272cc8368a477869345f5` для main і `cf46900db705b6530ba5cd076e5e9109d3161d781994f0397a673324727bc65a` для гілки стабілізації. Історичні ресурси не включено до v2. Права на шрифти й ілюстрації окремо не підтверджено.
