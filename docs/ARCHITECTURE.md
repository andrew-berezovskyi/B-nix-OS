# Архітектура B-nix OS 2.0

```text
OVMF UEFI
  → Limine v10.6.6, UEFI ISO
    → ELF64 _start (Ring 0, BSP)
      → COM1
      → GDT / TSS (IST для NMI, #DF, #MC) → IDT
      → CPUID і перевірка Limine handoff
      → PIC / PIT → два IRQ0 → маскування
      → boot-indicator у framebuffer, якщо доступний → BNIX_BOOT_OK
```

`kernel/src/boot.rs` ізолює C layout Limine і передає підсумок перевірених даних до `main.rs`. Перевіряються negotiated revision, UEFI64, virtual/physical bounds, memory map, HHDM, reserved kernel range і фізична адреса RSDP. Перевірені форми pointers обґрунтовано ABI довіреного завантажувача. Вони не замінюють перевірку активних page tables. Дані ACPI поки не розбираються.

`kernel/src/arch/` містить єдиний x86-64 HAL. Ассемблер використано для інструкцій CPU, дескрипторів, початкових стеків та ISR. Критичні fault stacks мають окрему пам’ять. Boot вмикає maskable IRQ лише на час контрольованого PIT probe. Після цього штатне ядро залишається в HLT. Framebuffer підтримує ранній короткий індикатор на 32-бітних RGB mask/pitch. COM1 працює і без VGA.

`kernel/linker.ld` виділяє окремі завантажувані RW, RX, R і RW сегменти. Ядро використовує тимчасові mappings Limine та його bootstrap stack. Контроль усіх mappings, захист від HHDM aliases, guard pages і allocator починаються в M2. BSP виконує весь M1, навіть коли QEMU надає два vCPU.

Хостовий `xtask` будується для Linux, працює з окремими каталогами профілів і перевіряє результат VM через serial та код завершення. Лише тестові kernel profiles використовують QEMU debug-exit.

Майбутній privilege boundary після M2/M3 проходитиме між монолітним kernel і native userspace через versioned syscall/IPC. Compositor, auth, package service й складні парсери житимуть у Ring 3. Повна схема та деталі в [SPEC.md](SPEC.md).
