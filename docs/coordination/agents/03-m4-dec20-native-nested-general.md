# M4 controlled dynamic nested native storage handoff

Base: 8b9eec2 (portable nested unlink). Branch: `codex/m4-dec20-native-nested-general`. Portable exact-geometry replay ab4f26286dbd6f895f283f5b0e79830dde7dcbbf. Scoped driver 8e766c4e5655cda2dd10e78407c57ed12246b0f0.

The new explicit `q35-rootfs-native-nested-v1` writable and `q35-rootfs-native-nested-reopen-v1` read-only profiles use the same exclusive checked ordinary Q35 late synthetic endpoint, verified boot inventory exclusion, matched GPT and fixed 4096×512 disk/partition 64..=2047. Their independent GUID family has tag 0x3d. The initial generation 7 root 2 and generation 12 root 3 must match the original nested layout and complete checked bytes. Previous fixed nested write tag 0x3b, fixed nested creation tag 0x3c and shallow general tag 0x3a retain their existing behavior.

The dynamic scope permits repeated file publications only within the bounded existing nested tree. It requires one root directory leaf and one global index page, full retained inventories with four-block directory/index budget, fixed root owner, exactly three directories, exact original root leaf 4, docs descriptor/leaf 6 and 7, sibling inode/data 13 and 14, and matching fixed index identities. Notes retains inode 3, parent 2, UID 1001, GID 2002, mode 0700 and zero or one directory leaf. Its descriptor may relocate through the same stable inode ID. This bounded topology and the fixed sibling data are checked in current, peer and prospective complete inventories. Valid evolved states require the exact scope identity, generation parity and adjacent retained checkpoint pair. No arbitrary device or filesystem identity is admitted.

Unlike the strict single-publication nested profiles, this scope does not hardcode the per-write LBA or content of authorized mutable files. The existing independent dynamic publication guard reserves both retained trees, checks actual staged writes and reachable ownership, exact next checkpoint and barrier sequencing, and verifies real recovery before each turnover. I/O uncertainty poisons the owner; the outer checked device lease still performs reset and exact cleanup. The adapter exposes `nested_general_profile()` exclusively for tag 0x3d, `nested_profile()` for all nested scopes and `native_profile()` for general/nested scopes. The lead owns the native adapter, shell and independent whole-image fixture oracle.

## Actual portable replay

The new test uses the exact 1984-sector partition geometry and scope GUID, the real mounted owner and the following exact traced write and flush sequence on the same volume:

| Operation | Generation/slot/root | Relative writes and barriers |
|---|---|---|
| Create docs/notes/created (UID1001:GID2002, mode0640, empty, ID 0x800000000000000d) | 13 / 0 / 19 | 17,15,16,18,19, FLUSH,0,FLUSH |
| Write nested at report offset 510 | 14 / 1 / 24 | 20,21,22,23,24, FLUSH,1,FLUSH |
| Unlink closed created | 15 / 0 / 28 | 25,26,27,28, FLUSH,0,FLUSH |

Final retained peer is generation 14 root 24. Final summary is three directories, two files, 605 file bytes, three commits, 17 writes and six FLUSHes. Original sectors 2..14 and untouched sectors 29..1983 remain byte-identical. Fresh mount checks every byte of the patched report, sibling guard, and absence of created.

Expected diagnostics:

- `BNIX_STORAGE_NATIVE_NESTED_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=15 slot=0 previous_generation=14 root_lba=28 directories=3 files=2 file_bytes=605 commits=3 writes=17 flushes=6 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1`
- `BNIX_STORAGE_SERVICE outcome=native-nested-reopened bdf=01:00.0 generation=15 slot=0 previous_generation=14 root_lba=28 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1`
- Writable-profile readonly feature refusal uses prefix `BNIX_STORAGE_NATIVE_NESTED_SERVICE` and the existing pre-BME/queue refusal fields.

Actual checks: pinned exact portable replay passed, 141 RootFS tests passed, strict RootFS host/freestanding Clippy passed. Kernel `cargo check --locked --offline -p bnix-kernel --target x86_64-unknown-none --features storage-write-service` and strict target Clippy for storage-write-service, storage-service, vm-test passed. Logs in ignored `target/bnix/native-root-service/native-nested-repeat-trace.log`, `native-nested-repeat-full.log`, and `native-nested-repeat-driver-check.log`.

No specialist native QEMU execution was performed. Integrated native commit, fresh readonly reopen/refusal and exact independent image comparator remain lead-owned.

