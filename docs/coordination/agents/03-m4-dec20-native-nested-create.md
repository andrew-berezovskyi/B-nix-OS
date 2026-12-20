# M4 controlled native nested-create fixture handoff

Portable base: f7483ba. The separate branch `codex/m4-dec20-native-nested-create` merged exact lead base b71820b (merge dd834d3), preserving the approved boot-storage registry exclusion and the existing ordinary Q35 late-attachment gates. Driver source: ea67a82d204a855c78405ebd3bba42bb245c6d4d.

The distinct explicit profiles `q35-rootfs-nested-create-v1` and `q35-rootfs-nested-create-reopen-v1` use the existing 4096-sector, 512-byte disposable media geometry and matched GPT partition 64..=2047. Their exact GUID family has tag 0x3c, separate from general/native 0x3a and nested-write 0x3b. The initial generation 7 root 2 and generation 12 root 3 share exactly the nested fixture's directory leaf 4, global index 5, two descendants, report and sibling records and data. Both complete inventories are validated at admission. The nested-create profile retains inventory budget four.

The single authorized operation creates `docs/notes/created`, an empty regular file with mode 0640, UID 1001, GID 2002 and generated inode ID 0x800000000000000d. Exact partition-relative writes and barriers:

| Order | LBA | Expected bytes |
|---:|---:|---|
| 1 | 17 | Empty created file inode |
| 2 | 15 | Notes leaf containing created and report |
| 3 | 16 | Relocated notes descriptor ID 3, parent 2, unchanged mode 0700 and owner, leaf 15 |
| 4 | 18 | Ordered index 2→6, 3→16, 4→10, 5→13, new ID→17 |
| 5 | 19 | Root descriptor preserving root leaf 4, referencing index 18 |
| 6 | — | Actual first FLUSH |
| 7 | 0 | Checkpoint gen13, root19 |
| 8 | — | Actual final FLUSH |

All prior physical sectors 1..14 remain exact. The publication guard separately validates retained reachability and exact new staged ownership, acknowledges the actual barriers and checks real recovery. After successful publication, generation 13 slot 0 root 19 retains previous generation 12 root 3. Summary: three directories, three files, 605 file bytes. No existing report or sibling content changes. Only six writes and two FLUSHes are admitted. The writable profile refuses an already-published fixture and further publication attempts.

The read-only reopen requires the exact generation-13 fixture, checks the original and new sectors and both complete trees, and supplies the scoped read-only mount. The adapter can select `StorageWritable::nested_create_profile()` (tag 0x3c only), `nested_profile()` (both nested tags), and `native_profile()` (general and both nested tags). The volume ID is the exact admitted tag identity. Adapter, native shell and independent whole-image guest oracle remain lead-owned.

Expected diagnostics:

- `BNIX_STORAGE_NESTED_CREATE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=3 file_bytes=605 commits=1 writes=6 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1`
- `BNIX_STORAGE_SERVICE outcome=nested-create-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=3 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1`
- `BNIX_STORAGE_NESTED_CREATE_SERVICE` feature refusal with reason readonly before BME or queue activation, using the existing refusal and teardown fields.

Actual pinned checks exit 0: `cargo check --locked --offline -p bnix-kernel --target x86_64-unknown-none --features storage-write-service`, and strict freestanding Clippy for each of storage-write-service, storage-service and vm-test. Compile log: ignored `target/bnix/native-root-service/nested-create-driver-check.log`. The portable f7483ba baseline has 135 passing RootFS tests. No specialist QEMU execution or change to native ABI, mount adapter, shell, CI or shared runner was made. The integrated guest commit, fresh read-only restart, refusal and exact whole-image oracle remain pending lead verification. This authorization is limited to the known synthetic regular-file fixture and does not admit arbitrary disks or broader native directory operations.
