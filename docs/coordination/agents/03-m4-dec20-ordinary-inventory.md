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
No QEMU run has been performed for this source yet. The lead owns
`cargo xtask test --suite storage-inventory-service` and stock shell
refusal verification. General mutable multipage RootFS, 32 MiB ordinary
user I/O, and arbitrary-device storage remain separate milestones.
