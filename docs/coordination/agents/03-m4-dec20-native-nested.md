# M4 controlled native nested-file fixture handoff

Base: b1775be. Specialist driver commit: 3f97a5d746d3c126ed1c0656e2e26d46c8de9b5c. Branch: `codex/m4-dec20-native-nested`.

The distinct opt-in `q35-rootfs-nested-v1` and `q35-rootfs-nested-reopen-v1` profiles reuse the existing exclusive late synthetic Q35 VirtIO owner, ordinary storage feature gates, DMA/MMIO lease, exact reset/readback cleanup and partition-only I/O boundary. The general profile with tag 0x3a retains its own shallow inventory budget of two blocks. The nested profile has separate GUID tag 0x3b, fixed 4096 by 512 disk geometry, one GPT partition 64..=2047, matched GPT copies, exact partition identity, and inventory budget four. It accepts only the expected initial or published checkpoint identities and the complete corresponding physical tree bytes.

Initial relative sectors are:

- Checkpoint slot 0, generation 7, root 2 and slot 1, generation 12, root 3.
- Shared root directory leaf 4 and global index 5.
- Root inode 1 (UID 1001, GID 2002, mode 0750), children docs (inode 2) and sibling (inode 5).
- Docs descriptor 6 with parent 1, mode 0710 and leaf 7, notes descriptor 8 with parent 2, mode 0700 and leaf 9.
- Report inode 4 at sector 10, mode 0660 and length 600, sectors 11–12 containing byte pattern (index × 17 + 0x42) modulo 256 and zero padding.
- Sibling inode 5 at sector 13, mode 0640 and length 5, data sector 14 containing guard and zero padding.

The only authorized mutation is the six-byte patch nested at report offset 510. The admission verifies exact stage bytes and order: partition-relative sectors 15, 16 (data), 17 (inode), 18 (global index), 19 (root), first FLUSH, inactive slot 0, final FLUSH. The independent retained-ownership guard additionally requires that all new reachable blocks equal the actual staged set and preserves both predecessor trees. The final barrier is followed by real recovery and complete exact old and new sector verification. The callback must complete one publication, six writes and two FLUSHes. The selected generation is 13 in slot 0, root 19, peer generation 12 root 3. Summary: 3 directories, 2 files, 605 logical file bytes.

The read-only reopen verifies the complete exact published profile before the mounted callback. Both current and peer full inventories are validated. The callback may access existing mounted-volume read operations. Root owns the integration of the portable `open_path` and `write_streaming_path` APIs, shell and independent whole-image oracle. The write owner exposes `native_profile()` for both general and nested scratch allocation, `nested_profile()` only for the nested path, and `volume_id()` for the admitted identity.

Expected markers:

- `BNIX_STORAGE_NESTED_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=2 file_bytes=605 commits=1 writes=6 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1`
- `BNIX_STORAGE_SERVICE outcome=nested-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1`
- Feature-level writable refusal with prefix `BNIX_STORAGE_NESTED_SERVICE` and reason readonly before queue activation or bus mastering.

Actual verification: pinned `cargo check --locked --offline -p bnix-kernel --target x86_64-unknown-none --features storage-write-service` and strict Clippy for separate storage-write-service, storage-service, vm-test feature builds all exit 0. The compile log is in ignored specialist `target/bnix/native-root-service/nested-driver-check.log`. The preceding b1775be portable gate has 128 passing RootFS tests. No QEMU guest was run by the specialist on this source; integrated QEMU commit/reopen/refusal and independent image comparison remain lead-owned.

The new profile is a precise disposable virtual fixture. It neither expands the existing profile's accepted namespace or geometry nor admits general physical media, nested creation, nested rename or broader storage service authority.
