# B-nix OS 2.0 — Master Technical Specification & Codex Implementation Prompt

**Редакція:** 1.0 · 15.12.2026  
**Проєкт:** https://github.com/andrew-berezovskyi/B-nix-OS  
**Призначення:** цей файл є одночасно технічним завданням, довгостроковою дорожньою картою, правилами роботи агента та головним промптом Codex.  
**Статус:** вимоги власника погоджені; технічні рекомендації та числові бюджети нижче є початковими інженерними рішеннями, які необхідно перевірити експериментально.

---

## 0. Роль Codex і головне завдання

Ти — відповідальний системний інженер, архітектор операційних систем, Rust kernel developer, security engineer та QA engineer проєкту B-nix OS. Працюй у наявному репозиторії, а не в сторонньому навчальному прикладі. Мета — спроєктувати, реалізувати та послідовно довести до працездатності незалежну сучасну настільну ОС B-nix OS 2.0 на власному 64-бітному ядрі Rust. Не створюй лише демонстрацію інтерфейсу або новий Linux-дистрибутив.

Цей документ описує **кінцеву ціль**, а не вимогу реалізувати все за одну сесію. Перший запуск агента має виконати аудит, підготовку репозиторію та, якщо всі передумови виконані, перший перевірений вертикальний зріз 64-бітного завантаження. Наступні сесії продовжують роботу за станом репозиторію. Не переходь до наступного milestone, доки попередній не має відтворюваних доказів приймання. Не зупиняйся на самому плані, якщо поточний етап можна реально реалізувати й перевірити. Якщо середовище не дозволяє виконати тест — повідом точний блокер, а не вигадуй успіх.

### 0.1. Непорушні рішення власника

- Продукт: повноцінна настільна альтернатива Windows та Linux як довгострокова мета; самостійна ОС, власне ядро.
- Ядро: модульне монолітне, з чіткими внутрішніми інтерфейсами та захищеним userspace.
- ISA: x86-64, Intel/AMD; нативна 64-бітна ОС. Не підтримувати i386 як основну архітектуру 2.0.
- Весь новий власний системний і прикладний код — Rust; Assembly тільки для обґрунтованих низькорівневих операцій. Сторонні перевірені бібліотеки, bootloader, прошивки та портовані програми можуть мати інші мови; це не дозвіл писати нові власні підсистеми на C.
- Стартове середовище — QEMU; пізніше обмежений перелік фізичних ПК Intel/AMD із UEFI. Не заявляти підтримку всього обладнання.
- UI: власний сучасний дизайн, натхненний зручністю macOS, а не його клоном.
- Старий C-проєкт зберегти в Git; нову архітектуру написати незалежно, не перекладаючи дефектний код рядок за рядком.
- Дозволені перевірені open-source залежності та готовий bootloader; Redox і Linux — насамперед джерела інженерних ідей.
- Пріоритет: баланс продуктивності, надійності, безпеки, зручності та сучасного дизайну.
- У перспективі — Linux- та Windows-програми, з чесним обліком сумісності.

### 0.2. Заборонені компроміси

Не використовувати ядро Linux/Windows/Redox як приховану основу B-nix. Не маскувати хостову ОС під B-nix, не виводити фальшиві дані про RAM/CPU, не підміняти реальні операції UI-анімацією. Не видавати mock-драйвер, тестовий протокол, незавершений syscall чи заглушку за реалізацію. Не повертати `Ok(())`, 0 або фіктивні дані там, де операція не підтримується. Явно повертати помилки `Unsupported`/`ENOSYS` і позначати обмеження. Не ховати panic, TODO, warnings або незапущені тести. Не вимикати безпеку заради проходження тесту. Не змінювати критерії приймання, щоб приховати регресію.

## 1. Початковий аудит і обов'язкові виправлення архітектури

Базою статичного аудиту є дерево `main` на commit `e58de374a9f38bbf6c6c1bcb6809d12dd45279ba`. На початку перевір фактичний HEAD: репозиторій міг змінитися. Прочитай усі актуальні вихідні файли, Makefile, конфігурації завантаження та наявну документацію. Старі бінарники не вважай доказом працездатності вихідного коду. Початковий аудит у ChatGPT не включав компіляцію й запуск; відтворення обов'язкове для Codex, якщо доступні інструменти.

| ID | Файл/проблема в legacy | Вимога до 2.0 |
|---|---|---|
| L01 | `core/gdt.c`, `drivers/timer.c`: задачі Ring 0; немає TSS і user segments | Ring 3, окремі kernel/user stacks, перевірені privilege transitions |
| L02 | `mm/vmm.c`: 1024 identity-mapped 4 MiB PDE, немає повноцінного контролю доступу | 4-level paging, kernel-only mappings, окремі address spaces, NX/W^X, guard pages |
| L03 | `core/kernel.c`: фіксований heap на 16 MiB фізичної адреси розміром 16 MiB; `init_pmm()` не викликається | Boot memory map, reservation manager, фізичний frame allocator, коректний heap |
| L04 | `mm/pmm.c`: припущення про вільну RAM після 2 MiB, 32-бітна арифметика | Використовувати лише дозволені memory regions; checked arithmetic; понад 4 GiB |
| L05 | `core/idt.c`: відсутні більшість CPU exception handlers; STI до завершення всіх init | Винятки, IST для critical faults, контрольований порядок init IRQ, fault diagnostics |
| L06 | `grub.cfg`: 3 модулі, `kernel.c` очікує до 6 | Версіонований boot contract та перевірка обов'язкових модулів за іменами/типами |
| L07 | `fs/fs.c`: 8×512 B на файл, 128 inode, 1024 блоки; `calc.bin` 9752 B | VFS, файли довільної підтримуваної довжини, block cache, перевірка short writes |
| L08 | `fs/fs.c`: unchecked копіювання імен у `name[28]`, global fd table, коренева модель | Bounds checks, hierarchical paths, per-process descriptors, права, перевірка метаданих |
| L09 | `core/syscall.c`, `fs/shell.c`: неперевірені pointers/sizes, blocking `hlt` в interrupt gate | `copy_from_user`/`copy_to_user`, bounded I/O, wait queues, коректні interrupt state transitions |
| L10 | `include/timer.h`: `MAX_TASKS=4`, три слоти зайняті core/GUI/blinker | Динамічні процеси/потоки, idle threads, schedulable entities, ресурсні ліміти |
| L11 | `drivers/timer.c`: не звільняє page directories; немає FPU/SIMD context | Lifecycle, cleanup, reference counting, FPU/XSAVE policy, SMP safety |
| L12 | `fs/shell.c`: обмежена ELF validation, ручне читання/seek, неповний cleanup | ELF64 parser із checked ranges, права сегментів, відхилення malformed файлів, unwind allocations |
| L13 | `gui/login.c`: admin/1234, не криптографічний hash | First-run user setup, password KDF, auth service, UID/GID та permissions |
| L14 | `gui/*`, `drivers/vbe.c`: GUI/PNG/TTF у Ring 0, фіксована геометрія | Ring 3 compositor, dynamic framebuffer, isolation, bounded image parsing |
| L15 | `drivers/ata.c`: нескінченне polling, немає status error/timeout | Device abstraction, bounded wait, error propagation, VirtIO first |
| L16 | Generated `.o`, ISO, disk images, дублікати, випадкові файли; немає знайденого CI/license | Reproducible build, .gitignore, CI, документація ліцензій, release artifacts окремо |

