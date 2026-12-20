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
| 3 | `wait(pid)` | Reaps one direct child and returns its encoded terminal status. Blocks while the authorized child is alive. |
| 4 | `read(handle, address, length)` | The interactive shell authorized by init can read 1–64 bytes from handle 1. Returns the number of bytes copied and blocks while the UART has no data. |
| 5 | `send(peer, address, length)` | Sends a 1–32 byte message to the bound peer and returns the message length. A send to the occupied mailbox returns `-11`. |
| 6 | `receive(peer, address, length)` | Receives a complete message from the bound peer, blocking when the mailbox is empty. Returns the message length. A short destination returns `-90` and preserves the queued message. |
| 7 | `spawn(path, length, arguments, count)` | PID 1 can start `/bin/shell` from the immutable boot archive. A successful call returns a positive PID. |
| 8 | `file_open(path, length, flags)` | Open a canonical absolute existing regular file. The default source is immutable initramfs. The opt-in Q35 storage profiles resolve `/mnt/rootfs/` paths within the admitted RootFS volume. Paths are 1–128 bytes. Flags 0, 1 and 2 select read-only, write-only and read/write access. Write opens on immutable sources return `-30`. Eight total descriptor slots per process, numbered 16–23, cover both sources. |
| 9 | `file_read(descriptor, address, length)` | Copy up to 256 bytes to checked user memory. Return the actual byte count, or zero at EOF. The cursor stays at its previous position if copying to userspace fails. |
| 10 | `file_seek(descriptor, offset, origin)` | Return the new position. Origins 0, 1 and 2 select the start, current position and end. Origins 1 and 2 accept a signed 64-bit delta. |
| 11 | `file_close(descriptor)` | Release a process-local descriptor and return zero. |
| 12 | `file_write(descriptor, address, length)` | Capture up to 128 bytes of checked user memory before the scheduler dispatches the operation. Only a writable descriptor can commit. The returned byte count is published durably by the scoped RootFS owner; on uncertainty the owner refuses further I/O until recovery. Invalid source memory is rejected before any filesystem mutation. |
| 13 | `file_rename(descriptor, destination, length)` | Snapshot a canonical absolute destination of 1–128 bytes before dispatch. A live descriptor supplies the source identity, and registered credentials authorize mutation of the parent directory independently of the descriptor's read/write mode. The scoped writable RootFS admits one shallow same-volume rename, returning zero after durable publication or an unchanged same-name request. All matching open handles preserve their access and cursor. Immutable providers return `-30`, a foreign mount destination returns `-18`, an invalid destination returns `-22`, an invalid descriptor returns `-9`, and an inaccessible pointer returns `-14`. An existing destination returns `-17`; uncertain publication fails closed. |
| 14 | `file_remove(path, length, kind)` | Snapshot a canonical absolute shallow pathname of 1–128 bytes; kind 0 removes a regular file and kind 1 removes an empty directory. The mount derives the target inode after verifying the registered process's parent-directory permission and exact checkpoint. The caller supplies no inode or file-data access. A live dependent descriptor returns `-16`, a missing name `-2`, immutable mount `-30`, wrong type `-20` or `-21`, nonempty directory `-39`, invalid path or kind `-22`, inaccessible pointer `-14`. Return zero after durable publication. Native unlink acceptance is scoped to its separate Q35 profile; directory removal requires its own native fixture. |

Errors are negative signed values in `RAX`. `-2` is a missing file, `-5` is an I/O error before any byte is sent, `-9` is a bad handle, `-14` is inaccessible or invalid user memory, `-22` is an invalid argument, `-24` is a full process descriptor table, and `-38` is an unsupported call number. A zero-length write validates the user address without reading any page. Invalid return RIP or noncanonical/non-user RSP terminates the current process instead of attempting IRETQ. A synchronous user fault returns a kernel-side outcome with its vector, error code, and CR2 for a page fault.

The current implementation launches in-tree payloads on the BSP. The production process owner schedules independently mapped tasks, destroys each inactive child address space before publishing its terminal status, and drains its remaining owned address spaces on bootstrap errors.

The dedicated Ring 3 VM profiles enter with CS `0x23` and SS `0x1b`. The private interrupt vector `0x80` exists in the selected VM test profiles. It validates the CPU frame on TSS.RSP0, returns to Ring 3 once through IRETQ, then resumes the original BSP call on request. Its only input is a fixed request ID from the in-tree payload.

