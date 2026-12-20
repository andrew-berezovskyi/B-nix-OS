# M4 portable selected directory-leaf growth

Base `f61e1158bb009d79d30648b2bb260b1e8df1c1fe` provides the verified selected full global-index-page growth case. This separate successor supports a selected full root directory leaf when its corresponding global index page can accept the new record. The single-page root mutation route, previous non-full and index-only growth operations and v1 on-disk format are unchanged. Simultaneous directory and index growth still returns typed `Directory::Full` within the present bounded scratch contract.

The directory codec now calculates the serialized record payload for the complete prospective sorted page. When the selected leaf needs growth, it chooses a boundary whose two nonempty payloads both fit, minimizing their absolute byte-size difference and using the earlier boundary on equal imbalance. Variable-length names are preserved byte-for-byte. If no such ordered boundary exists, creation refuses before any stage. Both replacement leaves use the existing v1 encoder. The initial complete logical lookup captures the required growth, and the exact selected leaf and index are checked again before their replacements are encoded. Whole current and predecessor inventories, parent permission, canonical name and inode uniqueness remain required.

The root descriptor's internal typed growth choice permits either directory growth or index growth. Each newly allocated extent is checked against both original metadata sets, the other replacement and the existing format's geometry, aliasing and extent-count capacity. The existing five-sector allocation excludes both retained inventories and all pins; the extra page is accounted for in the caller's traversal budget. Directory-only stage order is new inode, first directory leaf, second directory leaf, global index, root, FLUSH, inactive checkpoint, FLUSH. It therefore performs six writes and two acknowledged FLUSH operations on success. The prior index-only growth order is unchanged. The same exclusive borrowed stable device and existing checkpoint pair preflight and recovery/retirement policies remain in force.

## Verification

Pinned WSL toolchain, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=1`, `CARGO_NET_OFFLINE=true`. Final commands all exit 0:

- `cargo fmt --all`
- `cargo test --locked --offline -p bnix-rootfs multipage_root_create` — 20 focused tests passed.
- `cargo test --locked --offline -p bnix-rootfs directory_split_byte_balance` — equal-balance codec regression passed.
- `cargo test --locked --offline -p bnix-rootfs` — all 204 tests passed, including prior single-page namespace, exact index growth, retained recovery and 32 MiB host tests.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`
- `cargo clippy --locked --offline --release -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`
- `git diff --check`

The initial run passed 20/20 focused, 1/1 codec and 204/204 complete tests. Strict host lint then reported a `needless_range_loop` in the test-only initial byte comparison. Its original error remains in `target/bnix/multipage-directory-grow-host/host-clippy.log`; the comparison was expressed as an indexed iterator. The exact entire suite and both lints passed thereafter. Final logs are `focused-final.log`, `codec-final.log`, `full-final.log`, `host-clippy-final.log`, `target-clippy-final.log` under that directory.

The small variable-length fixture splits the five ordered records into 255- and 260-byte payloads in two v1 leaves (three and two records), publishes generation nine root 27 from sectors 26, 23, 24, 25, 27, FLUSH, slot 0, FLUSH, and reopens the new empty file. Every original sector outside the inactive checkpoint and five new sectors remains identical. The trusted lower-level v1 width case with ordered record sizes 240, 265 and 240 has no legal two-page boundary and refuses without a write. A fully occupied directory and index pair refuses, as do insufficient fifth free sector, extra traversal budget and complete root descriptor extent capacity. A short second leaf results in three write attempts and no barrier or checkpoint; an uncertain first barrier results in five stage writes and one attempted barrier, with the prior checkpoint recovered and ordinary retirement preserved. The earlier full-leaf rename refusal remains tested independently.

### Two actual mounted growth operations on the independent 1,015-file fixture

The prior independently encoded heap-backed 1,280-sector RootFS fixture has 1,015 empty regular files, 51 directory leaf pages and 35 full index pages. A real first mounted creation uses the earlier verified index split, publishing generation nine root 1109. The exact event order is writes 1108, 1105, 1106, 1107, 1109, FLUSH, slot 0, FLUSH.

A new mounted owner opens that durable generation and creates a 128-byte variable-length name. Only directory growth is required because the preceding index split left space. This actual second operation writes 1113, 1110, 1111, 1112, 1114, FLUSH, slot 1, FLUSH; generation ten root 1114 is selected. The 21 sorted original-plus-new leaf records split into seven records (252 encoded bytes) and fourteen records (266 bytes). Complete inventory selects 1,017 files with 1,109 owned sectors; retained generation nine still has 1,016 files and 1,107 owned sectors. The test independently compares all original reachable bytes and every unaffected first-publication sector, verifies exact directory and index page order, and reopens sampled earlier and new empty files through the public mounted owner with preserved EOF buffers and ordinary retirement.

No QEMU ran for this portable successor. The verified host workload demonstrates two sequential bounded namespace mutations beyond one thousand files. Simultaneous full directory/index growth, page-tree growth beyond one selected page per type, broader mutable native admission and native large-inventory acceptance remain pending. No device, driver, kernel, runner or interface changes are introduced.