Збережи висновки у `docs/LEGACY_AUDIT.md`, додай актуальні шляхи, рядки, commit та фактичні результати legacy build/boot. Перевір окремо ELF loader: e_phoff є абсолютним зміщенням файла, а читання заголовка вже пересунуло fd; перевір чи немає подвійного зміщення. Не виправляй стару версію на шкоду основній міграції. Ідеї кешування вікон, dirty rectangles, double buffering і власний бренд корисні, проте реалізацію та assets перенось тільки після аудиту прав і технічної придатності.

## 2. Git, процес міграції, безпека робочих даних

1. Зафіксуй `git status --short --branch`, поточний SHA, гілки, remotes, dirty/untracked файли. Не використовуй `reset --hard`, `clean -fdx`, force-push, rebase shared history або видалення remote branches. Не stash/перезаписуй користувацькі зміни без дозволу.
2. Збережи точку legacy: гілка `legacy/v1-x86` і, за наявності дозволу на локальні refs, tag `legacy-v1-baseline` з фактичного старого SHA. Якщо refs уже існують, перевір їх і не переміщуй. У разі конфлікту імен повідом.
3. Нову версію розвивай у `feature/rust-x86_64` або вже погодженій активній migration branch. Не створюй паралельний репозиторій без потреби. Не push, merge, publish release або змінюй default branch без явного дозволу власника. Якщо агент працює у managed worktree, не ламай його механіку branch management.
4. Видалення generated files із tracked tree допустиме в migration branch після фіксації baseline. Не переписувати Git history. `c_drive.img` може містити дані користувача: не форматувати, не переносити автоматично, не публікувати нові копії. Для тестів використовувати новий disposable image.
5. Старі файли можуть тимчасово лишатися в legacy-архіві/гілці, але v2 build не має залежати від старих `.o`, `myos.bin`, `calc.bin`, ISO або C-коду.
6. Коміти — невеликі логічні зміни з поясненням і тестами; створювати тільки якщо workflow/дозвіл це передбачає. Для milestone вести changelog і migration notes.

## 3. Архітектура та межі відповідальності

```text
Ring 3 / USER SPACE
  Native apps | Linux compatibility | (later) Windows compatibility
          ↓ native SDK, libc/POSIX layer, GUI toolkit
  Desktop shell | compositor | terminal | file manager | settings
  init/service supervisor | login/session | network/audio/package services
          ↓ versioned syscall ABI / handles / IPC / shared memory
===================== hardware privilege boundary =====================
Ring 0 / KERNEL SPACE
  process/thread | scheduler | virtual/physical memory | security
  syscall entry | IPC | VFS | device registry | block/packet transport
  x86_64 HAL | interrupts | timers | SMP | PCI | essential drivers
          ↓ MMIO / PIO / DMA (with checked mappings and ownership)
  CPU | RAM | ACPI | storage | input | network | graphics
UEFI → Limine → kernel → initramfs → init → services → login/desktop
```

Ядро монолітне, але підсистеми не повинні довільно звертатися до внутрішнього mutable state інших підсистем. Установи залежності від низькорівневих модулів до верхніх; не допускай cyclic dependency. Модулі мають документовані traits/interfaces, ownership, lock ordering та error types. На початку драйвери можуть бути статично скомпільовані в ядро; динамічні kernel modules не обов'язкові і потребують окремого security design. Compositor, GUI, декодери зображень, auth, пакетний менеджер і складні протоколи не повинні виконуватися у Ring 0 без обґрунтованого винятку.

### 3.1. Орієнтовна структура workspace

```text
B-nix-OS/
  AGENTS.md                # короткі постійні правила Codex і посилання на ТЗ
  Cargo.toml Cargo.lock rust-toolchain.toml .cargo/config.toml
  README.md .gitignore THIRD_PARTY_NOTICES.md
  kernel/src/{arch/x86_64,boot,memory,sync,interrupts,time,scheduler,process,syscall,ipc,security,drivers,fs,net}/
  crates/{bnix-abi,bnix-runtime,bnix-sdk,bnix-gui,bnix-elf,bnix-fs-format}/
  userspace/{init,auth,compositor,desktop,services}/
  apps/{terminal,shell,file-manager,calculator,text-editor,settings,task-monitor,browser,store,ai-assistant,dev-tools}/
  compat/{posix,linux,windows}/
  assets/{icons,fonts,wallpapers,locales}/
  boot/                 # Limine configuration, pinned dependency metadata
  xtask/                # host-side build/image/run/test automation
  tests/{host,qemu,integration,fixtures}/
  tools/                # only where xtask is not appropriate
  docs/{SPEC.md,ARCHITECTURE.md,ROADMAP.md,STATUS.md,LEGACY_AUDIT.md,ABI.md,SECURITY.md,TESTING.md,PERFORMANCE.md,DESIGN_SYSTEM.md,HARDWARE.md,DECISIONS.md,DEPENDENCIES.md,RELEASE.md}
  .github/workflows/ci.yml
  target/ dist/          # generated, ignored
```

Створюй реальні пакети тоді, коли milestone їх потребує; структура майбутніх папок не є вимогою створити сотні порожніх файлів або фальшивих модулів. `bnix-abi` має мінімальні типи `repr(C)`/fixed width, версію ABI, syscall IDs, flags, error codes, не залежить від kernel чи GUI. `bnix-runtime` — startup, syscall wrappers, panic policy, allocator interface; власний Rust target/runtime для userspace без залежності від хостової Linux libc. `bnix-sdk` — стабілізовані API після проходження контрактних тестів. `xtask` — єдиний зручний інтерфейс для host tooling.

### 3.2. Технологічний стек (початкові ADR)

- Rust stable pinned до перевіреної версії, `#![no_std]`, `#![no_main]` де потрібно, `core`, `alloc` після ініціалізації heap. Nightly тільки за документованої необхідності; зафіксувати версію і причину. Kernel target `x86_64-unknown-none`; для userspace обрати та обґрунтувати окремий ABI/target. Не плутати bare-metal kernel target з повним Rust `std` port.
- Limine з точно зафіксованим release і сумісною версією протоколу, UEFI/OVMF, GPT + FAT32 ESP для дискового образу. Не писати bootloader із нуля на початку. Не змішувати конфігураційний синтаксис різних версій Limine.
- QEMU `qemu-system-x86_64`, machine q35, OVMF, TCG як відтворюваний CI режим, KVM опційно. GDB, COM1/serial logs, QMP для автоматизованої взаємодії, watchdog/timeout тестів.
- Cargo workspace + `xtask`, rustfmt, Clippy, lockfile, CI. Хост: Linux або WSL2, зафіксувати мінімальні залежності; native Windows tooling опційно після перевірки.
- ELF64 для власних executable; VFS незалежна від конкретного disk format; initramfs read-only для раннього boot. Перша disk FS: після ADR обрати перевірену permissive реалізацію або документований простий власний формат із crash-consistency; FAT32 для ESP, не імітувати повну Unix FS на FAT32. Ext4, інші FS — окремі етапи, підтримку запису не заявляти без перевірки.
- Початкова графіка: boot framebuffer, software compositor із підтримкою dynamic resolution, stride, pixel format. GPU acceleration — окрема підсистема, не «прискорення» на основі лише CPU framebuffer.
- Залежності типу `x86_64`, spinlocks, ELF parser, VirtIO, crypto, network stack вибирати за ліцензією, freestanding/no_std support, підтримкою, розміром, аудитом та тестами; назва бібліотеки сама по собі не означає готову сумісність з B-nix.

## 4. Системні підсистеми: функціональні вимоги

### 4.1. Boot, HAL, діагностика

