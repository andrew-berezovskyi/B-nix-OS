# M4 repeated controlled-media clean restart gate

This branch extends the verified native service source checkpoint e0d3d1d with a test-only replay of one successful mutation per mounted owner lifetime. The existing in-guest eight-publication workload remains unchanged.

The new host regression uses a bounded in-memory block device with separate active and stable sector arrays. A successful FLUSH copies the active sectors to the stable image. Each completed mutation releases its owner, checks that both retained predecessors' reachable sectors and the previously active checkpoint slot remained byte-identical, reopens from the stable image, recovers both checkpoint records and their complete inventories, and registers a fresh owner. It checks precise generation, root, slot, per-phase writes and two FLUSHes, file presence and byte content, EOF, directory type, removed names, and zero write/flush side effects during verification.

The test models completed software publication and clean restart. The native device barrier and fresh-process recovery evidence require actual QEMU runs. This is separate from any fault or interruption coverage.

## Proposed ordinary Q35 verification

Reuse the approved disposable 4096-sector media and existing explicit `q35-rootfs-native-v1` and `q35-rootfs-native-reopen-v1` profiles. Create the initial image once, keep its content and identity private to the test, and reuse it only for these ordered paired runs. Build the two existing ordinary kernel images once. For each phase, launch a fresh writable guest using the same existing checked late-attachment setup, execute exactly one publication through its native user filesystem interface, close handles, quit normally, and require acknowledged guard publication and full teardown. Then launch a separate read-only process with the same regular image and verify the current generation, retained peer, expected visibility and payload. The host compares complete raw bytes against the independently maintained expected image for that phase. Preserve old predecessor sectors according to the verified inventory/oracle rather than pinning unrelated sectors.

| Phase | Requested operation | New gen | Slot | Root LBA | Peer gen/root | Writes | FLUSHes |
|---|---|---:|---:|---:|---|---:|---:|
| 1 | Create empty work (0640) | 13 | 0 | 17 | 12/8 | 5 | 2 |
| 2 | Open work and write HELLO at offset 0 | 14 | 1 | 5 | 13/17 | 5 | 2 |
| 3 | Create empty folder (0750) | 15 | 0 | 9 | 14/5 | 5 | 2 |
| 4 | Open work and write RANGE at offset 509 | 16 | 1 | 19 | 15/9 | 6 | 2 |
| 5 | Open work and rename to renamed | 17 | 0 | 5 | 16/19 | 3 | 2 |
| 6 | Create empty trash (0640) | 18 | 1 | 23 | 17/5 | 5 | 2 |
| 7 | Unlink closed trash | 19 | 0 | 26 | 18/23 | 4 | 2 |
| 8 | Remove empty folder | 20 | 1 | 4 | 19/26 | 4 | 2 |

Report remains 600 bytes throughout. Work is empty after phase 1, is HELLO after phases 2–3, and after phase 4 is 514 bytes: HELLO, 504 zero bytes and RANGE. Phase 5 changes the name without changing the bytes. The empty folder exists during phases 3–7, and trash exists only after phase 6. Every verification must preserve the image byte-for-byte. The final counts are 37 writes and 16 FLUSHes.

Integration remains lead-owned. No guest runs or shared production runner edits were made by this specialist branch.

## Actual portable evidence

- `cargo test --locked --offline -p bnix-rootfs completed_native_mutations_recover_after_each_clean_restart -- --nocapture`: exit 0.
- `cargo test --locked --offline -p bnix-rootfs`: exit 0, 125 tests passed.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`: exit 0.
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`: exit 0.
- Logs: ignored `target/bnix/native-root-service/clean-restarts.log` and `clean-restarts-full.log`.

Native eight-pair clean restart verification is pending.
