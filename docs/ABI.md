# ABI

The active boot contract uses Limine base revision 3, EFI64, and the System V AMD64 kernel entry convention. Native executable ABI, userspace startup, system calls, and IPC have no public interface yet. Versioning begins with the native ABI work in M3.

The serial test protocol reports `BNIX_METADATA`, `BNIX_PMM_READY`, `BNIX_PIT`, `BNIX_FB_*`, and `BNIX_BOOT_OK`. VM tests may emit `BNIX_FAULT_OK` or the frame allocator evidence defined in [TESTING.md](TESTING.md). Fatal errors report `BNIX_PANIC` or `BNIX_EXCEPTION`.
