# M4 bounded nested regular-file mutation handoff

Base: ec1e52a. Branch: `codex/m4-dec20-nested-file-write`.

The existing read-only resolver handles multiple directory layers and a bounded global inode index. The writable owner previously required a bare root name, even though the COW file replacement only changes the file data/inode, global index and root checkpoint descriptor. The new additive APIs are:

- `WritableMount::open_path(id, path, access, LookupScratch)`, with the existing canonical path parser, eight-component traversal limit, cumulative block budgets, per-directory search checks and the owner's fixed 128-byte full-path handle storage.
- `WritableMount::write_streaming_path(id, descriptor, bytes, LookupScratch, file_write::StreamScratch, WriteOptions)`, which resolves the stored path again under registered credentials and the complete current checkpoint. It passes the exact validated file identity, location, metadata and checksum grant into the existing streaming publisher. The publisher checks this grant against the fresh checkpoint, geometry, index and inode before staging. Both complete retained inventories and all supplied external pins are reserved through the existing COW plan.

The existing bare-name open/write APIs and namespace operations retain their behavior. Nested file mutation uses the same durable generation and cursor transitions and the same uncertainty poison. The current mutation format remains limited to a single root directory leaf and one global index page. Child directory descriptors and directory leaves need no updates for a write to an existing file. This does not implement nested creation, removal or rename, multi-page index replacement, general native attachment, or new device authority.

## Actual evidence

Three focused tests pass on a bounded nested tree with two ancestor directories and an unrelated sibling file:

- An authorized write-only descriptor modifies the existing nested file across a sector boundary. A concurrent read descriptor preserves its independent cursor and sees the new bytes. Both predecessor trees, child records, directory leaves, original contents and sibling bytes remain physically unchanged. The new generation publishes with six exact writes and two FLUSHes, and the fresh mount reads the complete file. A zero-length write preserves state.
- Group user denial at the nested search boundary, malformed paths, exceeded traversal budget, read-only/write-only descriptor enforcement, and changed search permissions leave the image and counters unchanged. A failure during file publication preserves the cursor, retains the cached old generation and poisons further I/O.
- A grant for a different inode, a read-only grant, or a formerly correct grant with modified CRC-valid inode metadata refuses before any write or FLUSH.

Pinned local checks exit 0:

- `cargo test --locked --offline -p bnix-rootfs nested_streaming -- --nocapture` (3/3).
- `cargo test --locked --offline -p bnix-rootfs` (128/128).
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`.
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`.

Logs are in the isolated worktree's ignored `target/bnix/native-root-service/nested-write-focused.log` and `nested-write-full.log`. No QEMU run or shared ABI, kernel, runner, or native profile change was made.

## Next distinct gates

Nested namespace mutation needs an allocation plan for the changed target parent leaf and child directory descriptor, global index remapping of the changed child descriptor and new root descriptor, with all retained trees and live handle identities preserved. Renaming a directory additionally needs subtree handle/path rebinding or an explicit busy refusal. Larger mutable namespaces need checked multi-page index selection and COW page replacement, root extent reconciliation and expanded bounded scratch ownership. These remain separate from the tested nested regular-file path, and from native M4 acceptance.
