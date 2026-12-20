# M4 portable multipage nested file rename

The isolated `codex/m4-dec20-multipage-nested-rename` branch builds on
the portable existing-file COW checkpoint
`a78d13a1ff787861a40445e71d81156fa117bcfa`. No root format, native
device profile, syscall or runner changed.

For same-parent regular-file rename, an existing canonical parent grant
continues to require exactly one child directory leaf and registered
search/write permissions. The source identity comes from the live
descriptor. The root may contain multiple directory extents and global
index pages. A bounded lookup locates both the stable parent descriptor's
index page and the exact source file's metadata record; these may live
on different pages. The source record and parent index location are
rechecked after both complete retained inventories are verified. COW
reserves a new parent leaf, stable child descriptor, only the parent index
page and the root outside both retained trees. The selected root is
re-read and its checksum verified before replacing the one index page.
Ancestor leaves, all unaffected index pages and the original inode/data
remain unchanged. The legacy one-page root rewrite and mutation order
remain intact. The owner rebinds existing descriptors only after confirmed
durable publication; their inode, mode of access and individual cursors
remain intact. Wrong-parent, existing-name, denied, no-op and full-space
handling still follows the prior policy.

Three focused in-memory tests exercise a two-leaf root and three index
pages, with parent descriptor record on page 15, source file record on
page 16 and unrelated sibling/spare records on page 17. The successful
rename publishes generation 9/root 23/slot 0 using new child leaf 20,
parent descriptor 21, parent index page 22 and root 23, with the existing
two-barrier checkpoint protocol (five writes/two FLUSHes). It leaves every
byte in relative sectors 1..19 and 24..39 unchanged. The fresh mounted
owner resolves the new name with exact original payload and unchanged
empty spare and sibling, while the old name is absent. Cross-process live
access/cursor retention, parent denial, collision, no-op and full-pinned
capacity are checked. Budget refusal has zero writes; a short first
stage records the exact failed transfer without rebinding; a RootFlush
failure records four attempted completed writes and one failed FLUSH,
retains the old checkpoint and live handle fields, and prevents further
work until recovery. Both failures recover the older current generation.

Under pinned WSL Rust and one Cargo build job the exact tests passed:

- `cargo test --locked --offline -p bnix-rootfs multipage_nested_rename` (3/3, exit 0).
- `cargo test --locked --offline -p bnix-rootfs --quiet` (161/161, exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` (exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` (exit 0).
- `cargo fmt --all` (exit 0).

Initial strict host lint refused an unnecessarily complex nested tuple
for the page/metadata location (all tests had passed). It was replaced
with named fields, and the corrected source passed the full checks.
Preserved initial diagnostic and final exact logs:
`target/bnix/multipage-rename-host/{initial-host-clippy-failure,focused,full,host-clippy,free-clippy}.log`.

This does not extend direct root-level multi-leaf rename, multi-leaf
child directory rename, cross-parent rename, nested multipage creation
or removal, rebalancing, or writable device authority. No native QEMU
acceptance is claimed. The integrated ordinary writable guard still
requires its existing one-page geometry and bounded profile.