- Отримати memory map, framebuffer descriptor, ACPI RSDP, kernel/module bounds, HHDM або еквівалент від boot protocol. Перевірити mandatory responses, alignment, bounds, canonical addresses, overflow. Не довіряти неперевіреним boot structures.
- CPU feature detection: CPUID, long mode, NX, APIC, SSE/XSAVE за доступністю, physical/virtual address widths. Не вимагати AVX/AVX2 без feature gate; baseline CPU документувати.
- GDT 64-bit, kernel/user descriptors, TSS per CPU, IST stacks для double fault та інших критичних винятків; IDT для exceptions/IRQ; окремий syscall entry. Увімкнути IRQ тільки після готовності обробників і контролерів.
- Serial logger до heap, structured logs з рівнями та boot milestones; panic handler з reason, registers/context де можливо, fault address, build ID, bounded output без повторного захоплення locks. Headless boot без графіки. Debug shell/monitor — тільки визначені debug profiles.
- ACPI discovery із перевіркою checksums/length, MADT, local APIC, I/O APIC, timer abstraction; legacy PIC відключити/маскувати за потреби. TSC/HPET/APIC timer вибирати за доступністю. Monotonic clock відокремити від wall clock.

### 4.2. Пам'ять

- Physical memory manager приймає лише usable ranges, резервує kernel image, boot structures, modules, firmware/MMIO та metadata, не звільняє bootloader memory перед завершенням використання. Frame API з alignment, range checks, OOM і free validation. Buddy/bitmap — вибір за ADR і тестами.
- 4-level page tables, higher-half kernel, direct map лише допустимих ділянок, page permissions (user/supervisor, R/W, NX), null guard, W^X. Не мапити всю фізичну адресну область як довільну user-accessible RAM. Увімкнути CR0.WP; SMEP/SMAP за підтримки та після готовності uaccess.
- Kernel heap із підтримкою `Layout`, вирівнювання, coalescing або size classes, OOM і синхронізація; окремо frame/heap allocation. Debug poisoning/canaries опційно. Allocation accounting.
- Per-process address spaces, map/unmap/protect, user stack + guard, virtual regions, cleanup, TLB invalidate/shootdown на SMP. Не змінювати адресний простір, активний на іншому CPU, без синхронізації. Lazy mapping, COW і swap — після базової correctness; не обов'язкові для MVP.
- Помилка user memory завершує відповідний процес, не ядро. Kernel fault діагностується і не ігнорується. Перевіряти memory exhaustion, arithmetic wrap, huge mappings, double free, invalid free.

### 4.3. Процеси, потоки, SMP, планування

- Реальні PID/TID, task lifecycle (ready/running/blocked/zombie/exited), parent/reaping, exit status, resource ownership, per-process FD/handle table, credentials. `init` — перший userspace process і supervisor; окремий idle thread на CPU.
- Перший scheduler — коректний preemptive round-robin на одному CPU, wait queues і timers; потім SMP, per-CPU state, affinity/load balance, priorities з fairness і недопущення starvation. Не стверджувати, що round-robin сам по собі поганий — він підходить для раннього зрізу.
- Контекст містить усі необхідні регістри, flags, FS/GS/TLS, address space, kernel stack і FPU/SIMD стан. Не використовувати SIMD у kernel/IRQ, поки не визначено політику збереження стану. Коректні context switches, stack alignment, interrupt nesting.
- AP startup за узгодженим boot protocol, CPU topology, atomic operations, IRQ-safe locks, lock hierarchy, per-CPU structures. Не утримувати spinlock під час blocking I/O або sleep. Не вмикати SMP тільки заради цифри в System Monitor.
- Native ELF64 loader: перевірити class, endianness, machine, header tables, PT_LOAD offsets/sizes/alignment, overflow, bounds, canonical user addresses, segment permissions, entry within executable mapping, zero BSS, stack/argv/env. Обробити overlapping segments відповідно до ABI. Повний cleanup при помилці. Static executables першими, PIE/ASLR і dynamic linker пізніше.

### 4.4. Syscall ABI і IPC

- Native syscall ABI документувати: регістри, clobbers, stack alignment, returns/errors, versioning, handles. Можна почати з коректного `SYSCALL` + `IRETQ` return; `SYSRET` лише після перевірки canonical RIP/RSP та flags. Не використовувати користувацький стек як kernel stack. Контролювати GS/`swapgs`, IF/DF та nesting.
- User pointers, length, flags, handles і permissions валідовувати при кожному переході. Перевіряти overflow і весь діапазон, не лише перший байт; обробляти page faults і TOCTOU без неконтрольованого dereference. Не допускати user pointer до довільної kernel/MMIO пам'яті.
- Мінімальний набір: exit, yield, sleep, monotonic time, spawn, wait, thread id/pid, map/unmap/protect, open/read/write/close/seek/stat, directory operations, pipe, wait/poll, IPC send/recv, shared memory. Реалізовувати за пріоритетами, не декларувати неготові syscall IDs як працюючі.
- IPC: bounded message queues, wakeup, timeouts, peer credentials, handle transfer із обмеженими правами, shared memory lifecycle. Compositor і services не читають адресний простір клієнта напряму. Native ABI відокремити від Linux personality.

### 4.5. Драйверна модель й обладнання

- Device registry: bus enumeration, device identity, resource claiming, lifecycle, interrupt routing, errors; typed block/input/net/display interfaces, MMIO volatile access тільки за коректних mappings. DMA buffers мають визначене фізичне відображення, alignment, ownership, fences; IOMMU за наявності — пізніше, ризик DMA документувати.
- Спочатку QEMU: serial, timers/APIC, PS/2 input як тимчасовий fallback, PCI/PCIe enumeration, VirtIO block/net (конкретний transport і negotiated features), framebuffer; далі VirtIO input/gpu для VM. Обов'язкові timeouts, reset, error paths, buffer limits. Не використовувати busy loop без bound.
- Реальні ПК: AHCI/NVMe, USB xHCI, USB HID keyboard/mouse, USB mass storage, ACPI power, Ethernet selected NIC; потім обрані Wi-Fi/Bluetooth chipsets із легальними firmware. Wi-Fi не є просто додатковим Ethernet driver: потрібні wireless control plane, auth, firmware і userspace manager. Bluetooth — стек, HCI та конкретні profiles.
- Audio: VirtIO sound або QEMU HDA (після перевірки доступності) → фізичний HDA/USB audio, streams, software mixer, volume control, playback/capture permissions. Touch: USB HID digitizer або визначений підтримуваний controller, multi-touch events, orientation, hit testing.
- GPU: спочатку VirtIO-GPU 2D; 3D acceleration через сумісний backend та feature-tested API; фізичні GPU — окремі hardware-specific drivers, memory management, command submission, synchronization. Не обіцяти підтримку всіх Intel/AMD/NVIDIA. Реєстр HW: supported / experimental / unsupported / untested, PCI IDs, firmware/version, дата тесту.

### 4.6. Storage, VFS, файлові системи

