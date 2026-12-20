# M4 fixed-range native fixture authority checkpoint

Base: `a7304db2c4d8f6b2ccaa24ee2c20b2a3649cd9df`.

This checkpoint adds the separate tag `0x40` **read-only reopen** enrollment `q35-rootfs-nested-fixed-range-reopen-v1` and the exact internal stage-byte policy that will be used by the future writable profile. There is no writable profile selection for tag `0x40` in this revision. Existing Q35 late-exclusive endpoint ownership, matched GPT, exact partition (64–2047 inclusive on a 4096-sector fixture), read-only feature negotiation, verified device release, and former fixture scopes remain in force.

The initial fixture has generation 7 root 2 in slot 0 and generation 12 root 3 in slot 1. The final selected slot 0 must have generation 13 root 18, with peer generation 12 root 3. The initial physical sectors 2–14 and the retained checkpoint slot are compared exactly. Both complete inventories are validated, and the admitted summary is three directories, two regular files and 605 bytes. The fixture's original credentials and namespace remain unchanged.

The internal exact publication policy specifies `[15, 16, 17, 18]`, `FLUSH`, checkpoint slot 0, `FLUSH`, for five writes and two barriers. The only changed data sector contains `RANGE` at bytes 75–79. The replacement report inode retains the original second data sector (relative LBA 12), preserving the original logical size of 600. A prospective generation-13 scan compares all original and staged data/metadata before admitting checkpoint publication. The legacy single-publication nested profiles retain their original five stage writes, order and total six writes.

Independent host oracle hashes (not produced by a VM in this checkpoint):

- Initial image SHA-256 `b264ab35f770510066550c6885221cb4d5a691667e5f869f4093ec2bd36410f5`.
- Final image SHA-256 `c697091c0679cd54513845d27c52c0ad10f870c68f328966f3388b383d9a55cd`.
- Final 600-byte report SHA-256 `053a22a35f536dfe6bb847866cb0a5fb216eecf899f294b7d1403d880aa1ffaa`.
- Final whole-image differences occupy only absolute LBAs 64, 79, 80, 81 and 82. The selected root CRC is `efe95309`.

## Verification

The following ran with the pinned WSL toolchain, `CARGO_BUILD_JOBS=1` and `CARGO_INCREMENTAL=0`. Every command exited 0.

- `cargo fmt --all`
- `cargo test --locked --offline -p xtask nested_service` — four tests passed, including fixed-range oracle and three existing independent exact image oracles.
- `BNIX_STORAGE_SERVICE_PROFILE=q35-rootfs-nested-fixed-range-reopen-v1 cargo clippy --locked --offline --release -p bnix-kernel --target x86_64-unknown-none --features storage-service -- -D warnings`
- `BNIX_STORAGE_WRITE_SERVICE_PROFILE=q35-rootfs-nested-v1 cargo clippy --locked --offline --release -p bnix-kernel --target x86_64-unknown-none --features storage-write-service -- -D warnings`
- `git diff --check`

Logs: `target/bnix/native-fixed-range-guard-host/{oracle,ro-clippy,legacy-rw-clippy}.log` in the specialist worktree. No VM ran for this source checkpoint. Neither the read-only native reopen verdict nor native fixed-range publication is accepted yet.

## Next steps

1. Coordinate ownership of the native mounted writer and shared runner after the current release lifecycle tests.
2. Wire a separate writable profile and exact canonical report path / five-byte fixed-range `WriteMode`, using the existing owner-bound mounted range writer. Refuse other mutation requests before staging and retain all previously approved profile semantics.
3. Register the actual normal Ring 3 workload and independent full-media oracle for the same disposable regular-file image, then perform writable commit and fresh read-only reopen under the serialized QEMU test window.
4. Check the exact generation 13/root 18, write/FLUSH order, unchanged suffix data and complete image, retirement and device teardown. Preserve the first failing result, if any. Keep physical-disk and default device admission unchanged.

## Complete native profile source checkpoint

The specialist branch also merges QA's native logical-release evidence `6092934` and EIO private command source `d33ad934`, and Kernel's verified frozen-frame checkpoint `d24b537`. The two private fixed-range commands remain unavailable in the regular shell.

The final source now enrolls writable `q35-rootfs-nested-fixed-range-v1` separately from the read-only reopen. `WriteMode::NestedFixedRange` admits writable opens only for the canonical relative path `docs/notes/report`. The operation requires generation 12, owner-bound cursor 75 and exact captured bytes `RANGE`. The existing mounted range publisher rechecks descriptor access and the complete current checkpoint, canonical path and inode before I/O. Wrong operations, input, offsets and subsequent publication requests return unsupported before staging. The workload verifies both descriptors' cursors/readback, ordinary access refusal, immutable suffix and sibling, and rejects all namespace mutation.

Run `cargo xtask test --suite storage-nested-fixed-range-service` for the two CPU profiles, each requiring the writable publication, fresh read-only reopen and pre-queue writable-transport refusal on a separate immutable copy. The runner checks the existing owner retirement and logical-volume release ordering, exact checkpoint CRC, device teardown, full-image oracle and independent initial/final hashes. The expected writable owner evidence is three persistent opens, 22 read bytes, five written bytes and no retained descriptors. The expected read-only owner evidence is three persistent opens, 1205 read bytes and no retained descriptors. The stock `storage-lifecycle` suite also requires both new commands and the QA EIO command to be absent.

The complete source passed these checks in the same WSL pinned environment (`CARGO_BUILD_JOBS=1`, `CARGO_INCREMENTAL=0`), all exit 0:

- `cargo fmt --all`
- `cargo test --locked --offline -p xtask nested_service` — 4/4, including prior scope byte-oracle tests.
- `cargo clippy --locked --offline -p xtask --all-targets -- -D warnings`
- `cargo clippy --locked --offline --release -p bnix-shell --target x86_64-unknown-none --features storage-probe -- -D warnings`
- `BNIX_STORAGE_SERVICE_PROFILE=q35-rootfs-nested-fixed-range-reopen-v1 cargo clippy --locked --offline --release -p bnix-kernel --target x86_64-unknown-none --features storage-service -- -D warnings`
- `BNIX_STORAGE_WRITE_SERVICE_PROFILE=q35-rootfs-nested-fixed-range-v1 cargo clippy --locked --offline --release -p bnix-kernel --target x86_64-unknown-none --features storage-write-service -- -D warnings`
- `BNIX_STORAGE_WRITE_SERVICE_PROFILE=q35-rootfs-nested-v1 cargo clippy --locked --offline --release -p bnix-kernel --target x86_64-unknown-none --features storage-write-service -- -D warnings`
- `git diff --check`

Logs: `target/bnix/native-fixed-range-guard-host/final-*.log`. Actual native QEMU validation remains pending the exclusive VM window. Keep the branch isolated until the actual six guests and stock refusal regression pass.
