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

## Exact ordinary QEMU evidence

Tested source: `e2fd20bc10ad6e33c2ede9ff44506b1bc7fea045` (no source changes between the first guest and the last). In WSL with the pinned toolchain, `CARGO_BUILD_JOBS=1`, `CARGO_INCREMENTAL=0`, `CARGO_NET_OFFLINE=true` and `BNIX_STORAGE_QEMU_TRACE=1`:

- `cargo xtask test --suite storage-nested-fixed-range-service` exited 0. All six guests passed on the first run.
- `cargo xtask test --suite storage-lifecycle` exited 0. Both mounted retirement guests and both stock-shell private command refusal guests passed. The stock shell emitted exactly 33 unknown-command verdicts on each CPU, including the new fixed-range commands and the QA EIO command, with no private success marker.

| Profile | qemu64 | max |
| --- | --- | --- |
| Fixed-range commit, full final image | 11.62 s | 10.98 s |
| Fresh immutable reopen, full final image | 11.48 s | 10.06 s |
| Read-only device refusal, original image | 9.91 s | 9.70 s |
| Mounted lifecycle and whole immutable image | 10.92 s | 10.04 s |
| Stock private-command refusal | 6.99 s | 6.69 s |

Both commit traces independently showed 443 completed data reads, five single-sector writes in absolute order 79, 80, 81, 82, 64, and exactly two status-only completions consistent with the reported FLUSH barriers, one before and one after write 64. Each write/status-only used length was one, all request statuses were zero. Each reopened guest performed 186 data reads and no write or status-only completion. The pre-queue read-only-device refusal generated zero block completions. Trace classification is observational; the guest's exact admitted order and final durable whole image provide the authoritative fixture checks.

Both commit and reopen guests emitted `BNIX_STORAGE_VOLUME_RELEASE generation=13 root_lba=18 root_crc=efe95309 recovery_required=0 owners=0 descriptors=0` before the exact owner retirement and device teardown marker. Both writable owners returned three persistent opens, 22 read bytes, five written bytes, no live descriptors; both read-only owners returned three persistent opens, 1205 read bytes, no live descriptors. The refused device reported BME and queue inactive and complete teardown.

Retained 2 MiB regular-file media were independently hashed after all guests. The committed files are `disk-394-1797800165464559165/write-probe.raw` and `disk-394-1797800197915284824/write-probe.raw`, both final SHA-256 `c697091c0679cd54513845d27c52c0ad10f870c68f328966f3388b383d9a55cd`; the two refusal files `disk-394-1797800187930258933/write-probe.raw` and `disk-394-1797800218184058608/write-probe.raw` retained initial SHA-256 `b264ab35f770510066550c6885221cb4d5a691667e5f869f4093ec2bd36410f5`.

Evidence in this specialist worktree:

- `target/bnix/native-fixed-range-guard-host/qemu-fixed-range-initial.log` and `qemu-lifecycle.log`.
- `target/bnix/storage-native-nested-fixed-range/` contains all six serial logs, verdicts, QEMU traces, fresh OVMF variable files and all four raw images.
- `target/bnix/storage-lifecycle/` and `target/bnix/normal/` contain the four lifecycle/stock serial and verdict logs.
- Private commit ISO SHA-256 `693ecb2981c9dd8ed99b71a9285ce6b0a789eeb49ddb09cdca386829e5aeb7c5`, private reopen ISO `6728207a1b3fddf17c481f5397837ff3519985b35ccda0f9ca0569485aa992d2`.

The exact controlled ordinary fixed-range fixture is now verified. It remains a single targeted 600-byte file operation within a dedicated explicit synthetic scope. General device authorization, normal 32 MiB native range writes, multipage mutable namespace admission and full M4 acceptance remain open. No QEMU source or timing policy was changed during the verification.
