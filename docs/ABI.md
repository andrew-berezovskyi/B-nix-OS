# ABI

The active boot contract uses Limine base revision 3, EFI64, and the System V AMD64 kernel entry convention. Native executable ABI, userspace startup, system calls, and IPC have no public interface yet. Versioning begins with the native ABI work in M3.

The serial test protocol reports `BNIX_METADATA`, `BNIX_PMM_READY`, `BNIX_VMM_READY`, `BNIX_STACKS_READY`, `BNIX_PMM_FREE`, `BNIX_PIT`, `BNIX_FB_*`, and `BNIX_BOOT_OK`. VM tests may emit `BNIX_FAULT_OK`, `BNIX_STACK_GUARD_FAULT`, frame allocator results, or `BNIX_VMM_OPS_OK` and `BNIX_VMM_FAULT_OK`. Fatal errors report `BNIX_PANIC` or `BNIX_EXCEPTION`. See [TESTING.md](TESTING.md) for expected evidence.
