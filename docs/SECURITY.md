# Security

The verified boot profile runs privileged code in a controlled VM. It trusts the host, OVMF, pinned Limine, verified boot assets, and the Rust toolchain. Limine provides the mapped response pages. The kernel checks pointer form, bounds, and the memory map. Boot asset hashes verify build inputs. Secure Boot, measured boot, and release signatures have yet to be implemented.

- The COM1 writer bounds polling and uses neither a heap nor locks.
- CPUID verifies long mode, NX capability, and four-level paging. ELF segments have separate flags. M2 still needs kernel-owned page tables, direct-map alias protection, and stack guard pages.
- The frame allocator rejects overlaps involving usable memory, excludes non-usable ranges and metadata, and rejects unaligned, unmanaged, or already-free frames. This checks allocator state. Owners must also retire references and mappings before releasing a frame.
- GDT and IDT load before IRQs. The controlled double fault uses IST1. Debug-exit is present only in VM test builds.
- VM runs use disabled networking, read-only OVMF code, and a private VARS copy. Legacy user data is kept out of test VMs.

Future trust boundaries include untrusted device input, malformed ELF, user pointers, and process isolation. For vulnerability reports, use a private channel agreed with the owner and include the commit SHA, the failing check, and sanitized logs.
