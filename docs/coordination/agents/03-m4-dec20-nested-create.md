# M4 bounded nested empty regular-file creation handoff

Base: d41ad7e (portable nested write and controlled native fixture source). Branch: `codex/m4-dec20-nested-create`.

The new additive portable `WritableMount::create_file_in(id, NestedCreation { parent, name, mode }, pinned, LookupScratch, namespace_edit::Scratch, inventory_budget)` creates an empty regular file under an existing canonical non-root child directory. It reuses the current exact checkpoint and registered credentials. Parent traversal shares the existing Reader path resolver, bounded depth and index/directory budgets and alias checks. It requires search permission at every ancestor and search plus write permission on the target parent before reading its leaf. An internal parent grant binds full checkpoint, geometry, credentials, parent inode metadata, physical descriptor location, parent identity and empty/single-leaf shape. The publisher revalidates that grant.

The existing generation-derived high-bit inode policy rejects candidate reuse in both complete retained inventories and every registered live handle. An inconsistent live path is refused as stale. The owner preserves external extent pins, checks name and mode, checks duplicate absence and allocation before staging, and verifies the exact recoverable checkpoint pair immediately before writes. A one-sector parent directory and one-page global index permit relocation under the same stable parent inode without altering ancestor directory leaves. The new COW plan reserves five contiguous free sectors: new parent leaf, same-ID relocated parent descriptor, new empty file inode, rewritten ordered index, and root descriptor. Stage order is inode, leaf, parent descriptor, index, followed by the existing root write, FLUSH, inactive checkpoint write, FLUSH. The current checkpoint advances only on acknowledged commit; ambiguous stage or publication results poison the owner.

Root-only shallow namespace and nested regular file read/write APIs retain their behavior. This is limited to an existing child parent with zero or one directory leaf and the existing single-root-leaf, one-page-global-index format. The resulting complete path fits the existing 128-byte handle bound and at most eight components. Nested mkdir/remove/rename, directory subtree moves, multi-page mutable indexes, and native integration remain distinct tasks.

## Actual evidence

Seven targeted portable tests passed:

- Creation in a nonempty two-level parent, exact allocation and recovered generation: initial roots 2 and 3, leaf 4 and index 5; first new leaf 15, relocated parent 16, generated file inode 17, index 18, root 19, checkpoint slot 0 generation 9. Both old trees, shared ancestor leaves and old checkpoint slot 1 remain byte-identical; the old report handle keeps its cursor, new empty file initially and after remount has correct permissions/ownership and stable ID; sibling data remains exact.
- Creation in an existing empty child supplies its first leaf, maintains the parent's inode, then removes neither the child nor other data when rmdir refuses the nonempty directory. Fresh mount reads the new file at EOF.
- Group search/modify denial, duplicate, invalid mode and canonical path, non-directory parent, and full pinned allocation leave the entire image unchanged and allow a valid retry. Instrumented resolver tests prove final parent leaf/data were not read on failed modification permission or budget.
- A reachable imported inode colliding with the generated ID refuses; a stale exact parent metadata grant and inconsistent live path refuse before writes.
- A short stage write has exact LBA/count diagnostics, preserves the previous published checkpoint and requires recovery; a root FLUSH failure after five writes similarly requires recovery, preserves both old trees, and allows a new attempt only after fresh mount.

Pinned checks:

- `cargo test --locked --offline -p bnix-rootfs nested_create -- --nocapture` exit 0, 7/7.
- `cargo test --locked --offline -p bnix-rootfs` exit 0, 135/135.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` exit 0.
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` exit 0.

Logs: isolated ignored `target/bnix/native-root-service/nested-create-focused.log` and `nested-create-full.log`. No native device, kernel syscall, ABI, runner, CI, or profile change or QEMU run was performed.
