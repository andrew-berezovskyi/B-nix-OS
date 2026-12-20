# M4 bounded same-parent nested file rename handoff

Base: dd4a810. Branch: `codex/m4-dec20-nested-rename`.

Additive portable API `WritableMount::rename_file_in(id, NestedRename { descriptor, name }, pinned, LookupScratch, namespace_edit::Scratch, inventory_budget)` renames the existing regular file already bound to the supplied descriptor. The caller supplies only the destination basename; the exact source path and file identity come from the owned descriptor. The existing canonical child-parent grant verifies registered credentials, ancestor search and final parent search/write rights, complete checkpoint identity and child descriptor geometry. Rename accepts a read-only descriptor and does not widen data permissions. Cross-directory names and directory renames are outside this operation.

The same-parent COW editor resolves the existing source identity and type, refuses an occupied destination, checks all live handle source/destination identities, validates both complete predecessor inventories, protects caller pins and reserves four replacement metadata blocks. A rename retains the file inode and data, writes only the sorted replacement leaf, same-inode relocated parent descriptor, global index updating the parent descriptor location, and root descriptor. Existing ancestor leaves and other metadata remain unchanged. The existing ordered checkpoint publisher writes the new root and inactive checkpoint with two actual device FLUSH acknowledgements.

The mount changes every exact matching live source path only after confirmed durable publication, using the validated bounded destination length. Descriptor inode, access and cursor never change. A validated same-name rename returns Unchanged with no writes or FLUSH; duplicate, denial and full disk are retryable. A stale source identity or inconsistent live destination is refused and poisons the owner. A short staged write or failed publication freezes the owner with old descriptor names and cursor state until fresh recovery. The existing nested-create and nested-unlink write sequences and APIs remain intact.

## Actual tests

Five focused nested-rename tests passed:

- Two separate registered process owners hold read-only and write-only descriptors to the same nested report. Same-name no-op performs zero writes. Same-parent rename publishes root18, slot0 generation9, using replacement leaf15, parent descriptor16, index17 and five writes/two FLUSHes. The existing parent and file inode identities persist. Both retained physical trees and file data sectors 1..14 remain byte-identical. The live handles rebind to docs/notes/renamed with independent cursor positions and unchanged access. Fresh recovery sees the old name absent and reads the entire original report through the new name.
- A group user who can search/read but cannot modify the parent is denied. Duplicate destination, malformed/cross-parent names, too-long destination, shallow source and completely pinned space refuse before writes. Routine no-op remains retryable.
- Wrong source inode and unexpected live destination path refuse without writes and poison the stale mount.
- Root FLUSH failure after four attempted metadata writes keeps both source paths, access and cursor positions unchanged and preserves the old selected generation; reopening permits a clean retry.
- Short leaf staging returns its exact LBA15/511-byte evidence, retains both old trees and never rebinds the live handle.

Actual pinned checks: focused `cargo test --locked --offline -p bnix-rootfs nested_rename -- --nocapture` exit 0 (5/5), full `cargo test --locked --offline -p bnix-rootfs` exit 0 (146/146), strict host and x86_64-unknown-none Clippy both exit 0. Logs: isolated ignored `target/bnix/native-root-service/nested-rename-focused.log` and `nested-rename-full.log`.

No native driver, kernel adapter, ABI, shell, CI or shared runner was changed in this branch; no QEMU run. Same-parent nested regular-file rename is verified only at the portable gate. Cross-directory or directory rename requires additional parent/subtree mutation and handle-rebinding policy and remains a separate task.
