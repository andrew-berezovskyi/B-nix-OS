# ABI

The active boot contract uses Limine base revision 3, EFI64, and the System V AMD64 kernel entry convention.

## Static ELF64 entry ABI

The checkpoint accepts little-endian x86-64 `ET_EXEC` images with up to 64 program headers and 1,024 owned load pages. Load pages are distinct, readable, and enforce W^X. The entry lies in a file-backed executable segment. Images use fixed virtual addresses. Dynamic linking, TLS segments, and executable stacks are unsupported.

On entry, RSP is 16-byte aligned in a four-page RW/NX user stack with a lower guard. The stack begins with 64-bit `argc`, `argv` pointers followed by NULL, and `envp` pointers followed by NULL. Auxiliary pairs are `AT_PAGESZ=4096`, `AT_ENTRY` with the executable entry address, and `AT_NULL=0`. The stack owns the NUL-terminated argument and environment strings, limited to 32 entries per vector and 8 KiB combined storage. Init receives `argv[0]=/sbin/init` and an empty environment. IPC and general process creation remain M3 work.

## Native syscall ABI v1

Use the x86-64 `SYSCALL` instruction with the call number in `RAX`. Arguments use `RDI`, `RSI`, `RDX`, `R10`, `R8`, and `R9`. A returning call writes `RAX`, clobbers `RCX` and `R11`, and preserves the other general-purpose registers. IRETQ returns with arithmetic flags preserved and system flags, including IF, DF, and AC, cleared for the current single-BSP phase. A new synchronous context starts with reset x87/SSE/SSE2 registers and zero FS/GS bases. Returning calls preserve that user state. FSGSBASE instructions are available on CPUs that advertise the feature. There is no TLS setter syscall or XSAVE/AVX support yet.

| Number | Call | Result |
|---|---|---|
| 0 | `exit(status)` | Records the low 32 bits of `RDI` as the exit status and returns to the kernel owner. |
| 1 | `write(handle, address, length)` | Handle 1 writes bytes to the bootstrap COM1 console. The kernel validates and copies the whole range before emitting anything. The limit is 256 bytes per call. A successful call returns the number of bytes written. |

Errors are negative signed values in `RAX`. `-5` is an I/O error before any byte is sent, `-9` is a bad handle, `-14` is inaccessible or invalid user memory, `-22` is an oversized request, and `-38` is an unsupported call number. A zero-length write validates the user address without reading any page. Invalid return RIP or noncanonical/non-user RSP terminates the current process instead of attempting IRETQ. A synchronous user fault returns a kernel-side outcome with its vector, error code, and CR2 for a page fault.

The current implementation launches only in-tree payloads on the BSP. It has one running process at a time and explicitly destroys an address space after returning to the owner. A separately allocated inactive sibling can survive another process's exit or fault.

The dedicated Ring 3 VM profiles enter with CS `0x23` and SS `0x1b`. The private interrupt vector `0x80` exists in the selected VM test profiles. It validates the CPU frame on TSS.RSP0, returns to Ring 3 once through IRETQ, then resumes the original BSP call on request. Its only input is a fixed request ID from the in-tree payload.

The serial test protocol reports `BNIX_METADATA`, `BNIX_PMM_READY`, `BNIX_VMM_READY`, `BNIX_STACKS_READY`, `BNIX_PMM_FREE`, `BNIX_PIT`, `BNIX_FB_*`, and `BNIX_BOOT_OK`. VM tests may emit `BNIX_FAULT_OK`, `BNIX_STACK_GUARD_FAULT`, frame allocator results, or `BNIX_VMM_OPS_OK` and `BNIX_VMM_FAULT_OK`. Fatal errors report `BNIX_PANIC` or `BNIX_EXCEPTION`. See [TESTING.md](TESTING.md) for expected evidence.

The Ring 3 suite adds `BNIX_USER_ARMED`, ordered `BNIX_USER_GATE` and `BNIX_USER_OK` evidence, or a hardware `BNIX_EXCEPTION` followed by `BNIX_USER_FAULT_OK`.

The process address-space tests add `BNIX_SPACE_ROOTS`, `BNIX_SPACE_FOREIGN`, and `BNIX_SPACE_OK`. The internal checked copy interface accepts byte slices and lower-half virtual addresses. Range validation happens before touching either buffer. A zero-length copy validates the address as a user address and accesses no page. The write syscall translates expected user-address errors into `-14`.

Boot emits `BNIX_INITRAMFS_READY` after validating the archive and resolving the init path. Init writes via its native syscall, then the kernel emits `BNIX_INIT_READY` after its Ring 3 exit and frame recovery. The syscall suite adds ordered call, fault, invalid-return, sibling, and teardown markers. See [TESTING.md](TESTING.md).

The native image also contains `/bin/shell`, a separate static ELF64. It accepts `-c COMMAND`, where `COMMAND` is up to 1,024 bytes of UTF-8 with control characters rejected except horizontal tabs. Commands are `help`, `echo TEXT`, and `exit [STATUS]`. Blank input succeeds. Unsupported commands return 127 and malformed input returns 2. An argument contains one command, with no separators, shell expansion, pipes, or launch of external programs. The VM profile invokes it synchronously and observes its real exit status. A scheduled interactive CLI requires native spawn, wait and input.

The VM-test sleep profile uses call number 2. It accepts 1–32 serviced PIT ticks, returns zero on resumption, and rejects invalid delays with `-22`. Ordinary images return ENOSYS for this call. The test defines neither elapsed wall time nor a public sleep ABI.

The VM-test wait profile uses call number 3 with the child PID in RDI. Zero is invalid. A foreign, absent or already reaped PID returns `-10`. Nonnegative results encode normal exit in the low 32 bits, an attributable fault as `(1 << 60) | (vector << 32) | error_u32`, and an invalid return as `2 << 60`. The ordinary ABI returns ENOSYS for this number. The VM exercises a live child that parks its parent, normal exit, #UD, and repeat and foreign rejection.

The COM1 test profile uses call 4 for bounded reads from console handle 1. It validates the full user destination before parking and before consuming UART bytes. The IPC test profile uses calls 5 and 6 for one authorized sender/receiver pair with one kernel-owned message of up to 32 bytes. The scheduler derives the caller identity from its active process. A full mailbox returns `-11`, a short receive returns `-90`, and an already parked receiver wakes with `-32` when its sender exits. Rejected operations preserve the message. Endpoint closure drops pending fixture data. All three IDs return ENOSYS in ordinary images.

The spawn test uses call 7 with a user pointer and length in RDI and RSI. It snapshots an absolute archive pathname of 1–128 bytes, validates it, and loads an ELF from the read-only boot archive. The recorded parent comes from the running context. The temporary root is reclaimed if process admission fails. PIDs fit the positive signed result range. This first profile sets only `argv[0]`. Ordinary images return ENOSYS for this test ID.

The separate spawn-args profile extends call 7 with a descriptor vector pointer in RDX and count in R10. A descriptor is two little-endian u64 values for string address and length. Count is 0–4, each string is at most 128 bytes, embedded NUL is rejected, and the path plus arguments total at most 200 bytes. The snapshot owns the strings before admission. The archive pathname becomes `argv[0]`. This remains a private test interface.