- Block layer: LBA/sector sizes, bounds, async requests/completions, flush/barriers, timeouts, read-only/error modes; cache із dirty tracking і визначеною durability semantics. GPT parser: bounds, CRC, no overlapping partitions. ESP FAT32; root FS — окремий mount.
- VFS: mount namespaces при потребі, vnode/inode abstraction, paths, hierarchical directories, `.`/`..`, root confinement, open flags, file handles, seek/stat/rename/unlink/mkdir/readdir, per-process cwd і FDs; symlinks лише з loop limits. UTF-8 strategy та filename bounds; ownership/mode bits, timestamps.
- FS root: read-only initramfs на першій фазі, потім persistent FS із версіонованим on-disk format, checked metadata, allocation accounting, reclamation. Власний формат потребує host image builder, checker і recovery procedure. Не форматувати невідомий/пошкоджений диск автоматично; fail safe/read-only і чітка помилка.
- Crash consistency: транзакційний metadata update/journal або COW за ADR; визначити commit/flush порядок і перевірити interrupted writes. Не заявляти journaling чи atomic durability без тестів fault injection. Legacy disk не монтувати read-write з v2; міграційний інструмент — окрема опційна задача.
- Disk encryption: після надійного storage stack; перевірені алгоритми/бібліотеки та audited design (наприклад, AES-XTS для sector confidentiality плюс окремо оцінити integrity, або сумісний перевірений формат). KDF для passphrase, key lifecycle, recovery, secure erase limits. Не створювати власну криптографію і не заявляти authenticated storage, якщо є тільки XTS. Тестувати неправильний пароль, reboot, пошкодження metadata та recovery.

### 4.7. Security і системні служби

- Threat model: untrusted native apps, malformed files, hostile network, local users, dependency supply chain, physical access у межах stated assumptions. Secure Boot, TPM, full disk encryption — окремі capabilities, не взаємозамінні.
- Реальні користувачі/групи, UID/GID, credentials, права файлів/пристроїв, service accounts, least privilege, capability-like handles. Auth у userspace: first boot створює account, password hashing через перевірений Argon2id/еквівалент із salt і налаштованою вартістю; CSPRNG, entropy readiness, rate limiting; не використовувати фіксовані паролі чи predictable RNG. Test credentials лише в окремих test images, не release.
- Kernel hardening: NX, W^X, user isolation, guard pages, SMEP/SMAP за підтримки, ASLR після loader support, checked parsing, stack protection де можливо. Ніякого прихованого root account, default remote shell чи незахищених debug syscalls у release.
- `unsafe` мінімізувати, локалізувати в HAL/memory/device boundaries, кожен блок має `SAFETY:` з інваріантами, lifetime/alignment/aliasing/interrupt/thread constraints. Не використовувати `static mut` або безпідставні `unsafe impl Send/Sync`; не маскувати Rust warnings blanket allow. Review всіх unsafe boundary changes.
- `init`/supervisor: dependency-aware service startup, restart policy з backoff, logs, shutdown, health checks. Auth/session, compositor, network manager, audio, update/package services як окремі процеси. Recover від падіння userspace service, не reboot всієї ОС.
- Криптографія для TLS, підпису пакетів, encryption тільки перевіреними реалізаціями; firmware/security data з перевіреною ліцензією. Відсутність crypto support має бути явним блокером, не insecure fallback.

### 4.8. Мережа

- Спочатку VirtIO-net, Ethernet/ARP, IPv4, ICMP, UDP/TCP, DHCP client, DNS resolver, socket API, loopback; IPv6 після базового стеку, без імітації. Розділити kernel transport/driver та userspace configuration/services за ADR.
- Перевірений Rust network stack можна адаптувати, але оцінити підтримку TCP states, checksums, fragmentation, timeouts, buffers та concurrency. Bounded network queues, backpressure, malformed packet handling, firewall/policy поступово.
- TLS через перевірену бібліотеку з certificate validation, entropy, clock і CA trust store; не відключати certificate checks. Автоматичні тести через локальний host test server, не залежати від зовнішнього інтернету. Доступ до мережі в userspace через permissions; без автоматичного відкриття inbound services.

## 5. B-nix Desktop: дизайн, UX і GUI SDK

Візуальний напрям: оригінальний мінімалістичний desktop, натхненний логікою macOS (чисті панелі, dock, узгоджене керування вікнами, пошук), але не точна копія. Не використовувати Apple logo, системні іконки, wallpapers, SF fonts або інші proprietary assets без прав; не копіювати екран піксель у піксель. Бренд B-nix, власна система іконок, ліцензовані шрифти з українськими гліфами, оригінальний wallpaper. Збереження існуючих assets можливе лише після перевірки походження.

### 5.1. Візуальна специфікація (попередні design defaults)

- B-nix Desktop: верхня системна панель з брендом, активним застосунком/меню, годинником, мережею, звуком, живленням; нижній dock із закріпленими/активними застосунками та індикаторами. Повноекранний режим, auto-hide, доступний keyboard navigation. Не копіювати фірмові Apple pictograms чи точний layout.
- Вікна: округлені кути помірного радіуса, зрозумілі кнопки закриття/мінімізації/розгортання, drag/resize/snap, правильний z-order, focus, modal dialogs. Власні символи і placement, не відтворювати Apple traffic lights дослівно. Task switcher, overview/workspaces пізніше.
- Темна/світла/системна теми, semantic color tokens, контрастний текст, reduced motion, scaling 100/125/150/200% за можливості; не hardcode кольори й координати у всіх apps. 8 px spacing grid як старт, typography hierarchy, component states, focus rings, читабельні діалоги.
- Українська та англійська з першого graphical release: UTF-8, resource catalogs, locale formats, UA/US keyboard layouts, text fallback, no truncated strings; відокремити тексти від UI-коду. Accessibility: keyboard-only, high contrast, accessible names, screen reader infrastructure у довгостроковій карті.
- Settings: display, appearance, input/language, sound, network, storage, accounts, privacy, time, updates, about. Не показувати вигадані CPU/RAM/мережеві дані; unsupported hardware settings відображати чесно.

### 5.2. Реалізація

- Compositor — Ring 3 server; clients створюють surfaces через versioned IPC. Shared memory buffers з ownership, stride/size validation, damage rectangles, clipping, alpha blending, frame scheduling і cleanup після disconnect. Kernel надає вузький display/input interface лише авторизованому compositor. GUI toolkit — окремий crate з buttons, text fields, menus, lists, scrollbars, dialogs, layout, events.
- Початковий software renderer: динамічні width/height/pitch/pixel format, перевірені розміри й арифметика; не виділяти фіксовані `1280*720` buffers для будь-якого режиму. Dirty redraw, glyph/image cache із лімітами, bounded event queues, avoid full-screen redraw on idle, frame pacing. Image/font parsers тільки в userspace, malformed assets не руйнують kernel.
- Input routing: pointer/keyboard focus, capture, drag, scroll, modifier keys, event queues, clipboard permissions; touch events пізніше. Розмежування вводу: фоновий застосунок не отримує паролі з login window.
- Перші UI applications запускаються як окремі user processes, а не callback-функції ядра: terminal + shell, file manager, calculator, text editor, settings, task monitor. Окремий login/lock screen з auth service. Якщо compositor падає, supervisor відновлює сеанс або повертає на login, не reboot kernel.

## 6. Повний каталог погоджених можливостей

