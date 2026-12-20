# M4 portable multipage root file rename

This isolated branch `codex/m4-dec20-multipage-root-rename` starts from
the verified portable nested rename checkpoint `0aff202364066bf721cb485a7ee7f0c116049081`.

The ordinary syscall currently captures at most 128 write bytes, and each
successful nonempty write stages a full COW file before the two durability
barriers. An ordinary sequential 32 MiB workload would involve 262,144
public write calls, each with a whole-file replacement. A viable larger
transaction needs explicit authenticated descriptor ownership, retained
generation and cursor binding, bounded immutable staged input or a
checked incremental COW design, reservation and abort handling, native
user-copy bounds, and clearly acknowledged durability. These decisions
require a separate native ABI and ownership review. This branch does
not change them.

The bounded portable improvement is same-parent root-level rename of
an existing regular file within or across two global directory leaf
pages on a multi-page root/index. Only the rename operation enters this
new branch; the previous single-leaf/single-index path remains intact.
Root modification is authorized before reading the namespace. A bounded
scan of all root directory leaves establishes each leaf owner, the
complete logical name order, exact file identity, and destination
absence. The destination is the first page containing a name greater
than the new name, or the last occupied page if the name sorts after
all existing entries. A capacity refusal is returned before any writes;
this operation does not redistribute other entries or grow the root.

Both complete retained inventories and caller pins determine the free
extent. Same-page rename stages one directory leaf and the root;
cross-page rename stages two leaves and the root, then publishes the
checkpoint with the existing two barriers. A vacated source may remain
a valid empty leaf. The root descriptor encoder preserves all unaffected
directory pages, all global index pages, and their logical order. The
file's identity, inode sector and data extents never move in this
operation. Root CRC and exact checkpoint pair are independently
revalidated before staging. Live owner descriptor names are rebound
only after confirmed durable publication; access/cursors never change.
Legacy one-page namespace creation/removal semantics and all nested
directory ownership gates remain unchanged.

The deterministic in-memory fixture uses three root leaves in logically
ordered but physically nonmonotone extents (16, 4, 15), two index pages,
four file records, two retained generations, owner/group permission
checks, and existing exact directory/volume encoders. Tests exercise
same-leaf rename, cross-leaf movement to an earlier or later name,
leaving an empty source leaf, peer descriptors, no-op, denial,
collision, pinned/full space, bounded lookup failure, short stage and
RootFlush failure. A descriptor encoder test exercises relocation of
two pages in one extent, physical order of replacement arguments,
preservation of the index, and extent/location/capacity refusal.

The exact source passed under pinned WSL Rust with one Cargo job:
- `cargo test --locked --offline -p bnix-rootfs multipage_root_rename` (4/4, exit 0).
- `cargo test --locked --offline -p bnix-rootfs relocate_two_directory_pages` (1/1, exit 0).
- `cargo test --locked --offline -p bnix-rootfs --quiet` (166/166, exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` (exit 0).
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` (exit 0).
- `cargo fmt --all` (exit 0).

The successful same-leaf operation uses three sector writes and two
FLUSHes; cross-leaf cases use four sector writes and two FLUSHes. All
select generation 9 and retain generation 8. The full destination-leaf
case preserves every byte, checkpoint, handle name and healthy status,
then a smaller rename succeeds. Budget failure issues no writes, a
short first stage records the exact LBA/count and the failed RootFlush
records three completed writes and one failed barrier. Both uncertain
cases retain the old checkpoint and recover it. All original portable
one-page tests pass. Actual logs are
`target/bnix/multipage-root-rename-host/{focused,relocation,full,host-clippy,free-clippy}.log`.
No native device, driver, ABI, kernel, QEMU or runner changes have been made. General root/child
rebalancing, multi-page creation/removal, 32 MiB ordinary user writes,
general writable device authority, and native interruption evidence
remain separate work.
