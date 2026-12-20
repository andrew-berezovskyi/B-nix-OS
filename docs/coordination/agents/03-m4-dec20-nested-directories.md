# M4 bounded nested empty-directory creation and removal

Base: 6132424. Branch: `codex/m4-dec20-nested-directories`.

The additive portable mounted-owner APIs are `WritableMount::create_dir_in(id, NestedCreation { parent, name, mode }, pinned, LookupScratch, namespace_edit::Scratch, inventory_budget)` and `remove_dir_in(id, NestedRemoval { parent, name }, pinned, LookupScratch, namespace_edit::Scratch, inventory_budget)`. They reuse the canonical exact child-parent authorization and shared one-page COW namespace machinery. The admitted target parent remains an existing canonical child with zero or one leaf; all ancestor search checks and final parent search/write permission apply before reading its leaf. The owner derives a fresh monotonic generation-bound identity from the admitted checkpoint and registered credentials, and both retained inventories and live descriptor checks reject identity reuse.

Mkdir encodes a real zero-leaf child directory with stable parent inode ID, requested ordinary mode and registered owner credentials. It inserts a directory entry into the sorted replacement parent leaf, relocates the parent descriptor at the same stable ID in the global index, adds the new child index entry and publishes the replacement root under the existing two-barrier protocol. It reserves five metadata blocks and completes six writes. The original ancestor leaves and predecessor trees stay physically intact.

Rmdir resolves the directory's identity and type internally. The existing bounded empty-child validator checks the exact parent/inode binding and verifies actual absence of contents, including encoded leaves. A live target or descendant handle blocks removal; a nonempty child refuses even when all handles are closed. If other parent entries remain, removal allocates four new metadata blocks and completes five writes. Removing the last parent entry keeps its stable identity with a zero-leaf descriptor, using three metadata blocks and four writes. Parent authority suffices even if the empty child's own search mode is zero. Both predecessor inventories and external reservations remain protected. All mutations update the mounted checkpoint only on confirmed durable publication, and uncertain transport results require recovery.

Regular file create/unlink/rename operations and existing shallow operations retain their previously verified publication sequences. This work is confined to the portable one-page root/index format with caller-bounded traversal/inventory buffers and a zero/single-leaf target parent. Directory rename, cross-parent directory moves, general multi-page namespace updates and native device-profile expansion are separate.

## Actual verification

Five new targeted tests passed:

- Existing nonempty nested parent mkdir uses sectors 15 leaf, 16 relocated parent descriptor, 17 generated empty child descriptor, 18 rewritten index, 19 root and inactive checkpoint0 (generation9, six writes/two FLUSH). Physical predecessor sectors 1..14 remain exact. Reopen confirms the actual directory kind/identity, parent, UID/GID, mode and zero leaves. Subsequent empty-child rmdir uses sectors 20 leaf, 21 parent, 22 index, 23 root and inactive checkpoint1 (generation10, five writes/two FLUSH). Retained physical sectors 2..19 and active slot0 remain exact; original report bytes survive fresh remount.
- Last-entry rmdir retains the original empty notes parent with zero leaves and four writes/two FLUSH even when the removed empty child's own mode denies traversal. Fresh mount observes removal and permits a new regular file under the preserved parent.
- A real nested descendant open by another process returns Busy. Once closed, the actual nonempty child still refuses. Denied group access wins before the busy check. After unlinking the contents, empty removal succeeds.
- Parent denial, regular-file-versus-directory type, invalid permission bits, duplicate and missing names, and fully pinned free space cause zero writes and preserve the healthy mount and whole image.
- A short mkdir child descriptor stage and an uncertain rmdir root FLUSH preserve the cached old checkpoint, old retained bytes and exact failure evidence and require fresh recovery before retry.

Pinned checks: `cargo test --locked --offline -p bnix-rootfs nested_directory -- --nocapture` exit 0 (5/5), full `cargo test --locked --offline -p bnix-rootfs` exit 0 (152/152), strict host and freestanding `cargo clippy --locked --offline -p bnix-rootfs` checks both exit 0. Logs: isolated ignored `target/bnix/native-root-service/nested-directory-focused.log` and `nested-directory-full.log`.

No changes to native device authorization, kernel adapter, shell, ABI, CI or runner; no QEMU run was performed. Native verification needs an explicitly reviewed fixture or a further bounded scope that permits the extra child directory. Existing tag3d authorization deliberately fixes its three-directory topology, so the portable owner alone does not broaden it.
