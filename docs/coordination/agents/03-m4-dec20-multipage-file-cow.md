# M4 portable multipage existing-file COW

The isolated branch `codex/m4-dec20-multipage-file-cow` starts from
integration checkpoint `23db4d599b8948647477bb41e46ec70bd2b8525a`.
It extends existing-file buffered and streaming writes to a multi-page
global inode index. The v1 root, child, index, inode and checkpoint wire
formats are unchanged. The direct shallow operation still resolves a
single root directory leaf. An already authorized canonical file path
may use multiple root directory leaves, which the new root preserves.
Namespace create, remove and rename still have their existing one-page
constraints.

The replacement planner still holds the complete current and predecessor
inventories plus explicit caller pins. Before any mutation, the bounded
index lookup identifies the single page containing the authorized inode.
It consumes the supplied inventory block budget for a multi-page index.
Both complete tree scans remain mandatory before staging, including the
global order and physical overlap checks. The existing planner allocates
new file data, one inode, one index page and one root as before. The old
index page is copied with only the selected file's metadata LBA replaced.
The selected root is re-read and its complete cached checksum revalidated;
the root descriptor encoder splits the relocated index extent if needed
while preserving the original logical order of the remaining index pages
and every directory extent. The other index pages and child descriptors
remain reachable and byte-exact. A root descriptor too full for the
additional extent records is refused before any sector write. The legacy
one-page encode and publication order remain unchanged. The operation
does not reclaim either retained tree or alter user access rights.

Tests use deterministic in-memory regular sectors:
- A direct buffered cross-sector overwrite with two global index pages,
  no-op behavior, selected inode relocation, complete byte readback and
  both prior trees retained.
- A canonical nested streaming cross-sector write with two root leaves
  and three global index pages, mutation of the middle index page only,
  exact unaffected metadata and sibling data, cursor/permission
  isolation, six writes/two FLUSHes and fresh mount/readback.
- Bounded index lookup failure, full pinned capacity and real injected
  RootFlush error with old checkpoint and cursor preserved. No writes on
  preflight refusal; the uncertain failure requires recovery.
- The shared root encoder copies first, middle and last index pages
  in logical order and preserves untouched output on extent/location
  and full descriptor errors.

The first compile detected omitted callers of the shared extent validation
helper in the child codec and two immutable test-sector borrows. Those
were corrected without changing wire semantics; the original exit-1
diagnostic is retained in
`target/bnix/multipage-cow-host/initial-compile-failure.log`.
The corrected source passed the following commands under pinned WSL Rust:

- `cargo test --locked --offline -p bnix-rootfs multipage` (3/3, exit 0).
- `cargo test --locked --offline -p bnix-rootfs relocate_one_index_page` (1/1, exit 0).
- `cargo test --locked --offline -p bnix-rootfs --quiet` (158/158, exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` (exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` (exit 0).
- `cargo fmt --all` (exit 0).

Logs are `target/bnix/multipage-cow-host/{multipage,relocation,full,host-clippy,free-clippy}.log`.
Prior one-page and 32 MiB streaming unit tests remain part of the 158
passing tests. No native transport, device authority, kernel, runner or
QEMU change was made. The ordinary writable driver still requires a single
root/index leaf and bounded fixture geometry. General multi-page namespace
editing, enlarged verified scratch and both-generation publication guard,
larger ordinary user I/O, further directory growth/rebalancing, and native
interruption/recovery proof remain required before M4 acceptance.
