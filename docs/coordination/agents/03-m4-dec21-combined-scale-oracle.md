# Combined ordinary-scale storage host oracle

## Exact scope

Base `d9db21e0a3976970003f7f0a2bc1942fc24e7a37`. The branch is `codex/m4-dec21-combined-scale-oracle`. This source adds an independent host-only wire-image oracle under `xtask/src/vm/virtio_namespace/combined_scale.rs`, registered only under `#[cfg(test)]`. It directly encodes expected wire sectors using the existing validated v1 codecs. The existing `840445b` portable production-operation regression already proves actual mounted mutation semantics; this oracle independently establishes the GPT-wrapped bytes and prospective native expectations. Tag `0x43` is provisional test data. It is not enrolled in any native scope. No kernel, device permission, driver, native mount, QEMU or runner code changed.

The test creates a fresh exclusive 73,400,320-byte regular file in a private temporary directory, writes the independent initial image and calls `File::sync_all`. The disk has 143,360 sectors (512 bytes), primary and backup GPT, an explicitly matched partition at LBA 64 spanning 131,072 blocks through LBA 131,135, and one root directory (UID 1001, GID 2002, mode 0750). Relative slots 0/1 describe generation 7/root 2 and generation 8/root 3. Root leaves 4..54 and index pages 55..89 represent 1,015 files, with inode sectors 90..1104. The regular file `report` has inode 2, mode 0640, and exactly 32 MiB in reversed physical extents [70000,102768) and [2000,34768). Files `f0000` through `f1013` are empty. The independent byte pattern is `(index*31 + (index/257)*17 + (index/1048576)*113) mod 256`. Four neighboring guard sectors 1999, 34768, 69999, 102768 contain distinct fixed bytes 0x47 through 0x4a.

The first independent expected transaction patches `RANGE` at logical 16 MiB minus two, stages partition-relative sectors 1105 and 1106 for the touched data, 1107 for the replacement inode, 1108 for the changed first index page and 1109 for the new root. It synchronizes, writes inactive checkpoint 0, synchronizes again and reopens. Generation 9/root 1109 retains the prior generation 8/root 3, 1,015 files and both untouched portions of the report extent. The reference image changes exactly those six sectors. The second expected transaction creates `zzzz`, an empty regular file with ID `(1<<63)|10`. It stages inode 1113, leaf 1110, index pages 1111 and 1112 (15+15 ordered records), root 1114, syncs, writes checkpoint 1, then syncs and reopens. Generation 10/root 1114 retains generation 9/root 1109 and contains 1,016 files. The reference image changes only these six sectors. Both expected transactions use actual independent regular-file writes and synchronization. These are host fixture publication steps, with no VirtIO/guest durability claim.

The test compares the complete file against the independently built full image on each reopen, scans both validated generations, verifies each retained tree and extent ownership, checks early/late empty files plus the newly created name/identity and reads all 32 MiB of the report with independent per-byte verification, CRC and exact EOF each time. Actual observed inventory values:

| Phase | Files | Claimed extents | Owned blocks | Inventory budget | Report CRC32 |
|---|---:|---:|---:|---:|---|
| Initial | 1015 | 1021 | 66641 | 86 | 6a64d240 |
| Patched | 1015 | 1023 | 66641 | 86 | 514c1624 |
| Created | 1016 | 1026 | 66643 | 87 | 514c1624 |

Exact whole-image SHA-256 values are pinned in the test:

- Initial `ce19f5bad0733387959eb475650d4158d476f40a51be8437e9130f7e1c9b4033`.
- Patched `d2441c22406b8e2521f377c4294c5a978b48b1f5a35d5bfda41729ea60f5b459`.
- Created `1441b39a1c09f8a33dc6c76d6c93bd10544eeed555e6b085a1c1164d46636d27`.

## Actual host validation

Pinned WSL Rust, offline, locked Cargo, one build job, incremental disabled. `cargo test --locked -p xtask combined_scale -- --nocapture` passed 2/2 initially (4.67 s) and 2/2 after adding pinned hashes and explicit name/identity/EOF assertions (4.69 s). `cargo clippy --locked -p xtask --all-targets -- -D warnings` passed both times (12.31 s and 8.79 s). `cargo fmt --all -- --check` passed. Retained logs under `target/bnix/native-combined-scale-oracle/{initial.log,strict-initial.log,final.log,strict-final.log}`. The tests remove the disposable regular image and its directory after verification. No host disk or native QEMU test runs occurred here.

