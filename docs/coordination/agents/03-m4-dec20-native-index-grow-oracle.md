# M4 host-only bounded native index-growth fixture oracle

Base `cadcc1e7562fefb9ebd2e13af86335d624d31ed0` already integrates the verified portable selected-index growth implementation. The separate directory-growth specialist ref remains preserved. This checkpoint contains only an independent host image oracle and tests. Tag `0x41` is a provisional synthetic data identity, with no kernel enrollment or device-selection authority.

## Exact fixture contract

The 2 MiB image has 4,096 sectors of 512 bytes, matched primary and backup GPT, usable disk LBAs 34–4062, exactly one partition spanning absolute LBAs 64–2047, and zero partition attributes. Disk, partition, partition type and RootFS volume identity use the existing wire GUID family `[kind, 0, 0x41, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1]` with kinds 0, 1, 2 and 3 respectively. The partition geometry is 1,984 sectors.

The independent v1 encoders create slot 0 generation 7 root 2 and slot 1 generation 12 root 3. Both own root directory inode 1 with UID 1001, GID 2002 and mode `0750`, leaves 4 and 5 (15 ordered names each, `f000`–`f029`), index page 6 containing inode 10, and full index page 7 containing inodes 11–39. Every file's inode metadata occupies its own same-numbered relative sector 10–39, with length zero, no extents, UID 1001, GID 2002 and mode `0640`.

The independently encoded expected creation is the empty file `zzzz`, mode `0640`, generation-derived identity `0x800000000000000d`. The exact selected layout uses relative leaf 40, first index page 41 (IDs 11–25), second index page 42 (IDs 26–39 plus new ID → 43), new inode 43 and root 44. Root directory logical extents are `[4,5)` and `[40,41)`; global index extents are `[6,7)` and `[41,43)`. Checkpoint slot 0 selects generation 13 root 44 and retains slot 1 generation 12 root 3. The absolute image differences are precisely `[64, 104, 105, 106, 107, 108]`. All other original sectors, including both old physical roots, all former leaves/index/inode records and GPT copies, remain identical.

- Initial SHA-256 `5c9d1697e8da4adabe68c6099e91232a975d2a111eaf975b045946e194cb92b6`.
- Expected published SHA-256 `f40e6e14ae1646440e2c77686bdf96fdd70f8daa6224a83fe046212ea73da22e`.
- Expected selected root CRC `5c271829`.
- Initial complete selected and retained inventories each contain one directory, 30 empty files, 38 owned blocks and zero file bytes. Final selected inventory contains one directory, 31 empty files, 40 owned blocks and zero file bytes; the retained inventory remains 30 files/38 blocks.

## Actual host verification

The synthetic image is generated in memory. The expected image uses the existing v1 record encoders and explicit sector placements, independently from the mounted mutation engine and allocator. A separately exercised ordinary portable `WritableMount` discovers matched GPT copies and the intended partition, calls registered-owner `create_name`, retires its handles, and compares the whole actual image byte-for-byte against the independently encoded expected image. The instrumented memory partition verifies all six absolute write events and two FLUSH events in precise order: `107, 104, 105, 106, 108, FLUSH, 64, FLUSH`. Both complete old and new retained inventories are explicitly scanned. The actual owner releases its last verified generation 13 with zero handles and no recovery-required flag. A separate read-only `MountedVolume` reopens the same image, opens all 31 names, returns EOF with unchanged caller buffers, retires and checks the entire image remains identical without any more writes or barriers.

Pinned WSL toolchain, `CARGO_BUILD_JOBS=1`, `CARGO_INCREMENTAL=0`, `CARGO_NET_OFFLINE=true`. All commands exited 0:

- `cargo fmt --all`
- `cargo test --locked --offline -p xtask root_index_growth_oracle -- --nocapture` — 2/2; first exact digest/CRC output preserved.
- `cargo test --locked --offline -p xtask root_index_growth_oracle` — 2/2 with pinned hashes and CRC.
- `cargo test --locked --offline -p xtask nested_service` — 4/4 established independent image oracles.
- `cargo clippy --locked --offline -p xtask --all-targets -- -D warnings`
- `git diff --check`

Logs in `target/bnix/native-index-grow-oracle-host/{focused-initial,focused-final,legacy-oracles,host-clippy}.log`. No QEMU was run. The provisional identity cannot be selected by normal or writable kernel profiles. Only the host `#[cfg(test)]` module registers the new oracle.

## Proposed next adapter boundary (requires separate review)

The current scoped native owner requires a one-page root directory/index and limits writable inventory nodes to 29. This exact two-leaf/three-index target only needs a separate scope-specific 32-node bounded heap inventory and matching snapshot verifier. Existing 64-entry writable/read-only lookup capacity, normal directory/index traversal limits, 1,984-sector `Guard<31>` partition reachability, sole-BSP Q35 exclusive reset/MMIO/DMA ownership and verified cleanup remain adequate. A future distinctly enrolled write mode should permit only the exact canonical root filename and ordinary `0640` create at the initial generation, with no raw block or alternative namespace authority. Its guard would independently admit only the six exact expected sector encodings and both barrier transitions, preserve prior retained ownership and require a complete prospective scan. The fresh read-only profile would accept only the exact final generation, root, count and whole predecessor identity. The host fixture module can expose the existing `Disk::create_with_images` factory under that separately approved runner, preserving this independent host oracle and two pinned hashes.

This is host evidence for 30-to-31-file index growth. Real ordinary VirtIO publication/reopen, general native mutable inventory scale, and broader device or milestone acceptance remain pending.