| Можливість | Мінімальна справжня реалізація | Етап |
|---|---|---|
| Термінал | terminal + shell, pipes/redirection, exit status, CLI apps; PTY пізніше | M3–M5 |
| Файловий менеджер | реальні каталоги, copy/move/rename/delete, errors, sizes, permissions | M5 |
| Системні налаштування | persistent settings, live apply, actual system state | M5+ |
| Багатозадачність | Ring 3 processes, preemption, threads, SMP, lifecycle | M3–M4 |
| Веббраузер | HTTP(S) client → порт перевіреного web engine, cookies, HTML/CSS/JS, sandbox | M6–M11 |
| Магазин програм | signed repo/catalog, search, install/update/remove, dependency resolution | M7 |
| Автоматичні оновлення | signed manifests, atomic activation, rollback, power-loss recovery | M7 |
| Інсталятор ОС | disk selection, GPT/ESP/root, explicit confirmation, first boot setup | M8 |
| Ігри | native simple game, input/audio/render loop; 3D API/ports/compat пізніше | M9–M11 |
| GPU acceleration | VirtIO GPU → validated 3D backend → selected physical GPU | M9 |
| Wi-Fi і Bluetooth | selected hardware, firmware, secure pairing/network credentials, UI | M8–M9 |
| Звук і мультимедіа | playback/mixer, device selection, codecs за ліцензією, capture permissions | M9 |
| Власний AI-асистент | native app/service, optional network API or local inference, consent | M10 |
| Інструменти програмування | editor, terminal, build/run host cross-toolchain; native compiler port later | M10 |
| Українська/англійська | resource catalogs, layouts, fonts, locale formats | M5 |
| Темна/світла тема | design tokens, dynamic switching, persisted settings | M5 |
| Шифрування диска | validated volume encryption, passphrase/recovery, installer integration | M8+ |
| Сенсорні екрани | HID touch input, gesture/events, GUI support, hardware tests | M9 |

Усі 18 вимог включені до roadmap; їхня відсутність у ранньому MVP не є приводом створювати фальшиві кнопки або пусті застосунки. Показувати лише функції, що працюють, або чітко позначений статус недоступності.

### 6.1. Пакети, магазин, оновлення

Native package format із versioned manifest, architecture, dependencies, files/hashes, install permissions; signed repository metadata та підпис/хеш пакета, pinned trust roots, expiry/rollback policy. Install/remove/upgrade без arbitrary privileged post-install scripts за замовчуванням; перевіряти path traversal, symlinks, ownership, size, decompression limits. Transaction log/atomic activation, restore previous version, safe interruption. UI store використовує реальний package service. System updates — окремий довірений канал із bootable recovery або A/B-подібною стратегією після ADR. Не вбудовувати секретні signing keys у репозиторій; test keys не використовувати у release.

### 6.2. Інсталятор і фізичний ПК

Перший installer тільки на disposable VM disk: disk identity, size, partition layout, clear destructive-operation confirmation; не використовувати `/dev/sdX` або physical disks автоматично. Live boot, GPT, ESP, root volume, copy/verify system, boot entry, user setup, locale/timezone, reboot without installation media. Не чіпати інші диски/розділи; dual boot — пізніше, з backup та окремими тестами. USB boot image і hardware docs, recovery mode, known limitations. Запуск на фізичному обладнанні тільки після явного дозволу користувача та перевірок, не автоматизувати destructive operations поза VM.

### 6.3. AI та інструменти розробки

AI assistant — непривілейований userspace application, не частина scheduler/kernel; chat UI, adapter API для обраного провайдера, optional local backend після доступності runtime/GPU. Ключі зберігати у protected user store, не в коді, логах або образах. Не відправляти файли/команди/clipboard без дозволу; показувати які дані підуть назовні; tool execution із confirmation для небезпечних змін; режим offline чесно відрізняти від local inference. Не обіцяти власну LLM від початку.

Dev tools: editor з syntax highlighting, terminal, process execution, source file management, документація SDK і приклад native Rust app. Host cross-build path першим; on-device `rustc`/Cargo потребують окремого Rust `std` port, filesystem/process/socket functionality, linker/toolchain. Не називати shell редактор повноцінною IDE, якщо немає відповідних функцій.

## 7. Сумісність із Linux і Windows

Це дослідницькі довгострокові підсистеми, а не acceptance requirement першого boot або desktop. ELF64 формат сам по собі не запускає Linux binaries; Wine/Proton не можна просто встановити на довільне Rust-ядро.

- Рівень C0: B-nix native ABI, static Rust apps, SDK. Рівень C1: source portability — POSIX subset, libc/runtime integration за ліцензіями, documented differences, port простих CLI tools. C2: Linux x86-64 binary compatibility — окрема personality, syscall mapping, process/memory/signal semantics, procfs/devfs, sockets, futex, TLS, ELF interpreter/dynamic linker, glibc/musl interaction, threads; почати з конкретних static test binaries, потім dynamic. Не копіювати Linux kernel code.
- C3: Linux GUI ports — toolkit/display bridge (Wayland protocol compatibility або адаптер за ADR), fonts, audio, graphics, dependencies. Веббраузер — спочатку реальний network/TLS та простий web client, далі port engine; не писати неперевірений JS engine заради галочки. Потрібні standards, sandbox, security updates і тестування.
- C4: Windows user-mode compatibility — PE loading і Win32 APIs через легальний порт compatibility layer (наприклад Wine після feasibility study), POSIX/loader/graphics/audio dependencies. Не копіювати Windows internals або proprietary code. Windows kernel drivers, DRM, kernel anti-cheat та Microsoft Store не обіцяти; підтримка залежить від конкретних програм. Direct3D/Vulkan translation потребує працюючого graphics stack.
- Вести `docs/COMPATIBILITY.md`: назва та версія програми, native/port/Linux ABI/Windows layer, точна команда, PASS/PARTIAL/FAIL/NOT TESTED, причини та known issues. Окремо оцінити альтернативний режим VM для ізольованого запуску іншої ОС; не плутати його з нативною сумісністю.

## 8. Ліцензії, Redox/Linux, походження коду

Власник бажає самостійний авторський проєкт. Використовуй Redox і Linux для вивчення загальних ідей, документації, стандартів і архітектурних trade-offs. Пиши незалежний B-nix код за специфікаціями, не копіюй реалізації, не роби построкового перекладу, не видаляй copyright/license notices. Не використовуй інший стиль/перейменування для приховування походження. Не стверджуй formal clean-room certification без відповідного процесу; якщо досліджуєш чужий код, фіксуй джерела й межі reuse в ADR.

Redox root project — MIT; перевіряти ліцензію кожного конкретного subproject, library та assets. Linux kernel — GPLv2 only із syscall exception; окремі файли можуть мати свої SPDX expressions. Не інтегрувати GPL kernel code в B-nix без окремого погодження власника й аналізу зобов'язань. Syscall exception не дозволяє довільно копіювати kernel code. Якщо reuse стороннього коду дозволено, зберігати ліцензії, copyright, attribution та інші obligations у розповсюдженні/вихідних файлах за умовами ліцензій. Не приховувати authorship.

Вибір ліцензії власного B-nix коду не погоджено: **не призначати автоматично MIT/Apache/GPL**. Створити `docs/LICENSING.md` з варіантами і рішенням pending; не вставляти фіктивний LICENSE та не заявляти open-source license до рішення власника. При цьому сторонні ліцензії виконуються незалежно від вибору. `THIRD_PARTY_NOTICES.md`, dependency manifest (name/version/source/license/reason), assets provenance; перевіряти транзитивні залежності, pinned checksums/lockfile, advisories. Не додавати сторонні залежності з невідомими правами або непотрібні великі libraries. Release packaging має включати необхідні notices/licenses.

Офіційні джерела для специфікацій та перевірки актуальних API (не копіювати реалізації):
- Rust target: https://doc.rust-lang.org/rustc/platform-support/x86_64-unknown-none.html
- Limine: https://github.com/Limine-Bootloader/Limine ; protocol: https://github.com/Limine-Bootloader/limine-protocol
- Redox: https://github.com/redox-os/redox ; license: https://github.com/redox-os/redox/blob/master/LICENSE
- Linux: https://github.com/torvalds/linux ; license rules: https://docs.kernel.org/process/license-rules.html
- x86-64: Intel SDM, AMD64 Architecture Programmer's Manual; UEFI/ACPI specifications; OASIS VirtIO specification; System V AMD64 ABI and ELF gABI; відповідні RFC для TCP/IP/TLS/DNS.