The serial test protocol reports `BNIX_METADATA`, `BNIX_PMM_READY`, `BNIX_VMM_READY`, `BNIX_STACKS_READY`, `BNIX_PMM_FREE`, `BNIX_PIT`, `BNIX_FB_*`, and `BNIX_BOOT_OK`. VM tests may emit `BNIX_FAULT_OK`, `BNIX_STACK_GUARD_FAULT`, frame allocator results, or `BNIX_VMM_OPS_OK` and `BNIX_VMM_FAULT_OK`. Fatal errors report `BNIX_PANIC` or `BNIX_EXCEPTION`. See [TESTING.md](TESTING.md) for expected evidence.

The Ring 3 suite adds `BNIX_USER_ARMED`, ordered `BNIX_USER_GATE` and `BNIX_USER_OK` evidence, or a hardware `BNIX_EXCEPTION` followed by `BNIX_USER_FAULT_OK`.

The process address-space tests add `BNIX_SPACE_ROOTS`, `BNIX_SPACE_FOREIGN`, and `BNIX_SPACE_OK`. The internal checked copy interface accepts byte slices and lower-half virtual addresses. Range validation happens before touching either buffer. A zero-length copy validates the address as a user address and accesses no page. The write syscall translates expected user-address errors into `-14`.

Boot emits `BNIX_INITRAMFS_READY` after validating the archive and resolving the init path. Init writes via its native syscall, then the kernel emits `BNIX_INIT_READY` after its Ring 3 exit and frame recovery. The syscall suite adds ordered call, fault, invalid-return, sibling, and teardown markers. See [TESTING.md](TESTING.md).

## Portable GUI damage admission

The GUI protocol library keeps surface attachment keys local to the compositor session. The transport adapter must authenticate the producer and resolve the session's live receiver before admitting its damage frame. The registry checks the exact receiver and attachment generation before decoding rectangles against the current surface dimensions. Before consuming queued regions, it checks both again. A replaced attachment or disconnected receiver invalidates the work even when rectangle dimensions have stayed the same or disconnect pruning has yet to run.

Compositor-owned surfaces use the separate ownerless path. This contract validates rectangle admission only. The compositor still owns visibility, lock-screen composition and backing buffer synchronization. The implementation currently runs as a portable library without native shared-memory transport.

`ReceiverFrames` connects attachment admission with the existing bounded buffer pool. The compositor creates one queue for each authenticated receiver generation in its own session. Each buffer binds to one exact attachment. Submission borrows immutable backing bytes up to the declared validated extent and stores the accepted damage with the same queued buffer serial. Starting a read rechecks the live attachment and receiver. A replaced or disconnected attachment can discard pending work without exposing its pixels. A consumer finishes its exact read before the buffer becomes reusable. The native transport must enforce snapshot immutability and release resources only after both composition and presentation have stopped accessing them.

The native image contains `/bin/shell`, a separate static ELF64. Init starts it with `--interactive`. The shell accepts CR, LF and CRLF line endings and bounds each input line to 1,024 bytes. Commands are `help`, `echo TEXT`, `cat PATH` and `exit [STATUS]`. UTF-8 input rejected by the command parser does not run. The `-c COMMAND` fixture path keeps its numeric results for unknown commands (127) or malformed input (2). Pipes, expansion, redirection and external commands remain outside the implemented command grammar.

The VM-test sleep profile uses call number 2. It accepts 1–32 serviced PIT ticks, returns zero on resumption, and rejects invalid delays with `-22`. Ordinary images return ENOSYS for this call. The test defines neither elapsed wall time nor a public sleep ABI.

Wait receives the child PID in RDI. Zero is invalid. A foreign, absent or already reaped PID returns `-10`. Nonnegative results encode normal exit in the low 32 bits, an attributable fault as `(1 << 60) | (vector << 32) | error_u32`, and an invalid return as `2 << 60`. The private wait profile also exercises #UD and foreign rejection.

The console call validates the full user destination before parking and before consuming UART bytes. The process owner grants serial input to the exact interactive child launched by init after a successful copy from their mailbox. A process without that access gets `-13`. The ordinary image binds the mailbox in the init-to-shell direction and checks both identities. The sender and receiver pass the peer PID in RDI, user address in RSI, and length in RDX. Unauthorized endpoints return `-13`. A bad pointer returns `-14` before transfer. An already parked receiver wakes with `-32` when its sender exits. Closing an endpoint drops its queued data. A general endpoint registry, handle transfer, IPC timeouts and shared memory remain outside this bootstrap interface.

Spawn snapshots a validated absolute pathname of 1–128 bytes from RDI and RSI. RDX and R10 give the address and count of an optional descriptor vector. Each descriptor contains two little-endian u64 values for string address and length. Count is 0–4, each string is at most 128 bytes, embedded NUL is rejected, and the path plus arguments total at most 200 bytes. The kernel owns the snapshot before admission, and the pathname becomes `argv[0]`. The process owner derives the parent from the running context, enforces the production allowlist with `-13`, and reclaims provisional roots if admission fails.
