# ABI

M1 має лише boot contract Limine base revision 3, UEFI64 і System V AMD64 kernel entry. CLI мережі, native executable ABI, userspace startup, syscalls і IPC ще не мають callable interface. Перший native ABI буде версіоновано разом з M3.

Serial test protocol містить `BNIX_METADATA`, `BNIX_PIT`, `BNIX_FB_*`, `BNIX_BOOT_OK`, а також `BNIX_PANIC` та `BNIX_EXCEPTION`. VM-test fault path підтверджує контрольований вектор через `BNIX_FAULT_OK`. Точний вердикт описано в [TESTING.md](TESTING.md).