## 9. Milestones — порядок реалізації та критерії приймання

Для кожного milestone: спочатку перевірити prerequisites, зробити малий working slice, додати тести, виконати локальну збірку/CI-equivalent, записати фактичний результат у `docs/STATUS.md`. Статуси: PLANNED / IN PROGRESS / BLOCKED / VERIFIED; VERIFIED тільки за наявності доказів. Якщо апаратний тест ще не доступний, статус VM та physical розділяти. Не обіцяти строки розробки від імені власника.

### M0 — Baseline, Git, reproducible tooling

**Робота:** legacy audit, safety refs, clean migration workspace, pinned toolchain і bootloader, dependency/license inventory, docs, CI skeleton, xtask, ignore rules. В окремій disposable копії спробувати clean legacy build без tracked binaries; за наявності QEMU запустити legacy, зберегти serial/video observations і дефекти. Не вимагати виправлення legacy для початку v2.

**Приймання:** старий SHA доступний; користувацькі файли не змінено; documented commands відтворюють підготовку; усі старі дефекти зафіксовані; обрані версії інструментів зафіксовані; build не використовує legacy binaries. Якщо legacy boot не відтворюється — додати фактичну команду, stderr та reason, не вигадувати PASS.

### M1 — Rust x86-64 UEFI boot і стабільні exceptions

**Робота:** новий kernel ELF64, Limine protocol, GPT/FAT32 або bootable ISO, serial output, CPUID, GDT/TSS, IDT, panic, basic time/interrupt control, перевірка boot metadata. Мінімум діючої графіки через boot framebuffer лише після стабільного serial boot. Забезпечити headless mode.

**Приймання:** clean build; `readelf` підтверджує ELF64 x86-64; OVMF завантажує саме новий артефакт; serial marker `BNIX_BOOT_OK` друкується після фактичних checks, не на початку entry; controlled invalid opcode/divide error/double fault path у test profiles дає визначений діагностичний результат (не безконтрольний reboot); QEMU exit/timeout тесту; мінімум 10 послідовних boot runs без unexpected failure. За відсутності framebuffer serial-only boot залишається працездатним. Ще немає userspace — це kernel milestone, не desktop release.

### M2 — Фізична/віртуальна пам'ять і kernel heap

**Робота:** usable map + reservations, frame allocator, heap, page map/unmap/protect, NX/W^X, stack guards, OOM, fault diagnostics. Визначити user/kernel virtual layout.

**Приймання:** allocator tests із randomized allocate/free, alignment, boundary, duplicate/reserved frame rejection, exhaustion; 10 000 allocation/free cycles без невідновлених frame leaks у контрольованому workload; map/unmap і permissions tests; kernel sections мають документовані права; QEMU 256 MiB, 1 GiB і 6 GiB RAM (6 GiB тест допускається в окремому CI profile з достатнім host RAM), реальна алокація фізичних frames вище 4 GiB у великій конфігурації, а не лише відображення числа RAM. Для low-memory конфігурацій документувати фактичний мінімум.

### M3 — Ізольований userspace, native ELF64 і single-core scheduler

**Робота:** Ring 3 transition, kernel stack, basic syscalls, checked user memory, task lifecycle, ELF64 loader, initramfs, first userspace init, wait queues, native CLI, basic IPC.

**Приймання:** щонайменше 16 одночасних незалежних процесів у заданому VM profile; справжній preemption (CPU-bound task не блокує іншу); user process не може читати/писати kernel memory, виконувати привілейовані instructions, виконувати NX page; controlled process faults повертають status і не зупиняють інші apps. Malformed ELF і pointer/length tests; 1000 spawn/exit cycles, стабільне resource accounting після cleanup; `init` і shell реально виконуються в Ring 3. Перевірити окремо blocking input, timer wakeup, syscall nesting і FPU state policy.

### M4 — SMP, синхронізація, PCI/VirtIO, VFS і persistent storage

**Робота:** AP startup, per-CPU stacks/TSS, scheduler synchronization, FPU/TLS state, TLB shootdown, device registry, PCI, VirtIO-blk, GPT, VFS, persistent FS, permissions, minimal service supervision. Зберегти працездатний single-core fallback.

**Приймання:** QEMU `-smp 1,2,4` окремими тестами (і 8 опційно); доказ виконання задач на різних CPU, а не лише CPUID detection. SMP stress, interrupt contention, blocking wakeups, allocator/IPC concurrency, correct FPU values across switches. Файл 32 MiB і набір щонайменше 1000 files/directories у достатньому тестовому образі, verified checksums, seek/rename/unlink, reboot persistence, per-process FD isolation, access denied cases, full disk/short writes, invalid disk metadata, no-device/timeout/error path. Power-loss simulation для визначених commit points; заявляти лише протестовані guarantees. Не масштабувати GUI, поки core correctness не доведена.

### M5 — Native graphical desktop (перший desktop alpha)

**Робота:** compositor у Ring 3, GUI IPC, toolkit, desktop shell, dock/panel, login/auth, terminal, file manager, calculator, text editor, settings, task monitor, locales, themes, persistent preferences. Software rendering без GPU прискорення як baseline.

**Приймання:** boot до login/desktop; first user setup (без default password); вікна запускаються як незалежні processes; move/resize/focus/close, keyboard/mouse/scroll, launch/terminate apps, читання/запис файлів, збереження settings після reboot, два language packs і обидві теми. Тести 1280×720, 1920×1080 та odd stride/pixel format fixtures, headless fallback. Невалідний client surface чи image не руйнує kernel; forced app crash не зупиняє desktop; restart compositor з documented recovery. QMP-driven interaction + screenshots як допоміжний доказ (не замінюють functional assertions). Ніяких mock data у task monitor і Settings.

### M6 — Мережевий стек і secure web access

**Робота:** VirtIO-net, Ethernet, IPv4, DHCP, DNS, TCP/UDP sockets, network manager, CA store, TLS, permissions; CLI HTTP(S) і простий web client. Browser engine port — окремий етап після dependencies.

**Приймання:** локальні відтворювані TCP/UDP echo, DNS/DHCP, network disconnect/reconnect, packet loss/timeouts, concurrent sockets; TLS valid certificate succeeds, invalid/untrusted/expired certificate rejected. Немає незадокументованих inbound ports. `curl`-подібний клієнт завантажує реальні дані з test server і перевіряє hash. Мережевий трафік не зависає під malformed packets. Browser UI не видавати за повноцінний web engine, якщо відсутні HTML/CSS/JS capabilities.

### M7 — Пакети, магазин, оновлення (desktop beta foundation)

**Робота:** native package metadata, signing/verification, dependency resolver, package service, store, update channel, atomic update/rollback, recovery image.

**Приймання:** install/launch/update/remove справжнього native app з локального signed repository; tampered/unsigned/wrong-architecture package відхиляється; dependency conflicts, downgrade policy, path traversal, full disk і interrupted update tests. Після simulated power loss є старий або новий валідний стан, не зіпсована ОС. Boot failure recovery і rollback відтворювані. No private signing key in repository. Store показує реальний стан install/update.

### M8 — Інсталятор, вибране фізичне обладнання і шифрування

**Робота:** UEFI live/install disk, GPT/ESP/root, USB xHCI/HID, AHCI/NVMe, ACPI power, selected Ethernet/Wi-Fi; encryption design/integration після storage guarantees. QEMU installer before real hardware.

