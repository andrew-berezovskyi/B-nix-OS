# M4 mounted fixed-length partial file COW

The isolated `codex/m4-dec20-mounted-range-cow` branch preserves the
verified partial-range COW checkpoint
`8cfaa2a756914b495cf10d2583e1908be280f88d` and the independent portable
release/owner lifecycle checkpoint `c45d7d864267d18a833b5a313a29a5acaa814cbf`
through ordinary merge `b9ed882f5b63eba9667ee3a0e02c0f60c29b6150`.

The additive normal portable `WritableMount::write_streaming_range_path`
entry consumes an existing registered process and descriptor, immutable
trusted byte slice, caller-owned bounded lookup/stream scratch and
existing write options. It resolves only the descriptor's stored
canonical name, binds exact current checkpoint, credentials, write
access, stable inode and current file length, and uses the existing
immutable SliceSource. An authorized zero-length operation remains a
no-op, and a nonempty operation cannot extend the file. The partial
replacement stages only the intersecting sectors and necessary metadata
through the existing two-barrier publisher. The resulting file length
must match the looked-up old length. On verified success only the
issuing descriptor cursor advances. The existing public whole-file
streaming and buffered entries are unchanged.

The source uses the same write target preflight as the existing methods:
release and recovery status, owner/descriptor/access and checked cursor
arithmetic, then complete cached checkpoint equality. The canonical
path lookup uses the registered credentials, fresh explicit WriteOnly
grant and matching immutable inode identity. The existing write
failure classification and uncertain stage/publication poison rules
remain in effect; exact range, full, and other routine refusals do not
advance the cursor. Close/retire/release remain available after poison.
The released owner refuses the new entry before even a geometry query
and retains its final recovery distinction.

Mounted fixture evidence includes a 600-byte nested regular file on two
root directory leaves and three index pages. Two authorized native-model
registered owners retain independent read-write/read-only file cursors.
Another caller cannot acquire a grant through the parent directory, use
a foreign descriptor or write via the read-only peer. Invalid owner,
descriptor and access produce no backend block requests. A fixed write
of five bytes (RANGE) at logical 75 publishes new data sector 19 and
metadata sectors 20 (inode), 21 (index), 22 (root), with FLUSH, checkpoint
0, FLUSH. The second file data sector (12) remains the original immutable
extent; each retained predecessor sector is unchanged. Generation 9
root 22 and predecessor generation 8 recover, and an independent mounted
owner verifies every original or replaced byte of the file. Exact counts
are five sector writes and two FLUSHes. The independent peer cursor is
preserved until its own read. Empty/outside-file/full refusals preserve
all bytes, the old checkpoint and cursor, and do not poison the owner.

The failure controls include checksum-valid substitution of a root at
the same generation (zero writes), and an actual injected RootFlush error
after one completed changed data sector and four sector writes. The old
checkpoint and cursor remain unchanged, further operations require
recovery, and retirement and idempotent release retain the old verified
checkpoint and recovery status. All geometry/read/write/flush activity
remains exactly unchanged after logical release. The older release suite
also exercises the new public entry.

Exact pinned WSL host tests with one Cargo build job:
- `cargo test --locked --offline -p bnix-rootfs mounted_fixed_range` (3/3, exit 0).
- `cargo test --locked --offline -p bnix-rootfs --quiet` (177/177, exit 0).
- `cargo test --locked --offline -p bnix-vfs --quiet` (5/5, exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` (exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` (exit 0).
- `cargo fmt --all` (exit 0).

All tests passed on the first attempt. Exact logs:
`target/bnix/mounted-range-cow-host/{focused,full,vfs,host-clippy,free-clippy}.log`.
The suite includes all legacy one-page, portable 32 MiB partial/whole-file
and independent release tests. Neither kernel/driver/device admission,
syscall ABI nor runner files changed. No QEMU was run. A separate
explicitly enrolled ordinary writable Q35 profile could exercise a
single checked in-file patch with the current 128-byte captured syscall
and a strict unchanged-suffix/old-generation raw-image oracle. That
requires coordinated native adapter, phase/sector guard, release and
fresh read-only recovery evidence. Bulk ordinary 32 MiB writes still
need batching or a verified extent-compaction policy and remain outside
this result.
