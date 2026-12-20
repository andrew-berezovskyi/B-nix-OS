# M4 portable multipage root regular-file unlink

Base `8ca2c1159b8558aa286348f1dd6c475ae10ea2be` retains the verified ordinary fixed-range fixture evidence. This branch advances only the portable RootFS owner and existing v1 namespace format.

The existing root `namespace_edit::apply_guarded` now dispatches regular-file unlink to a bounded multipage path when either root directory or global index is larger than one page. Existing single-page operations and other namespace edits retain their established path. The mounted `remove_name` and exact-ID APIs retain their original authority: the existing full checkpoint, registered credentials, root write/search permission and canonical basename are checked first. The directory lookup checks every logical page and global name order; the target must be a regular file and an optional trusted supplied identity must agree. The existing guard rejects live dependent descriptors across registered owners, without asking for file-content access. The bounded index lookup verifies globally ordered inode records and the exact page containing the selected identity.

Before staging, the operation independently scans the complete current and previous inventories with the same bounded caller scratch. It reserves three consecutive free sectors outside both retained inventories and every supplied pin. The existing root encoder now supports relocating one directory leaf and one index page together, preserving other logical extents and checking root descriptor capacity, media bounds and aliases. Empty replacement pages carry valid v1 zero-record contents and remain in their original logical positions. The existing whole-file index relocation reuses the same page split without changing its result. The operation retains all former reachable inode/data sectors until the predecessor is no longer retained and the normal allocator independently permits reuse.

The operation validates the complete recovered checkpoint pair immediately before the first write, stages the new leaf and index, and uses the existing root/checkpoint two-barrier publisher. A successful publication has four sector writes including the root and inactive checkpoint slot, and two FLUSH calls. A short transfer or unacknowledged publication leaves the old selected checkpoint in the owner, enters the existing recovery-required state, forbids subsequent mutation and permits logical handle retirement. The operation assumes the same exclusive stable block-device borrow as the existing COW namespace code. It introduces no on-disk format change and no new native device, mount, runner or syscall scope.

## Verification

Pinned WSL toolchain, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=1`, `CARGO_NET_OFFLINE=true`. All listed commands exited 0 in the final source state.

- `cargo fmt --all`
- `cargo test --locked --offline -p bnix-rootfs multipage_root_unlink` — six focused tests passed.
- `cargo test --locked --offline -p bnix-rootfs` — 183 tests passed; existing one-page operations, multipage rename/write, retained recovery, logical release and 32 MiB host tests passed.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`
- `cargo clippy --locked --offline --release -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`
- `git diff --check`

The first five focused tests and 182-test full suite also passed before the extra peer-only retention case. Logs reside in `target/bnix/multipage-root-unlink-host/` (`focused-initial.log`, `full.log`, `host-clippy.log`, `target-clippy.log`, plus `focused-final.log`, `full-final.log`, `host-clippy-final.log`, `target-clippy-final.log`).

Actual in-memory mounted cases:

- With live descriptors, group parent permission denial precedes Busy and a second owner cannot remove a held report. Missing and full-pinned refusals leave the complete image and both write/FLUSH counters unchanged. After closing the dependent descriptor, publication advances generation 8 to 9 in slot 0, root 14, and changes only sectors 0, 12, 13, 14. The unrelated live descriptor retains its rights and position. The old report inode and all 600 data bytes remain in the predecessor; a fresh owner observes absence and reads all unaffected names.
- A distinct generation-seven predecessor owns sectors 12–14 and data 20. The selected generation-eight report has no file access bits. Parent-authorized removal succeeds and uses sectors 21–23 plus checkpoint slot 0, preserving every other byte and excluding all earlier-generation ownership from staging.
- Removing the only entry in the selected leaf and index produces two valid empty records in logical order. The fresh mount finds the other 600-byte report unchanged and the removed name absent.
- A directory target and an inconsistent exact inode identity refuse without any writes. The stale identity requires recovery under the existing owner policy.
- Exhausted lookup budget performs zero writes; a root-FLUSH error performs three stage writes and one attempted FLUSH, with both old checkpoint sectors preserved. In each case, recovery selects the previous admitted generation.
- A short initial stage write stops after one write, no FLUSH and no checkpoint mutation. Retiring the owner and attempting another operation causes no backend reads.

No QEMU ran. Multi-page root regular-file unlink is host-verified only. Root-level multipage creation, broader directory operations, metadata page compaction/splitting, and general native mutable mount/device admission remain separate prerequisites. Keep this branch separate until independently reviewed and integrated by the lead.