**Приймання:** встановлення на новий VM disk, reboot без ISO, login і persistence; cancellation leaves target unchanged before confirmation; wrong disk protected; recover/reinstall documented. Підтримка визначених real PC лише після manual test evidence (модель, CPU, storage, input, firmware, issues). Encryption: wrong password denied, valid unlock, reboot persistence, no plaintext user data in tested encrypted data regions; recovery workflow та documented limits. Не позначати encryption чи Wi-Fi completed лише за наявності UI.

### M9 — Graphics acceleration, multimedia, wireless, touch та ігри

**Робота:** VirtIO-GPU 2D/3D path where supported, graphics API, audio mixer/driver, codecs, Wi-Fi/Bluetooth, touch, simple native game. Фізичні GPU — за hardware-specific milestones.

**Приймання:** підтвердження negotiated GPU feature і фактичної command execution/accelerated backend; benchmark проти software renderer за однакових умов. Audio test tone/file playback, volume/device switch, no unauthorized capture. Wi-Fi association/IP/secure connection на named chipset; Bluetooth pairing і supported profile; touch gestures на named device або documented VM input. Native game реальний render/input loop і звук. Не заявляти hardware 3D, якщо працює лише software rasterization.

### M10 — Developer platform і AI assistant

**Робота:** SDK docs, host-side cross-build toolchain, native editor/terminal integration, local sample projects; AI assistant як isolated app з opt-in network backend або tested local inference backend. Дослідити native Rust std/toolchain port.

**Приймання:** сторонній розробник збирає sample app за docs з clean environment, встановлює й запускає; errors/debugging доступні. AI assistant відповідає через реально configured backend, secrets не потрапляють у logs, мережевий режим потребує явного opt-in, відмова від доступу до файла/команди поважається. Якщо backend відсутній, чітка помилка без фіктивних відповідей. Native compiler status окремо від cross-development SDK.

### M11 — Compatibility і розширення екосистеми

**Робота:** POSIX subset, Linux ABI, dynamic loader, port libraries/toolkits/browser, Win32 compatibility feasibility, advanced 3D/audio. Поетапно за C0–C4, не за одним checkbox.

**Приймання:** compatibility matrix із конкретними версіями binaries, automated smoke/contract tests для кожної заявленої функції; Linux static hello/process/file/socket programs першими, dynamic і GUI — лише коли працюють prerequisites; Windows sample app через реальний layer; browser rendering/JS/TLS/sandbox tests із доступними upstream suites. Games/anti-cheat compatibility — per-title, не blanket promise. Physical hardware support і security audit перед заявами про daily-driver readiness.

## 10. Тестування, CI та відтворюваність

### 10.1. Команди, які має забезпечити xtask

Нижче — контракт для майбутнього CLI, а не твердження, що ці команди вже існують. Реалізовувати їх у відповідних milestone, задокументувати actual syntax і залежності. Нереалізовані підкоманди не повинні повертати успіх.

```bash
cargo xtask doctor                        # toolchain, QEMU, OVMF, dependencies
cargo xtask build                         # build kernel and current userspace
cargo xtask image                         # deterministic inputs → bootable image
cargo xtask run --memory 1024 --cpus 2    # isolated VM, disposable disk default
cargo xtask test                          # host + supported VM integration suites
cargo xtask test --suite boot             # one focused test suite
cargo xtask test --suite security
cargo xtask debug                         # GDB stub and symbols; debug only
cargo xtask bench                         # repeatable workload / metrics / results
cargo xtask clean                         # generated outputs only; no user disk
```

Host environment: document package prerequisites, tool versions, build cache, image tooling and supported OS. Do not execute remote shell scripts blindly; downloads pin version/checksum. No network dependency for tests where local fixtures suffice. Preserve user-created disk images unless explicit opt-in.

### 10.2. Test pyramid

- Host unit tests: pure Rust algorithms, range/overflow, allocator models, ELF/GPT/FS/IPC/package parsers, layout, locale, crypto integration. Host-side tests do not prove bare-metal correctness; separate targets and features so `std` cannot accidentally leak into kernel build.
- VM integration: actual boot, privileged ops, interrupts, page faults, syscalls, process/scheduler/SMP, storage, device/GUI/network/update lifecycle. QEMU runner uses serial protocol with unique test IDs, explicit PASS/FAIL, timeout and verified exit status. `isa-debug-exit` only in test configuration; detect reboot/triple fault/hang; host runner verifies expected marker from actual test.
- Negative/security: invalid user pointer, length overflow, bad handles, malformed ELF, out-of-bounds LBA, corrupted inode/GPT, untrusted package, unauthorized file/device, malformed network/GUI input. Deliberate panic/fault tests in isolated VM; no destructive host tests.
- Stress/fuzz: property tests and fuzz parsers on host; deterministic seed logged; VM allocator/process/network/storage/SMP workloads; concurrent app starts/exits; fault injection and recovery. Miri can supplement pure Rust tests where supported, not replace hardware tests.
- GUI: QMP input, functional assertions, capture screenshots for visual regression, resolution/stride/font/locales, resize/focus, themes, keyboard-only, app failure recovery. Verify file content and settings state, not only pixels.
- Physical: per-device checklist, boot media, named hardware and firmware, logs; manual unless explicit lab automation. Never claim physical tests from QEMU results.

### 10.3. CI pipeline (GitHub Actions)

1. Checkout exact commit; pinned toolchain/dependencies; `cargo fmt --all -- --check`; targeted Clippy with warnings treated as errors for project code (no blanket exemptions); host unit/property tests.
2. Build freestanding kernel and userspace for their exact targets; inspect ELF architecture/sections; link checks; create fresh image without checked-in generated output.
3. QEMU/OVMF headless smoke tests on 1 and 2 vCPU, bounded timeout. Additional SMP 4 vCPU, low/high RAM and extended stress profiles when runners support them; specify skipped reasons. Keep TCG reproducibility, KVM optional.
4. Security/negative tests for implemented components; dependency audit/license check; artifact inventory (version, SHA, checksum); attach logs/test reports on failure. Pin third-party actions to trusted immutable refs where feasible; minimum workflow permissions.
5. Artifacts: serial logs, test reports, kernel ELF with debug symbols when appropriate, bootable image, checksums. Release images only when explicitly approved. CI pass on one host is not proof of all hardware or release-grade security.

No success markers before tested operation; do not change assertions to match buggy output. Existing test failures are blockers unless genuinely unrelated and explicitly documented. `docs/TESTING.md` lists commands, expected outcomes, prerequisites and how to reproduce failures.

## 11. Performance engineering and measurable budgets

Rust does not automatically make B-nix faster than C, Windows or Linux. Performance goals are initial engineering targets, not current measurements or guarantees. Establish baseline after M1/M5 and revise targets via documented ADR if measurements justify it. Optimize correctness first. Use release builds with pinned profile; benchmark on identical QEMU machine, host, CPU acceleration mode, firmware, disk/cache policy, screen resolution and workload. Report cold/warm separately, at least 10 runs for time metrics, median and p95; TCG cannot be compared directly to KVM or bare metal.

| Metric | Initial goal / method |
|---|---|
| Kernel boot M1 | median ≤ 2 s from kernel entry to boot-ready on a declared reference VM, excluding UEFI; report total boot separately |
| Desktop M5 | median ≤ 10 s from kernel entry to ready login on reference VM; no promise for arbitrary TCG host |
| Idle RAM | M5 target ≤ 256 MiB used on 1 GiB VM (exclude clearly documented reclaimable caches and unavailable firmware memory); kernel/userspace/cache breakdown |
| Idle CPU | avoid continuous polling, aim ≤ 5% of one vCPU on quiet reference system; measure over 60 s, actual CPU work rather than fictional counters |
| Rendering | target 60 FPS at 1080p for simple desktop interactions if reference backend permits; median/p95 frame time, missed frames, no unnecessary full redraw on idle |
| Input latency | target p95 ≤ 50 ms for VM pointer/key event to displayed response on stated reference backend |
| Process lifecycle | spawn/exit repeated 1000 times with zero unexplained persistent resource growth after cleanup |
| Memory | >4 GiB usable physical frames tested; no allocator corruption, bounded OOM |
| I/O | sequential/random throughput and latency, flush semantics; compare with previous B-nix milestone on same disk/config, no fabricated MB/s |
| Stability | 1-hour stress before alpha; extended 24-hour soak target before beta/daily-driver claims; report all crashes/hangs |

