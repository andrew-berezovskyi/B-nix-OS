# ABI

The active boot contract uses Limine base revision 3, EFI64, and the System V AMD64 kernel entry convention. Native executable ABI, userspace startup, system calls, and IPC have no public interface yet. Versioning begins with the native ABI work in M3.

The dedicated Ring 3 VM profiles enter with CS `0x23` and SS `0x1b`. The private interrupt vector `0x80` exists in the selected VM test profiles. It validates the CPU frame on TSS.RSP0, returns to Ring 3 once through IRETQ, then resumes the original BSP call on request. Its only input is a fixed request ID from the in-tree payload.

The serial test protocol reports `BNIX_METADATA`, `BNIX_PMM_READY`, `BNIX_VMM_READY`, `BNIX_STACKS_READY`, `BNIX_PMM_FREE`, `BNIX_PIT`, `BNIX_FB_*`, and `BNIX_BOOT_OK`. VM tests may emit `BNIX_FAULT_OK`, `BNIX_STACK_GUARD_FAULT`, frame allocator results, or `BNIX_VMM_OPS_OK` and `BNIX_VMM_FAULT_OK`. Fatal errors report `BNIX_PANIC` or `BNIX_EXCEPTION`. See [TESTING.md](TESTING.md) for expected evidence.

The Ring 3 suite adds `BNIX_USER_ARMED`, ordered `BNIX_USER_GATE` and `BNIX_USER_OK` evidence, or a hardware `BNIX_EXCEPTION` followed by `BNIX_USER_FAULT_OK`.

The process address-space tests add `BNIX_SPACE_ROOTS`, `BNIX_SPACE_FOREIGN`, and `BNIX_SPACE_OK`. The internal checked copy interface accepts byte slices and lower-half virtual addresses. Range validation happens before touching either buffer. A zero-length copy validates the address as a user address and accesses no page. The kernel's internal error types are separate from future syscall result codes.