## Measured layout and unresolved native memory gate

A second actual host test asserts `size_of` of the public types (x86-64): `inventory::Node` 24, `DirectoryJob` 32, `Extent` 16, `Option<inode_index::Entry>` 16 bytes. Using the existing 16-byte-minimum buddy allocation and rounding each separate reservation yields: four guard banks x 16 KiB = 65,536 bytes; 1,015 or 1,016 nodes = 32,768; one directory job = 32; initial 1,021 and patched 1,023 claim extents = 16,384; grown 1,026 claim extents = 32,768; 1,016 lookup entries = 16,384 bytes. This is a host layout and reservation calculation, not actual native allocation evidence.

With independent driver and mount inventories held simultaneously, the grown driver reservation is 65,568 bytes, the backend reservation 114,720 bytes and the guard 65,536 bytes. Total 245,824 of 262,144 bytes, leaving just 16,320 before other live state. The analogous initial/patch-only scratch plus guard totals 196,672. Existing verified native tag42 observations held 202,752 bytes. Subtracting the known guard (65,536), old bounded driver arrays (18,432) and backend arrays (34,816) leaves roughly 83,968 bytes for other live state under that profile. Applying that other-state estimate to a naive combined patch gives 280,640, and combined growth 329,792. Neither is a measured combined native peak. Accordingly, simply increasing array capacities is unsupported.

## Proposed bounded lifetime separation (review required)

Current concrete ordinary write sequence:

1. `native_mount/writable.rs::Backend::write` borrows `FilesystemBuffers` and invokes `WritableMount::write_streaming_range_path` / `stream_write`. `write_target` rechecks exact cached checkpoint, descriptor, registered credentials, access, cursor and canonical path; the immutable authorized inode comes from the volume reader.
2. `file_write::prepare` scans both full retained inventories into `StreamScratch`, applies pins, reserves the replacement and publication sectors. `Plan::stage_from` rechecks the recovered pair and stages the touched file payload and replacement inode; `Publication::publish` writes the index and calls `commit::publish`.
3. `commit::publish` validates the selected pair, writes the new root through `StorageWritable::write_block`, and issues the real root FLUSH. For the inactive checkpoint write, `NativeAuthority::write` builds `guard.checkpoint_candidate` and separately invokes `inventory.scan` over the actual staged device through `NativePartition`. `guard.begin_checkpoint` checks the prospective reachable inventory against the acknowledged staged set, with retained sectors protected. Only then does the device receive the checkpoint write and exact transfer acknowledgment.
4. `NativeAuthority::flush` admits the ordered second barrier, issues actual device FLUSH, reads the actual snapshot pair and calls `guard.ack_final_flush`. The guard rotates its authoritative banks only on exact match. The mount checks the returned outcome and `complete_write` advances the cache/cursor only on success. The driver currently holds its own scan allocation for the entire outer callback, which overlaps the planner allocation throughout steps 1–4.

Candidate design, with every existing gate retained:

```text
admission: one reusable InventoryWorkspace -> actual current/peer scan -> guard banks
                              |
transfer workspace into mounted owner before callback
                              |
mount exclusive operation: exact target + lookup -> planner inventory/pins
                              | stage data, inode and index using actual authorized transport
                              v
non-Copy pending publication (fixed sector scratch + exact cached identity)
                              | release large planner borrow, retain exclusive owner/operation
                              v
exclusive publication view of SAME mounted transport + InventoryWorkspace
                              | write root -> actual root FLUSH
                              | independent reread of actual staged candidate and retained current
                              | guard verifies staged/reachable/retained set -> checkpoint write
                              | actual final FLUSH -> independently reread selected pair
                              v
matched typed durable result -> mount generation/cursor/name update
                              |
return reusable workspace; normal exact teardown
```

