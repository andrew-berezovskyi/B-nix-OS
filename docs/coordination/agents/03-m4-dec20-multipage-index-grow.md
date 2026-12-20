# M4 portable selected global inode-index page growth

Base `2c3d147b8f4de839c19808a1a4277c1ce5da92d9` provides the initial bounded multipage root regular-file creation and unlink. The formerly conservative refusal on insertion into a full selected global index page is superseded by this exact capability. The existing single-page root mutation path, non-full selected page path, empty trailing page policy, directory leaf capacity refusal and v1 encoding are preserved.

The selected page's codec-derived capacity is captured during complete ordered index selection and rechecked before staging. The new inode record is merged in global logical inode order. A full 512-byte page contains 29 records; insertion now replaces it with two consecutive index pages containing 15 records each. Other logical index and directory pages retain their order and physical locations. The same bounded caller scratch is used; the former leaf buffer holds the original root and recovery data after the replacement directory leaf is encoded, while the existing transfer scratch retains the second encoded index page through preflight.

Only this growth case reserves five consecutive free sectors outside the complete retained current and predecessor inventories and all caller pins. Its exact publication order is new inode, directory leaf, first index page, second index page, root, FLUSH, inactive checkpoint slot, FLUSH. Successful growth therefore uses six sector writes and two FLUSHes. A non-full selected page continues to use five writes and two FLUSHes. The selected inventory scan reserves the growth page in the caller's metadata traversal budget in advance. The combined root encoder checks the entire one- or two-page replacement extent, old metadata exclusion, disjointness, geometry and descriptor capacity before any stage. Existing identity, parent permission, full checkpoint pair, uncertainty and owner retirement policies are shared. This operation assumes the same exclusive stable block-device borrow as prior v1 operations.

## Verification

Pinned WSL toolchain, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=1`, `CARGO_NET_OFFLINE=true`. All commands succeeded on the first run:

- `cargo fmt --all`
- `cargo test --locked --offline -p bnix-rootfs multipage_root_create` — 13 tests passed, including the independent scale fixture.
- `cargo test --locked --offline -p bnix-rootfs` — 196 tests passed, including legacy single-page namespace and existing multipage create/unlink/rename, recovery and 32 MiB data tests.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`
- `cargo clippy --locked --offline --release -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`
- `git diff --check`

Logs: `target/bnix/multipage-index-grow-host/{focused-initial,full,host-clippy,target-clippy}.log`. The new 30-file tests verify exact old-byte retention, balanced 15+15 replacement with global ordered identities and the original five-write empty-tail path. Five-sector allocation and one-extra-page budget refusal are verified before I/O. A valid root with 27 leaf extents and a single two-page index extent occupies its complete v1 descriptor capacity and refuses the growth with `Root::Full` and zero writes. A short second index write stops after inode, leaf and two index writes with no FLUSH or checkpoint; uncertain root FLUSH stops after five stage writes and one attempted barrier, then recovery selects the preceding generation. The old directory variable-length-name capacity refusal remains verified.

### Independent 1,015-file mounted fixture

A test-only heap-backed actual 1,280-sector (655,360-byte) in-memory regular RootFS layout is independently encoded using v1 codecs, without the mutation engine. It initially contains 1,015 distinct empty regular files, 51 directory leaf pages, 35 full global index pages, separate generation-seven and generation-eight roots, and 1,105 owned sectors for either complete checkpoint inventory. This initial synthetic population is fixture preparation. The subsequent operation is an actual registered mounted file creation performed by the portable runtime's public API.

The exact publication event sequence is absolute partition-relative writes 1108, 1105, 1106, 1107, 1109, FLUSH, checkpoint slot 0, FLUSH. Generation nine root 1109 is selected; the 29 former terminal records and generation-derived new identity form two ordered 15-record pages. Complete post-publication inventory independently finds 1,016 files and 1,107 owned sectors, while the recovered predecessor still has exactly 1,015 files and 1,105 owned sectors. The test compares every original sector except the inactive checkpoint slot and five new sectors. On a new mounted owner, sampled leaf/index-boundary files and the new file open, return EOF without changing the caller buffer, close and retire with no additional writes or barriers.

No QEMU or native device I/O was performed. Native mutable 1,000-file acceptance, directory leaf splitting/growth, broader nested namespace operations and production device admission remain pending. This source checkpoint changes only portable RootFS code and host tests. The exact earlier native fixture and timing policies remain untouched.
