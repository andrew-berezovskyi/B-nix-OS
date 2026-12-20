# M4 bounded nested regular-file unlink handoff

Base: ed7e6b6. Branch: `codex/m4-dec20-nested-unlink`.

The new additive portable `WritableMount::remove_file_in(id, NestedRemoval { parent, name }, pinned, LookupScratch, namespace_edit::Scratch, inventory_budget)` unlinks an existing regular file within an authorized canonical child directory. It shares the previous nested-create path authorization, exact parent grant, current and peer checkpoint validation, both complete inventories, existing external pins and COW child-descriptor relocation. Target inode identity comes from the current parent leaf after permission checks. The file's data access rights are irrelevant to authorized parent modification. A directory target, missing entry, denied parent, exhausted allocation, or live handle refuses before writing. Every registered process's descriptor is checked, and mismatched live path/inode identities poison the owner as stale.

The one-page format uses stable inode IDs in ancestor leaves. If entries remain, unlink reserves four new metadata blocks: replacement leaf, relocated same-ID parent descriptor, global index with the removed entry filtered out, root descriptor. If the removed entry was the last, the parent remains an existing zero-leaf directory and only three new metadata blocks are required. The original parent data, old directory metadata, removed inode/data and both checkpoint trees stay protected through publication. Existing nested creation retains the original five-block allocation and exact write order.

The existing two-barrier publication writes the new root and inactive checkpoint last. The owner advances only for a matching confirmed next generation. Short or uncertain stage and publication failures preserve the cached older checkpoint and refuse retry until recovery.

## Actual portable evidence

Five focused tests passed:

- Remaining-entry removal after nested creation: two process owners hold the original report and each blocks removal until its handle is closed. Group denial wins before the busy check. A live unrelated created-file handle remains usable. The original gen9 root19 (slot0) and previous gen8 root3 remain byte-preserved. Allocated relative LBAs 20 (replacement leaf), 21 (notes descriptor), 22 (index), 23 (root), then slot1 gen10, five writes and two FLUSHes. The retained fresh file remains visible and report is absent after remount.
- Last-entry removal from the original nested tree, with the report's file permissions set to zero: parent permission permits unlink without data access. Newly allocated LBAs 15 (zero-leaf notes descriptor), 16 (filtered index), 17 (root), then checkpoint slot0 gen9. Four writes and two FLUSHes. Old bytes sectors 1..14 remain identical, sibling guard payload survives, parent ID remains present and accepts a subsequent create with a fresh inode.
- Type, missing, canonical path and denied permission refusals and fully pinned free space cause zero writes or FLUSHes and preserve healthy mount retry.
- An inconsistent live path and inode identity refuses before writing and requires recovery.
- Root FLUSH failure and short parent-stage write have exact phase/LBA evidence, preserve previous published checkpoint and old tree bytes, and prevent reuse until a fresh mount.

All 140 RootFS tests passed, including the seven existing nested-create regressions. Strict pinned host and freestanding Clippy passed after correcting a test-only count expression. Focused command `cargo test --locked --offline -p bnix-rootfs nested_unlink -- --nocapture` passed 5/5. Full `cargo test --locked --offline -p bnix-rootfs` exit 0. `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` and `--target x86_64-unknown-none -- -D warnings` both exit 0. Logs: ignored `target/bnix/native-root-service/nested-unlink-focused.log` and `nested-unlink-full.log`.

## Native prerequisites

No native driver, ABI, shell, shared runner, media or QEMU work was performed. An eventual controlled last-entry native fixture can reuse the expected original tag-separated gen12/root3 tree, with new checkpoint gen13 slot0 root17, peer gen12/root3 and three directories/one retained sibling file/five file bytes. Its exact mutation order is partition-relative sectors 15,16,17, first FLUSH, checkpoint0, final FLUSH. A remaining-entry native fixture starting at the prior nested-create publication would use 20,21,22,23, first FLUSH, checkpoint1, final FLUSH with gen14/root23 and retained generation13/root19. Both require independently encoded whole-image oracles and explicit profile approval. Nested directory removal and rename remain separate.
