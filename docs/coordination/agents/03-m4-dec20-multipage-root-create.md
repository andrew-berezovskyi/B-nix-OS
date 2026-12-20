# M4 portable multipage root regular-file creation

Base `7c8add1ab064d421fcd671aec85c1a165463a252` implements and verifies multipage root regular-file unlink. This independent branch retains that earlier algorithm and extends it to empty regular-file creation under the existing root owner. It does not change the single-page path, on-disk v1 schema, native devices, ordinary fixture admission, kernel, syscall ABI or runner.

The bounded `namespace_edit::root_file` module shares the existing unlink and create page-relocation, dual-snapshot inventory and publication logic. The mounted caller continues to supply registered credentials and the full admitted checkpoint. Parent write/search permission, canonical name and mode validation precede creation. Every root leaf is checked for global ordering and destination absence before selecting an identity. The existing generation-derived native identity policy (`high-bit + next generation`) and trusted explicit-ID import policy are preserved. The root identity, live descriptors, selected global index and both complete inventories reject reachable or retained identity collisions. The shared unlink retains its exact-ID-before-type validation precedence.

Directory and global index insertion independently select the first logical page containing a strictly greater key, or their final logical page, including an empty trailing page. The existing ordered page encoders and combined root encoder check capacity and validity before any stage write. A full selected page returns its typed capacity error; no split, relocation of other records, compaction or alternative-page search is attempted. A root with no page in a required metadata set still requires a separate page-growth operation. Four consecutive sectors are allocated outside the complete current and predecessor inventory and caller pins. The newly created inode is empty and owned by the registered caller, with the supplied validated permission bits.

The exact creation stage order is inode, selected replacement directory leaf, selected replacement global index page, new root, FLUSH, inactive checkpoint, FLUSH. The complete recovered pair is rechecked before any stage. A successful publication therefore counts five writes and two FLUSH operations. The prior root, leaves, index pages, inode and data bytes and all unrelated sectors remain immutable during publication. On an incomplete stage or barrier the existing owner reports uncertainty, refuses subsequent operations until recovery, and permits ordinary handle retirement.

## Verification

Both runs used the pinned WSL toolchain, `CARGO_BUILD_JOBS=1`, `CARGO_INCREMENTAL=0`, `CARGO_NET_OFFLINE=true`. Final commands, all exit 0:

- `cargo fmt --all`
- `cargo test --locked --offline -p bnix-rootfs multipage_root_create` — eight focused tests passed.
- `cargo test --locked --offline -p bnix-rootfs` — all 191 tests passed, including the six prior multipage unlink regressions and the existing one-page and retained recovery tests.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`
- `cargo clippy --locked --offline --release -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`
- `git diff --check`

The first run also passed 8/8 focused and 191/191 full tests. It stopped with a strict host Clippy type-complexity error for the nested leaf-selection tuple. The tuple became an explicit `LeafSelection` record, after which the complete suite and both strict lints passed. The unmodified original error is in `target/bnix/multipage-root-create-host/host-clippy.log`. Initial test logs are `focused-initial.log` and `full.log`, and the final evidence is `focused-final.log`, `full-final.log`, `host-clippy-final.log`, `target-clippy-final.log` in the same directory.

Actual synthetic mounted cases:

- Generation 8 creates `aardvark` with generation-derived identity 9, root 23, stage sectors 22, 20, 21, 23, inactive slot 0; the same image is mounted again to create `zzzz` with identity 10, root 27, stage sectors 26, 24, 25, 27, slot 1. Each operation writes five sectors and acknowledges two FLUSHes. Every other sector remains exactly unchanged. Both new empty files reopen with correct identity, credentials, permission and EOF, while an unrelated open report retains cursor and read rights.
- Duplicate destination, unauthorized parent, pinned/full space, current/live/root/peer-only imported identity collisions refuse before staging. The older checkpoint carries the otherwise newly generated identity and is checked separately.
- Root trailing empty directory and index pages are replaced in their existing logical positions. The expected unrelated records and extents remain unchanged.
- Valid larger fixture with 30 regular files and a full 29-record terminal index page refuses a generation-derived insertion with typed `Index::Full`, zero writes and zero barriers. The same layout with an empty trailing page commits successfully with root 43 and five writes/two FLUSHes; the full unrelated page remains byte-identical. A trusted earlier identity also inserts in the earlier ordered index page while the unrelated terminal page remains full. Both successful layouts mount and open the new regular file.
- A separately valid filled directory page refuses a long name using `Directory::Full` and preserves every byte. Lookup budget exhaustion performs no mutation. An initial inode-stage short write and a root-FLUSH error stop before checkpoint publication; recovering the earlier selected generation leaves the unacknowledged name absent. The failed owner cannot retry until recovery and retirement.

No native QEMU was run for this portable slice. This is host verification of bounded multipage creation, including a real full 29-record index-page fixture, not native mutable 1000-file acceptance. Page splitting/growth, broader multipage directory operations, general native writable device admission and the complete M4 gate remain pending.
