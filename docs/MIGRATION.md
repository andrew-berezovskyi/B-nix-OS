# Міграція з v1

Legacy `main` закріплено через `legacy/v1-x86` та `legacy-v1-baseline`. Повторна збірка за [аудитом](LEGACY_AUDIT.md) виконується з архіву джерел в одноразовому каталозі. Існуючий `c_drive.img` не під’єднується до v2. Він виключений зі staging tree міграції та ігнорується локально. Його вміст у Git baseline доступний з історії. Дані користувача не мігрувалися.

v2 використовує новий Rust workspace, ELF64, UEFI, Limine і xtask. Legacy C, Makefile, generated binaries, ISO і ресурси збережено в legacy history. Стабілізаційна гілка та її Linux-конфігурація також лишаються доступними.
