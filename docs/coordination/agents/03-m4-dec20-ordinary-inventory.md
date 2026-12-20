# M4 ordinary read-only inventory scale

This isolated source is based on the verified integration checkpoint 8ab1ca3.
It enrolls one explicit ordinary `q35-rootfs-inventory-ro-v1` profile using
the unchanged sole-BSP, late-inserted, exclusively reserved Q35 VirtIO
storage lease. It requires read-only feature negotiation and matching GPT
copies on a newly created 4096-sector (512-byte sector) regular image. The
single partition is 64..=2111 and uses the distinct tag 0x3f GUID family.
Stock/cold/physical device acquisition, writable and AP paths are unchanged.

The current (slot 1/generation 2/root 3) and predecessor
(slot 0/generation 1/root 2) trees each receive complete independent
inventory scans. The root has two directory blocks and 38 global index
blocks, root/child owner UID 1001 GID 2002 mode 0700, 40 child directories
and 1000 regular files. The first two files contain one byte each (a5/5a).
The final foreign-owned inode (UID 1002 GID 2003 mode 0600) denies the
ordinary caller. Each tree independently accounts for 1166 owned blocks
including the peer-root reservation. The scratch capacity is 1040 nodes,
40 directory jobs and 1100 extent records with a 120-leaf budget.
The actual read-only mounted owner uses a fallible heap lookup buffer of
1040 index records for this exact inventory shape; prior profiles retain
64 lookup records. No user-visible descriptor capacity or read/write
ABI has changed.

The private ordinary Ring 3 workload samples two one-byte files and a
far empty file with independent descriptor cursors and EOF; checks missing
and foreign denial and refused writable open/create/unlink/rename;
leaves one descriptor for automatic owner retirement. A separate
pre-callback denied root search must cause zero block requests. The
runner requires exactly three profiles per CPU model (matched immutable
fixture, cross-branch alias refusal, and writable device refusal) with
verified release and complete media comparisons even on failed guests.
The independently encoded matched and alias raw SHA-256 values are

- Matched 3e0bc02e9e5455fda2e9120b157758c65d88649d0250e6ca0b87958fbecf75ce.
- Alias f16f380201a1f889918c1c83324503554c63d95fbadd7595e298490cd4fa1ae7.

The exact host independent wire digest test, strict xtask Clippy
(all targets), freestanding private storage-probe shell Clippy, and
freestanding ordinary storage-service profile Clippy each exited zero
under pinned WSL Rust. Logs are in
`target/bnix/ordinary-inventory-host/{oracle,xtask-clippy,shell-clippy,kernel-clippy}.log`.
Actual source checkpoint `e9facb609f1d161fb1539144d9418acaab9e09a8`
was tested after independent QA source review. The first inventory command
exited nonzero before VM creation because the isolated target lacked its
pinned Limine cache. The existing three verified regular boot assets were
copied from the lead's exact cache and xtask confirmed the pinned Limine
hash. The initial preflight transcript remains in
`target/bnix/ordinary-inventory-host/inventory-qemu-preflight-failed.log`.
The same command, with `BNIX_STORAGE_QEMU_TRACE=1`, then completed exit 0.
All six actual q35/TCG, OVMF, 256 MiB, one-BSP guests produced the strict
expected result and reached normal boot readiness:

| CPU | Matched | Alias refused | Writable backend refused |
| --- | ---: | ---: | ---: |
| qemu64 | 14.37 s | 9.92 s | 9.91 s |
| max | 13.78 s | 9.20 s | 9.31 s |

The host stopped each ordinary guest normally. All six complete images
equaled their independently encoded initial hashes. Both admitted guests
reported the exact 41-directory, 1000-file, 1166-owned-block inventory
and zero backend commands on denied root search. Actual native owner
evidence was `owners=1 retired=1 archive_opens=1 persistent_opens=3
persistent_read_bytes=2 retired_open=1 descriptors=0`. Alias refusal
was `inventory-overlap`; the writable attachment refusal was
`not-readonly` with bus mastering and queue inactive. Every result
included verified device reset, PCI Command/BAR restoration, MMIO
unmapping and frame reclamation. The private ISO SHA-256 was
`d486c3ef107bbc2acb864fe92b65fa6718173fca0638437dc6aa671546e9f987`.

The exact `cargo xtask test --suite storage-lifecycle` with the same
observational trace also exited 0. Both native lifecycle guests passed
(qemu64 10.18 s, max 9.85 s) and both entire images were unchanged.
Both stock refusal guests passed (qemu64 7.11 s, max 6.64 s), each
reporting precisely 28 unknown commands and no private probe success.
Their respective private and stock ISO hashes were
`f6b24089e84456ef447c7a0369c0d5d2810d5b63b377a6ced94060483065f823`
and `bd0f46ffe79fbdd235e32951c85e08a692e255828dd75c07340de0c1125f188b`.

The exact run logs and exit files are in
`target/bnix/ordinary-inventory-host/{inventory-qemu,lifecycle-qemu}.{log,exit}`.
Raw images, serial, observational QEMU traces and result files reside in
`target/bnix/{storage-inventory-service,storage-lifecycle,normal}`.
These are controlled immutable inventory-scale and owner-lifecycle proofs.
General mutable multipage RootFS, 32 MiB ordinary user I/O, and
arbitrary-device storage remain separate milestones.
