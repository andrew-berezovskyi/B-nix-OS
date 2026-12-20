# M4 controlled native RootFS service handoff

Base: `60c9ed697f3a0afc2dc12f389ae51a096709fa75`. Specialist branch: `codex/m4-dec20-native-root-service`. Integrated kernel, user shell and VM runner changes remain lead-owned.

## Verified source checkpoints

- `f2d49b796ce5e17a423274964005389da435655a`: additive bounded `WritableMount::write_streaming`, checked slice source, shared exact checkpoint and descriptor validation, cursor updates only on confirmed publication. Existing write and namespace APIs retained. Ambiguous streaming errors poison the owner.
- `fd6e2b1084f7965d26fbe629ad0f27d2dba7c90d`: independent bounded publication guard, with both retained inventories, staged-sector accounting, exact next checkpoint identity, prospective ownership equality, actual barrier acknowledgements and fresh exact recovery before turnover. Incorrect ordering, stale acknowledgements, protected sector writes and uncertainty permanently poison it.
- `097f5fdf42f1dcd7bc9ac8cdca895fd6298e8cf7`: explicit controlled native writable fixture and read-only reopen, keeping all existing single-publication profiles. Matched GPT copies, one 1984-sector partition at disk LBAs 64..=2047, exact GUID family with byte 0x3a, at least a valid generation-12 baseline, shallow root shape (one directory leaf and one index block, empty child directories), fixed root identity and owner. Both inventories validated on admission; complete prospective inventory before checkpoint writes. Exact transport writes and actual FLUSH calls through the existing exclusive VirtIO lease. The final checkpoint barrier is followed by real recovery. The final admission evidence includes complete root/peer identity, summaries and counters. No raw user API.
- `f07007d9ff8c22ac877631996d1e2587d4dac9fb`: real portable repeated-workload regression. Initial trees occupy logical sectors 2..7 and 8..13. Actual root LBAs and cumulative writes across eight publications: (17,5), (5,10), (9,15), (19,21), (5,24), (23,29), (26,33), (4,37). Generation 20 slot 1 selects root 4; retained generation 19 root 26. Reopen checks report600 and renamed514 (HELLO, 504 zero bytes, RANGE), missing removed names, and rejection of removal while a handle is open. The in-memory replay uses 40 sectors and tests allocator and filesystem owner behavior. Native media uses the larger exact profile.

## Actual verification

- Pinned WSL Rust, Cargo lock, offline, incremental disabled.
- `cargo test --locked --offline -p bnix-rootfs` exit 0, 124 tests passed. Focused replay rerun after the test-only descriptor cleanup, exit 0.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings` exit 0.
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings` exit 0.
- Kernel strict Clippy with target x86_64-unknown-none and separate features storage-write-service, storage-service, vm-test all exit 0.
- `bash tools/qa/check-lock.sh --ref HEAD` at f07007d exit 0.
- Logs retained in this worktree's ignored `target/bnix/native-root-service/` (stream-owner-full.log, publication-guard.log, guard-full.log, native-check.log, workload-replay.log, final-rootfs.log).

No independent native QEMU run was authorized for the specialist in this slice. Native integration and exact whole-image guest recovery remain to be verified by the lead. The profile is limited to the existing explicitly authorized sole-BSP Q35/TCG late endpoint lease on a freshly created regular-file virtual disk. It does not authorize cold attachment, arbitrary hardware, native general-purpose disk selection, or unlimited directory depth. Host-mode portable tests model software behavior, not physical power loss.

## Next integration actions

1. Merge these verified specialist commits into the lead candidate alongside the kernel file-operation scratch adaptation and independent guest runner/oracle.
2. Run the controlled native writable profile and fresh read-only reopen on the same disposable media. Require exact generation, root, count, payload and teardown evidence. Reject read-only media on the writable profile before queue activation or BME.
3. Compare the complete raw image with independent host encoding, verify earlier strict profiles and kernel regression suites, retain logs and repair any actual integration issue before acceptance.