Reference profile proposal: QEMU q35, 4 vCPU, 4 GiB RAM, VirtIO storage, 1920×1080, OVMF; separately record low-resource profile (1 vCPU, 256 MiB/1 GiB) and 6 GiB memory profile. TCG baseline is mandatory where available, KVM profile separate. Budget for browser/AI workloads separately from desktop idle. Measure bottlenecks via profiling and counters (allocation pressure, lock contention, scheduler latency, page faults, IRQ load, renderer damage, I/O queue depth); prefer algorithms and avoiding copies over speculative unsafe micro-optimization. Release optimization (`LTO`, codegen units, stripping) after measurement; maintain symbols for debug. Regressions >10% in comparable benchmark runs should trigger investigation, not automatically fail on noisy runners.

## 12. Definition of Done (DoD), documentation and release gates

A feature is DONE only if all applicable criteria hold:

- Real implementation present, interfaces connected end-to-end; no fake success, no undocumented assumptions, no orphan TODO counted as complete.
- Builds from clean checkout with pinned tools, format/lint passes; correct target, no stale binaries. Automated tests verify both happy path and errors; VM test for hardware/kernel boundary where relevant.
- Security/ownership/error paths reviewed, `unsafe` justified, resources released. License/dependency metadata accurate. No secrets or user data in artifacts.
- Docs updated: `ARCHITECTURE.md` diagrams, `ABI.md` version/semantics, `SECURITY.md` threat model/limitations, `STATUS.md` progress and evidence, `ROADMAP.md` next milestones, `HARDWARE.md` tested configurations, `PERFORMANCE.md` raw measurements and environment, ADR in `DECISIONS.md` (or numbered ADR files).
- Regression suite passes for previously verified functionality; evidence includes commit, exact commands, exit codes, logs, test names, failures/skips, build artifact hash. Manual screenshots optional evidence for visual behavior, never sufficient for logic.
- No silently destructive filesystem operations, no unapproved push/merge/release. Known limitations visible in README/release notes. If some environment blocks execution, mark NOT RUN/BLOCKED and keep gate open.

Release nomenclature proposal: `2.0.0-dev` through kernel/userspace work; `2.0.0-alpha.N` after verified M5 desktop; beta only after M6/M7 plus defined stability/security criteria; stable/daily-driver only after installer/recovery, supported hardware, security, update and data durability gates, and explicit owner acceptance. M9–M11 progress may extend beyond the first stable release; do not market missing features as present. This plan is a sequence, not an ETA.

## 13. Codex session protocol and persistent project context

At session start:

1. Read AGENTS.md, SPEC.md (this document), STATUS.md, current ADRs, relevant source/tests; inspect Git status/HEAD. Do not assume a previous chat or agent memory.
2. Identify earliest unverified milestone and smallest useful deliverable. Explain intended files/changes, prerequisites, potential risk, and acceptance checks briefly. If blocked by a genuinely consequential decision (license, destructive operation, external credentials, new incompatible dependency), ask owner; for ordinary technical implementation choose documented safe defaults.
3. Implement the vertical slice and tests; run actual commands; inspect outputs, fix defects, rerun regression. Do not spend the entire session on speculative diagrams if implementation is possible. Use separate debug/release/test configs.
4. Update status with evidence and remaining work. Keep AGENTS.md concise: repo rules, build/test commands, never fake success, preserve legacy, licensing and stage gates. Store complete requirements in `docs/SPEC.md` (do not silently rewrite owner decisions). Document deviations in ADR and request approval for major changes.
5. End session with an honest engineering report:

```text
Milestone / slice:
Base commit / working branch:
Implemented (actual paths):
Architecture decisions / deviations:
Commands executed + exit status:
Host tests: passed / failed / skipped (reason)
QEMU tests: profile + passed / failed / not run (reason)
Artifacts/logs and hashes:
Security / unsafe / license review:
Known defects / blockers:
Acceptance gate: VERIFIED or NOT VERIFIED (reason)
Next smallest executable task:
Git changes / commit SHA if actually committed:
```

Do not report tests as successful without actually executing them. Do not claim changes were committed, pushed, merged or released unless the relevant action succeeded. Do not hide dirty working tree. In the next session, use repository evidence to resume.

## 14. First execution task — start here (M0 → M1)

**Read the entire specification above before making changes.** The first run should not implement M2–M11 prematurely.

- Inspect current repo, HEAD and workspace. Preserve old version using safe refs where permitted; document any tool/worktree restrictions. Audit all legacy sources, reproduce clean build/boot if possible. Record the real findings in `docs/LEGACY_AUDIT.md` and identify deviations from the original audit.
- Add this specification as `docs/SPEC.md`, create concise `AGENTS.md`, `docs/STATUS.md`, `ROADMAP.md`, initial ADRs, `THIRD_PARTY_NOTICES.md` and `docs/LICENSING.md`. No automatic choice of project license. Setup `.gitignore`, clean source layout and pinned toolchain/dependency policy; keep history/data safe.
- Create minimal new Rust workspace: `kernel`, `xtask`, only necessary crates. Implement genuine `no_std` x86-64 kernel entry and panic/serial output. Pin Limine + protocol versions and build bootable UEFI image, ensure tool prerequisites are documented. Implement host-side doctor/build/image/run/test interface enough for first milestone.
- Boot in QEMU/OVMF, confirm new kernel ELF64, serial identity and validated boot responses. Implement and test GDT/TSS/IDT/exception and interrupt initialization in M1 sub-slices, not as untested bulk changes. A first boot marker is necessary but not sufficient for complete M1. Add QEMU test runner with timeouts and real verdicts. Add CI for the checks that can actually run.
- If M0/M1 cannot be completed in the current execution, leave the smallest coherent working change, mark gate accurately and give the next concrete command/task. Do not jump to graphical UI or announce a desktop before the kernel baseline is verified. If tools are missing, use available environment documentation, attempt non-destructive install only if authorized, and report exact blocker.

**Initial priority:** independently bootable, testable 64-bit Rust kernel and safe migration path, not a visually impressive mock operating system. All further functionality is built on verified stages.

---

## 15. Owner decisions still open (do not silently decide)

- License of original B-nix code (permissive, copyleft, or other). External dependencies still require compliance. The public GitHub repo itself does not establish an open-source license.
- Exact physical PC models and GPU/Wi-Fi chipsets for the first support matrix; QEMU-first is already decided.
- Final native disk FS format, package signing/update design, specific AI provider/local model, browser engine and Windows compatibility implementation. Choose only after feasibility tests and ADRs; credentials and external costs require owner consent.
- Final UI branding, colors, fonts, dock/panel details beyond the approved original macOS-inspired direction. Initial design tokens and layout above are proposals.
- Numerical performance budgets above are proposals, not promised measured results. Baseline and reference host still need measurements.

Do not block M0/M1 on later-stage decisions. Do not replace the owner-approved architecture with Linux, Redox, Windows, or a hosted desktop shell for convenience.
