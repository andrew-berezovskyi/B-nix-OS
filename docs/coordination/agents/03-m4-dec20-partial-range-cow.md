# M4 portable fixed-length partial range COW

This isolated `codex/m4-dec20-partial-range-cow` branch starts from
`323954574f8a7a9db8b8b980e1b8758bd5ba86ac`. It exposes an additive
`file_write::write_at_streaming_range` API for a nonempty range wholly
inside the existing file length. An authorized empty range retains the
existing no-op policy. The old file may be at most 32 MiB and a single
range may touch at most 128 logical sectors. Direct lookup retains its
existing single root directory leaf constraint; multi-page index lookup
and one-page relocation remain available through the previously verified
file-write machinery. Legacy buffered and streaming whole-file calls
preserve their exact existing wire and publication behavior.

Both complete retained inventories and explicit pins determine the free
contiguous run. The new plan reserves only affected logical sectors plus
one inode, index page and root. The original inode's immutable prefix
and suffix extent slices are represented in file order around the new
data run, merging physically contiguous pieces only when contiguous in
logical file order. This keeps the old sectors reachable where they are
unchanged, while both complete retained snapshots preserve their own
ownership. The existing v1 inode encoder validates every extent,
nonoverlap, exact dense coverage and finite capacity (28 extent records
at 512-byte sectors; 252 at 4096-byte sectors). Capacity exhaustion is a
typed preflight refusal before the source or device is called for a write.
The old metadata/checksum is revalidated after both inventories; the
same inode encoder runs again before staging. The plan retains the
original length and file identity. Old partial boundary bytes are copied
with the existing authorized private read path. Only the supplied
overlap is exposed to the source, and a replacement of the final partial
sector zeroes padding while the original sector stays unchanged.

The source uses the exact existing snapshot/slot preflight, staged data
and metadata checks, full observed transfer counts, same root publisher
and two-barrier acknowledgment. Failure records count only completed
new data sectors and preserve the prior checkpoint. The new mode does
not change the ordinary native scheduler, transport, driver profile,
system call ABI, or mounted owner. No source under QA's mounted owner
or VFS descriptor ownership changed.

The deterministic in-memory 32 MiB fragmented-file test writes six bytes
across the physical-extent boundary. The exact first operation stages
sectors 7 and 8 (data), 9 (inode), 10 (index), and 11 (root), then FLUSH,
checkpoint 0 and FLUSH. Generation 9 maps the old prefix, the two new
sectors and the old suffix. A second overlapping four-byte update stages
12 and 13 (data), 14 (inode), 15 (index), 16 (root), then FLUSH, checkpoint
1 and FLUSH. Both operations make six sector writes and two FLUSHes,
instead of replacing all 65,536 old data sectors. Generation 10 and
retained generation 9 independently validate complete inventories and
every logical byte of their 32 MiB files; the original fragmented data,
guard sectors and former published physical sectors remain byte-exact.
Additional tests verify the final short logical sector's zero padding,
unchanged old tail, fixed bounds, changed-sector cap, allocation/full
and inode-extent capacity refusal, coalescing, short source and device
transfers, root barrier failure, precise completed-sector progress and
old durable data after recovery.

The initial compile detected an offset variable in the unchanged legacy
large-file test that had previously been declared in its extracted
fixture construction. The test-only binding was restored. Initial
diagnostic is preserved in
`target/bnix/partial-range-cow-host/initial-compile-failure.log`.

Corrected source passed under pinned WSL Rust and one Cargo build job:
- `cargo test --locked --offline -p bnix-rootfs fixed_range` (5/5, exit 0).
- `cargo test --locked --offline -p bnix-rootfs --quiet` (171/171, exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` (exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` (exit 0).
- `cargo fmt --all` (exit 0).

Final logs:
`target/bnix/partial-range-cow-host/{focused,full,host-clippy,free-clippy}.log`.
A separate native owner must integrate the bounded range policy and
verify geometry, both retained inventories and publication guard with
actual QEMU data/reopen/refusal and interruption cases. The existing
128-byte public write capture cannot by itself support efficient
sequential native whole-file replacement: repeated range updates may
reach the v1 extent capacity and require deliberate bounded batching
or compaction. Large native transaction ownership and arbitrary-device
enrollment remain separate. This checkpoint is portable evidence only,
with no native 32 MiB acceptance claim.
