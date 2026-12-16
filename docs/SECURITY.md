# Security

The verified boot profile runs privileged code in a controlled VM. It trusts the host, OVMF, pinned Limine, verified boot assets, and the Rust toolchain. Limine provides the mapped response pages. The kernel checks pointer form, bounds, and the memory map. Boot asset hashes verify build inputs. Secure Boot, measured boot, and release signatures have yet to be implemented.

- The COM1 writer bounds polling and uses neither a heap nor locks.
- CPUID verifies long mode, NX capability, and four-level paging. The kernel loads its own PML4 and verifies EFER.NXE and CR0.WP. Section mappings enforce RX, R/NX, or RW/NX. The kernel excludes image pages from the direct map. Owned window frames lose their writable direct alias before they can become executable. Firmware MMIO and the retired Limine stack are outside the new root. The BSP, RSP0, and three IST stacks have an unmapped lower guard page. A single guard page detects accesses landing on it. Large stack adjustments that skip over it require future stack probing.
- The frame allocator rejects overlaps involving usable memory, excludes non-usable ranges and metadata, and rejects unaligned, unmanaged, or already-free frames. This checks allocator state. Owners must also retire references and mappings before releasing a frame.
- The kernel heap is supervisor RW/NX. An unmapped page borders each end, and allocator metadata is stored separately from the arena. The buddy core rejects out-of-bounds, misaligned, wrong-order, and already-free block releases. The Rust `GlobalAlloc` API still requires the original pointer and `Layout`. Reusing stale pointers after reallocation remains unsafe.
- GDT and IDT load before IRQs. The controlled double fault uses IST1. Paging tests intentionally trigger supervisor page faults and match CR2 and the error bits. Debug-exit is present only in VM test builds.
- VM runs use disabled networking, read-only OVMF code, and a private VARS copy. Legacy user data is kept out of test VMs.

Future trust boundaries include untrusted device input, malformed ELF, user pointers, and process isolation. For vulnerability reports, use a private channel agreed with the owner and include the commit SHA, the failing check, and sanitized logs.
