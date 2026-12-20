# M4 ordinary nested directory fixture (tag 0x3e)

The isolated branch `codex/m4-dec20-native-nested-dir` combines the exact
portable nested directory checkpoint `e6c3125` with the ordinary-service
integration `218f4ea`. The new profile is restricted to the existing
exclusive synthetic Q35 late endpoint contract and disposable 4,096-sector,
512-byte images. GPT partition 64..=2047 and the volume use the distinct
0x3e GUID family. The previous 0x3d regular-file scope is unchanged.

Only directory creation and removal of the canonical relative path
`docs/notes/folder` are admitted through the native adapter, with mode 0750
and initial generation 12 for mkdir, then generation 13 for rmdir. All
writable file opens, file writes, rename, regular-file creation and unlink,
other parent paths, and repeated mutations are refused before backend writes.
The existing syscall numbers and flags are unchanged.

The initial checkpoint pair is slot 1/gen12/root3 and slot 0/gen7/root2.
The first publication uses relative sectors 17,15,16,18,19, FLUSH,
checkpoint 0, FLUSH. It creates a zero-leaf directory inode
0x800000000000000d (UID 1001, GID 2002, parent inode 3) in the notes leaf,
while retaining the original inode and data for report and sibling.
Generation 13/root19 contains four directories. The second publication
uses relative sectors 20,21,22,23, FLUSH, checkpoint 1, FLUSH and retains
the prior physical tree. The final generation is 14/root23/slot1, with
peer generation 13/root19 and three directories, two files and 605 bytes.
The exact phase/sector bytes are checked before DMA, independently of the
dual retained-inventory publication guard. Both physically retained trees
and the original fixture bytes are checked during recovery. The previous
profile's directory-count and immutable ancestor checks remain intact.

Separate workload `cargo xtask test --suite storage-native-nested-dir-service`
uses qemu64/max, an ordinary writable commit, a fresh readonly reopen of
the same file, and a readonly refusal with unchanged media. The expected
whole-image digests were independently constructed by QA:

- Initial: 45976babc60f96f132eac8d8bf04575c3c456c101d798daf3a2ef1446e9f998c
- After mkdir: 50e7d9620d977051bc8e83665425c2db7fce3a20d66f4aac97ee456812af7c31
- After rmdir: 3641d1a855f243827393a5a20982172ae5ab035f34b7161535d03c4d8fdf51fd

The portable RootFS host suite passed all 152 tests after the branch merge.
The first focused xtask compile detected a stock-refusal input array length
mismatch (30 versus 32); corrected before follow-up testing. The corrected exact source checkpoint `799cd33eeb9b736ebe4e088b0d96c7cf35251b20` passed:
- `cargo fmt --all -- --check` (exit 0).
- `cargo test --locked -p xtask directory_oracle_matches_independent_exact_image_hashes` (1/1, all three image hashes, exit 0).
- `cargo clippy --locked -p xtask --all-targets -- -D warnings` (exit 0).
- `cargo clippy --locked --release -p bnix-shell --target x86_64-unknown-none --features storage-probe -- -D warnings` (exit 0).
- `BNIX_STORAGE_WRITE_SERVICE_PROFILE=q35-rootfs-native-nested-dir-v1 cargo clippy --locked --release -p bnix-kernel --target x86_64-unknown-none --features storage-write-service -- -D warnings` (exit 0).
- `BNIX_STORAGE_SERVICE_PROFILE=q35-rootfs-native-nested-dir-reopen-v1 cargo clippy --locked --release -p bnix-kernel --target x86_64-unknown-none --features storage-service -- -D warnings` (exit 0).
- `bash tools/qa/check-lock.sh --ref HEAD` (exit 0 in Git for Windows Bash; WSL Git could not resolve the Windows linked-worktree metadata path).

Actual QEMU results remain pending. Do not
claim native acceptance until the lead completes the actual guest run and
exact image comparisons. Physical disks, ordinary arbitrary device binding,
multi-page directories and general nested directory authority remain outside
this controlled profile.