Separate reusable large workspace (nodes/jobs plus current/peer claims) from fixed publication scratch. The staged operation must retain exact expected mount checkpoint, descriptor/source identity and authorized operation under an exclusive mount binding; it exposes no raw-write capability and cannot accept a constructed success value. A possible additive internal API is a non-Copy `PendingPublication` with a finish method invoking existing commit logic on a temporary transport view of that very same `StorageWritable`, over the released workspace borrow. The finish implementation, rather than a caller's receipt, obtains the real exact durable outcome. The prospective scan in this view reads actual staged sectors; it must not reuse planner-produced claims as verification evidence or bypass the exact guard state machine. Drop or error after staging begins makes the mounted owner recovery-required, keeps both old protected inventories and any acknowledged staged ownership until verified teardown, and requires fresh recovery. Before staging, ordinary validated refusal remains write-free. After any uncertain write or barrier the system cannot retry publication or advance cursor on the basis of a guessed state. Existing kernel guest deadlines and verified device quiescence/reset/BME/MMIO/DMA cleanup are unaffected. This design needs Rust ownership/API review; no production implementation or new enrollment exists.

One common workspace with patch-only claim capacity (1024) and lookup index gives approximately 147,488 bytes including guard, for a rough 231,456 bytes including the prior other-state estimate. The grown case with 1,026 claims needs two 32 KiB claim banks; common workspace + index + guard gives 180,256, or roughly 264,224 with that same estimate. Thus even shared growth needs independent native peak verification and another bounded lifetime refinement. For root-only create, the open/read lookup index may be unnecessary during the exclusive namespace planner phase. A possible refinement is releasing that allocation at a well-defined pre-stage boundary; later reacquisition would have to be fallible and cannot invalidate an acknowledged durable commit. Different element types cannot be reinterpreted just to reuse capacity. Do not increase heap or caps until these lifetimes and total overhead are verified. Begin with bounded patch-only workspace reuse, exact old-scope regression and measured heap ownership/retirement on existing fixtures, then evaluate growth separately.

An explicitly separate immutable combined fixture could test the shared inventory and lookup capacities (51 root leaf pages, 35 initial index pages, 1,015 entries; current ordinary inventory profile uses different explicit limits). This would require separate review of geometry, full exact media identity, bounded heap and whole-image readback, and cannot prove combined mutable readiness. The actual prior tag42 complete native read and ordinary 1000-entry read-only evidence remain intact. The lead owns integration, further review, exact lock verification before publication, any subsequent native admission and owner M4 acceptance. The next action is independent source/wire review and ownership design review. No native source or new scope should be started first.

## Independent review correction and revised portable design

The first source review identified that `6053b19` read the complete logical report on the initial and created reopens, but only compared the complete physical image and both inventory trees on the intermediate patched reopen. Follow-up `bbdce655363163cfe115142e83ca7218a4b6f59a` adds the third full logical Reader verification, including an untouched EOF capture and `zzzz` absence, and separates the patched payload flag from the created-name flag. The final corrected test proves all three phases. Exact locked focused host tests passed 2/2 in 7.40 seconds, strict all-target xtask Clippy passed in 8.04 seconds, format and exact lock passed. All three pinned hashes remained unchanged. Logs are `target/bnix/native-combined-scale-oracle/three-phase.log` and `strict-three-phase.log`.

Inspection of the actual private `file_write::prepare` and `replacement::Plan` establishes a simpler ownership boundary than the staged-token hypothesis above. `Plan` owns its two checkpoint identities, geometry and placement and stores no inventory borrow; `Prepared` retains only the parsed old inode and bounded sector scratch. Split the internal `StreamScratch` into four large planner arrays and a `StreamSectors` view with independent lifetime. The private preflight can return the existing `Preparation` while relinquishing the array loan before staging begins. A separate opt-in `PlannerWorkspace` provider returns that existing preparation by invoking a synchronous, non-retaining callback on an opaque read-only device view and the arrays. Its provider must move ownership out, restore the same complete workspace on every ordinary result (including a returned preflight error), and only then allow the existing stage and `Publication::publish` code to run. This avoids a new staged token or receipt boundary and the candidate inventory can be independently reread from actual media after the root FLUSH as before. If the workspace is unavailable, the opt-in mount transitions to the existing recovery-required state with no staging, cursor advance or fallback. Legacy scratch entry points, typed stream errors and their exact transfer progress remain intact. The lead and QA approved this portable-only direction for implementation as a separate checkpoint. Native workspace adoption, geometry/admission, whole-image/actual I/O proof and outer heap retirement still require separate review.
