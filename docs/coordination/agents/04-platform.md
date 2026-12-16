# Agent 04 platform handoff

## P-401 read-only GPT parser

- Worktree `C:/Users/aa200/.codex/worktrees/team-platform/OS`, branch `codex/team-platform`, base `0d2d8b7`.
- `crates/bnix-gpt` implements a dependency-free `no_std` parser. The two-phase API checks an explicitly described primary or backup header before exposing its entry read plan. It validates array size and CRC, rejects invalid or overlapping partition ranges and duplicate partition GUIDs, and exposes the complete immutable table only after validation.
- Supports 512 through 4096 byte power-of-two logical sectors, 64-bit LBAs, at most 2048 entries and a 1 MiB array budget. CRC covers the declared entry bytes. Padding in the final block is outside that checksum. Partition range validation is allocation-free and quadratic in the bounded entry count.
- Probe scope follows [UEFI GPT disk layout](https://uefi.org/specs/UEFI/2.10_A/05_GUID_Partition_Table_Format.html). A future storage owner must keep geometry and bytes tied to one device snapshot, validate the protective MBR as appropriate, and decide whether to require consistency between both copies or recover using one. No write path, repair policy, kernel block transport, or guest mount was added.

## Evidence

Ubuntu WSL2, Rust 1.88.0. The manifest was copied to a disposable standalone directory pending workspace registration by the integration lead.

| Command | Result |
| --- | --- |
| `rustfmt --edition 2024 --check crates/bnix-gpt/src/lib.rs` | Exit 0 |
| `cargo test --offline --manifest-path "$stage/Cargo.toml"` | Exit 0, 6 tests passed |
| `cargo clippy --offline --manifest-path "$stage/Cargo.toml" --all-targets -- -D warnings` | Exit 0 |
| `cargo build --offline --manifest-path "$stage/Cargo.toml" --target x86_64-unknown-none` | Exit 0 |
| `sfdisk` on a disposable 16 MiB regular file, then a read-only Rust probe | Exit 0. Both copies reported LBAs `2048..=4095` and `4096..=8191`. |

Local logs are `target/bnix/platform/p401-tests.log` and `target/bnix/platform/p401-interop.log`. The GPT tests include CRC, short metadata, oversized and overflowing declarations, primary/backup layouts, 512/4096 byte sectors, sparse entries, partitions above 32-bit LBAs, short arrays in the mandatory reserved space, array padding, duplicate GUIDs and overlapping extents. QEMU GPT integration remains unrun pending a native block reader.

## P-402 portable block discovery

- `crates/bnix-gpt/src/block.rs` defines sector geometry and exact-length reads against a caller-owned disk snapshot. The caller supplies header and entry buffers, and undersized buffers fail before the corresponding I/O.
- Discovery validates both GPT copies. It returns matched metadata, or a degraded read-only result with the other copy's exact error. Two valid copies with inconsistent usable ranges, disk identity or entry contents fail closed.
- WSL2 with Rust 1.88.0. Formatting, `cargo test --offline` (9 tests), strict host Clippy and `cargo build --offline --target x86_64-unknown-none` exited 0 with the same standalone-manifest method as P-401. A read-only adapter discovered both partitions on the independent `sfdisk` fixture and confirmed matching primary and backup metadata. Logs are `target/bnix/platform/p402-tests.log` and `target/bnix/platform/p402-interop.log`.
- The first Clippy run rejected a one-element range assertion in a test. A separate host probe initially attempted direct comparison of values containing `std::io::Error`. The corrected assertions passed.
- No native driver, PMBR validation, write or repair path exists. QEMU block discovery remains unrun. Use a stable device snapshot across discovery to prevent metadata races.

## Next step

Run this crate in workspace host CI during lead integration. After the M3 gate, add a real disposable VirtIO block test via the platform's block transport and verify valid GPT reads, damaged metadata, and device read failures in QEMU. Coordinate the protective MBR and mount policy before exposing parsed partitions to broader device discovery.

## P-403 modern VirtIO block read contract

- Worktree `C:/Users/aa200/.codex/worktrees/team-platform/OS`, branch `codex/team-platform`, base `a932d6e`.
- `crates/bnix-virtio-block` provides an allocation-free wire layer for one-segment reads. It converts negotiated logical blocks to the wire's 512-byte sector units, caps transfer size, emits little-endian descriptors, and requires a full successful transfer with a valid status. Queue sizes and alignment are checked with separate numerical ranges for the descriptor, available and used regions.
- [OASIS VirtIO 1.2](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html), sections 2.7 and 5.2, defines the wire layout. This initial subset uses modern split queues, direct descriptors and no writes. Transport configuration must provide one data segment per read. The numeric aperture has no authority over DMA ownership. The DMA owner must keep request buffers separate from queue regions and other live requests, match completions to heads, arrange synchronization, and reset on malformed device metadata.
- WSL2 Rust 1.88.0. Formatting, five host tests, strict Clippy for host targets and the `x86_64-unknown-none` build all exited 0. See `target/bnix/platform/p403-tests.log`. No VirtIO device or QEMU storage was exercised by this portable slice.

## P-404 split-ring request ownership

- `crates/bnix-virtio-block/src/queue.rs` assigns three disjoint direct descriptors per in-flight read, validates the DMA layout before advancing the available index, and validates the observed used index against outstanding reads. It checks the used head before invoking the driver's status lookup. It supports out-of-order completions and both 16-bit index wraps.
- Valid device I/O and unsupported-operation notifications release their chains. Impossible used indices, inactive or invalid heads, malformed lengths, and unknown statuses leave chains owned and require reset. The real transport must wait for acknowledged device reset before recycling DMA buffers. The wire head has no generation field, and software cannot identify a replay of the same head once it is assigned again. This tracker relies on the VirtIO device contract for DMA and completion provenance.
- WSL2 Rust 1.88.0. Formatting, eight host tests, strict host Clippy and the bare-metal build exited 0. The tests exercised 65,536 submissions and completions to cross both wire counters, exact out-of-order ownership, invalid metadata, and recovery from a failed descriptor preparation. See `target/bnix/platform/p404-tests.log`.
- Next action is to connect this policy to a verified PCI transport with correctly mapped DMA after the M3 acceptance gate, then run a disposable VirtIO block GPT read in QEMU. DMA registration, coherency, fences, device negotiation, notifications, timeout and actual reset remain transport responsibilities.

## P-405 portable VirtIO PCI capability validation

- Worktree `C:/Users/aa200/.codex/worktrees/team-platform/OS`, branch `codex/team-platform`, checkpoint parent `a283f99`. The new dependency-free `crates/bnix-virtio-pci` parses the first 256 config-space bytes of a VirtIO type-0 endpoint using caller-declared BAR apertures.
- Discovery rejects cycles, unaligned capability pointers, truncated or overlapping capability records, bad memory BAR ranges, and overlapping selected structures. It picks the first supported memory capability per type, skips port I/O and reserved BAR alternatives, validates common/notification/ISR/device-specific layouts, and bounds standard 16-bit queue notification offsets.
- The wire reference is [OASIS VirtIO 1.2, section 4.1.4](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html#x1-970004). The scope is modern MMIO, with no PCI configuration window use or extended capability traversal. The driver must negotiate without notification data to use the 16-bit notification method. Device-specific register sizes and offsets remain the device driver's responsibility.
- Under WSL2 with Rust 1.88.0, `rustfmt --edition 2024 --check`, six host tests, strict host Clippy, and a standalone `cargo build --offline --target x86_64-unknown-none` all exited 0. See `target/bnix/platform/p405-tests.log`. No live PCI, DMA or QEMU transport was exercised.
- Next, integrate a stable PCI configuration snapshot and real MMIO/BAR resource owner when the milestone gate permits. The first device test should validate negotiated features, reset and queue configuration before attempting a disposable VirtIO disk read.

## P-406 portable modern VirtIO block initialization

- `crates/bnix-virtio-block/src/init.rs` implements bounded reset acknowledgement, cumulative ACKNOWLEDGE and DRIVER writes, two-page feature negotiation, accepted FEATURES_OK readback, queue setup, DRIVER_OK and final status readback. VERSION_1 is required. Only implemented flags are accepted. Packed rings, multiple queues, notification data, writes and optional device commands stay outside this read-only policy.
- Device capacity and accepted block and segment sizes are validated before queue setup. Malformed or failed setup cannot reach DRIVER_OK. After reset acknowledgement, an irrecoverable negotiation or setup error attempts to report FAILED. When reset times out the initializer issues no further writes.
- Four additional host fixtures check exact write/read order, accepted masks, asynchronous reset, rejected features, DEVICE_NEEDS_RESET, missing configuration, segment limits and setup failures. All 12 VirtIO block tests, formatting, strict host Clippy and `x86_64-unknown-none` build exited 0 using Rust 1.88.0 on WSL2. See `target/bnix/platform/p406-tests.log`.
- [OASIS VirtIO 1.2](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html), sections 2.1, 2.2, 3.1 and 5.2, is the reference. A future PCI adapter must own stable register snapshots, barriers, actual queue installation, device exclusivity and DMA lifetime. No live config or guest storage was exercised.

## P-407 typed VirtIO PCI register locations

- `crates/bnix-virtio-pci/src/registers.rs` derives typed BAR-relative register locations from the validated transport. Common, ISR and device-specific register widths and alignment are checked. The 64-bit fields use separate little-endian 32-bit low and high parts. Queue selection, split-queue size and 16-bit notification writes are checked plans.
- WSL2 Rust 1.88.0. All ten VirtIO PCI host tests, formatting, strict host Clippy and a standalone `x86_64-unknown-none` library build exited 0. Four new fixtures cover fixed widths and offsets, the final dword of the common region, malformed alignment, bounded queue indexes/sizes, device read boundaries and queue notification offsets. See `target/bnix/platform/p407-tests.log`.
- The wire reference is [OASIS VirtIO 1.2](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html), sections 4.1.3 and 4.1.4. The MMIO owner must serialize selector operations, check the queue is disabled, and use endian-aware ordered access. There is no volatile access, queue state change or native test in this slice.

## P-408 partition-relative block reads

- `crates/bnix-gpt/src/block/partition.rs` provides a read-only `BlockDevice` view of a validated inclusive partition extent. It exposes the exact local sector size and capacity, checks the relative LBA range and buffer size before parent I/O, and uses the existing exact-transfer check. Parent errors remain available to the caller.
- Generic block geometry now supports nonempty devices smaller than a GPT layout. GPT discovery rejects these geometries before I/O. A partition view checks that parent geometry has remained unchanged. The caller still owns stable media identity and must pass a partition enumerated from that same media.
- WSL2 Rust 1.88.0. Formatting, all twelve host tests, strict host Clippy and the standalone `x86_64-unknown-none` build exited 0. Three new tests cover first/last block translation, short/oversized buffers, short reads and transport errors, one-sector partitions, dynamic geometry, and exclusive endpoints at `u64::MAX`. See `target/bnix/platform/p408-tests.log`. No physical or guest disk was accessed.

## P-409 split-queue DMA range reservations

- Split-queue construction reserves the three validated ring regions within one declared DMA address aperture. A submission computes its descriptor and buffer extents with one shared checked layout path, then rejects any overlap with a ring or active request before it advances the available index.
- A valid completion releases only its own reservation, including when it reports a device I/O error. A malformed completion keeps all active reservations and poisons the software tracker. The transport must complete a reset before reclaiming its memory or constructing a fresh tracker. Numerical checks cover one queue and require the DMA owner to exclude backing-memory aliases and allocation across queues.
- WSL2 Rust 1.88.0. All fifteen VirtIO block host tests, formatting, strict Clippy and a standalone `x86_64-unknown-none` library build exited 0. Added fixtures cover ring and request overlap, adjacency, aperture bounds, exact release ownership and poisoned state. See `target/bnix/platform/p409-tests.log`. No DMA mapping or MMIO was performed.

## P-410 VirtIO PCI block initialization adapter

- Base `2f18ecd`. `crates/bnix-virtio-pci/src/block.rs` joins the validated common and device BAR locations to the existing VirtIO block configuration trait. It accepts only block endpoint IDs and validates register widths and ranges before access. An abstract, exclusive BAR bus provides ordered native byte and little-endian dword operations.
- Each block snapshot brackets the requested fields with the configuration generation. It reads capacity as two dwords, touches only negotiated optional fields, and retries only within the caller's explicit budget. Bounds are checked before any device configuration read.
- Three new fixtures cover the exact bus sequence from PCI snapshot to DRIVER_OK, notification offset calculation, changing and unstable generations, optional-field bounds, and non-block endpoints. All thirteen VirtIO PCI host tests, formatting, strict host Clippy and the freestanding build exited 0 under Rust 1.88.0 on WSL2. Logs are in `target/bnix/platform/p410-tests.log`.
- [OASIS VirtIO 1.2](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html), sections 2.5, 4.1.2–4.1.4 and 5.2.4, defines the read protocol. Only a host bus model was used. The manifest adds a path dependency on `bnix-virtio-block`. The lead owns the workspace lockfile update. Native mapping, real PCI config and MMIO access, DMA, and storage QEMU tests remain separate.

## P-411 VirtIO PCI split queue setup

- `crates/bnix-virtio-pci/src/block.rs` configures block request queue zero through the abstract BAR bus after the existing initializer observes reset and feature acceptance. It verifies the queue is disabled, validates the descriptor and ring ranges, writes the selected size and three pairs of little-endian address dwords, checks their readback, verifies the notification offset, then enables the queue and checks its readback before the initializer sets DRIVER_OK.
- The descriptor tracker and validated notification write plan are returned together. The DMA owner must initialize the ring memory and retain it on any setup or transport failure until reset is acknowledged. No notifications, native MMIO, DMA mapping, or device access occurred.
- All fifteen VirtIO PCI host tests, formatting, strict Clippy and the standalone `x86_64-unknown-none` build exited 0 on WSL2 with Rust 1.88.0. Two new fixtures cover the exact bus sequence, high address dwords, wrong size, overlapping rings, invalid notification offset, and dropped address or enable writes. Initial compilation exposed consumed generic register accessors and a missing existing bus accessor. After correcting those issues, all checks passed. See `target/bnix/platform/p411-tests.log`.
- Reference [OASIS VirtIO 1.2](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html), sections 3.1, 4.1.3, 4.1.4.3 and 4.1.5.1.

## P-412 bounded synchronous VirtIO block read

- `crates/bnix-virtio-pci/src/read.rs` combines block range and destination validation, confirmed PCI initialization, a single reusable split-queue lane, an initialized request header and status byte, release-ordered publication, and a typed 16-bit notification. The call polls an explicit maximum number of acquire-ordered used indices. It checks the completion head, status, byte count and ready state before copying data.
- Explicit device I/O or unsupported-operation completions release the request. A timeout, wrong head, malformed completion or ambiguous transport error prevents further reads until the owner resets the device. The DMA owner must keep the buffers alive until completion or acknowledged reset. Real DMA ordering and the exact operations declared by `RequestBus` are responsibilities of the future native adapter.
- All eighteen VirtIO PCI host tests, formatting, strict Clippy and standalone `x86_64-unknown-none` build exited 0 with Rust 1.88.0 under WSL2. Three new fixtures cover exact native-wire sequence through a fake bus, bounded delay and timeout, wrong head, short device completion, notification failure, retry after acknowledged I/O error, unchanged output on failed reads, and data-copy ordering. See `target/bnix/platform/p412-tests.log`. No live PCI, DMA or QEMU storage access occurred.

## P-414 firmware PCI BAR assignment decoding

- `crates/bnix-virtio-pci/src/bar.rs` decodes the six type-0 BAR dwords in a configuration snapshot. It identifies 32- and 64-bit memory assignments, port I/O, unassigned entries, and 64-bit continuation slots. A missing continuation, malformed header, or unsupported legacy or reserved encoding fails discovery.
- A decoded base carries no size or access rights. The aperture helper separately checks an authoritative extent and resource window for alignment, checked exclusive end, and address-width bounds. The MMIO owner still determines permissions and cache policy. No configuration sizing writes are performed.
- On WSL2 with Rust 1.88.0, formatting, all 21 VirtIO PCI host tests, strict Clippy and the standalone `x86_64-unknown-none` build exited 0. Three new tests cover exact decoding, continuation handling, unassigned and malformed layouts, the 32-bit exclusive boundary and 64-bit wraparound. See `target/bnix/platform/p414-tests.log`. No live BAR access or MMIO occurred.
- The assignment encoding is documented in the [Intel PCI configuration example](https://www.intel.com/content/dam/doc/datasheet/82551it-fast-ethernet-pci-controller-datasheet.pdf#page=52). The next dependency is a kernel-owned trusted resource window and separately established BAR size, followed by supervisor-only MMIO mapping after the page-table work is ready.

## P-415 reversible BAR sizing for the injected VM fixture

- `crates/bnix-virtio-pci/src/bar.rs` verifies a stable BAR snapshot, refuses preexisting bus mastering, disables address decode, sizes assigned 32- and 64-bit memory BAR masks, and restores and reads back both halves before re-enabling original command bits. A failed BAR restoration leaves decoding disabled. Invalid masks still run through verified cleanup. Sizing reports extents rather than mapping rights.
- The VM-only adapter in `kernel/src/drivers/pci.rs` targets only the exclusive single-BSP q35 modern block fixture at `00:06.0/1af4:1042`. It writes Command with a 16-bit access that preserves write-one-to-clear Status. An absent fixture returns before configuration writes. The caller must ensure neither firmware nor another kernel driver owns the fixture. There is no MMIO or DMA.
- All 24 VirtIO PCI host tests, formatting, strict Clippy, standalone library build and native x86-64 port-instruction compile exited 0 under Rust 1.88.0 on WSL2. See `target/bnix/platform/p415-tests.log`. Live guest validation is pending lead integration.
- Reference [PCI Express 4.0 Base Specification, BAR sizing](https://www.pedestrian.com.cn/_downloads/d2f2495e73c44b8c3a8dfd4c399f50f0/PCIE_V4.0.pdf#page=703). The next dependency is an authorized resource window, followed by verified supervisor-only UC mapping of the fixture regions.

## P-416 late-added PCI fixture sizing

- The firmware-attached P-415 fixture failed safely in QEMU because OVMF had enabled bus mastering. The P-415 refusal remains active. The new test starts with an empty dedicated q35 root port, confirms that its downstream function is absent, emits READY, and waits up to 1,000 PIT ticks for the host's QMP insertion.
- Fresh sizing requires unassigned BARs, disabled address decoding and disabled bus mastering. It measures 32- and 64-bit memory BAR masks, skips unimplemented words and port I/O BARs, and restores every original dword before confirming command state. Its output carries only BAR sizes and widths. It never assigns a base or accesses MMIO or DMA.
- All 26 locked VirtIO PCI host tests, formatting, strict Clippy and the freestanding build and port/timer compile passed on WSL2 with Rust 1.88.0. See `target/bnix/platform/p416-tests.log`. Guest results still depend on QMP integration. The P-410 lockfile-only repair at `926520e` passed the complete host CI step from an exact Git archive. See `target/bnix/platform/platform-lock-ci.log`.

## P-417 firmware PCI bridge memory windows

- `crates/bnix-virtio-pci/src/bridge.rs` decodes the type-1 non-prefetchable and prefetchable forwarding windows. It checks header/class, reserved and mismatched width encodings, 64-bit upper dwords, 1 MiB granularity, closed-window ordering and exclusive-end overflow. Command.Memory Space controls active forwarding independently. A decoded window alone does not establish a resource claim or mapping authority.
- Host-only QMP/qtest against QEMU 8.2.2 and OVMF observed firmware program both 1 MiB windows on an empty `pcie-root-port,bus=pcie.0,addr=0x6,slot=6,chassis=6,bus-reserve=1,mem-reserve=1M,pref64-reserve=1M`. Observed values were `0x80000000..0x80100000` and `0xc000000000..0xc000100000`, with Command.Memory Space enabled. These addresses are sample evidence. Future placement must decode each execution's actual configuration.
- The zero-reserve control closed the non-prefetchable window while OVMF retained a default 512 MiB prefetchable window. Omitting reservation flags also produced firmware defaults. Use the closed non-prefetchable window for a negative fixture. Both host scenarios subsequently observed the newly inserted endpoint with disabled decode/BME and unassigned BARs. See `target/bnix/platform/p417-host-preflight.log`.
- All 29 locked PCI host tests, formatting, strict Clippy, and the freestanding build exited 0 on WSL2 Rust 1.88.0. See `target/bnix/platform/p417-tests.log`. Reference [Intel bridge memory window register layout](https://www.intel.com/content/dam/doc/datasheet/e8500-chipset-north-bridge-datasheet.pdf#page=97). No kernel assignment, MMIO mapping, or runner change is part of this slice.

## P-418 reversible PCI BAR placement in bridge windows

- `crates/bnix-virtio-pci/src/bar/assignment.rs` validates the complete plan before writes. Fresh size metadata includes the memory prefetch attribute. Placements are naturally aligned, largest first per exclusive bridge window, and checked for representable exclusive bounds and 32-bit width. A closed, overlapping or insufficient window returns an error without assignment writes.
- The isolated native fixture reads the root port's windows, sizes the late-added endpoint, verifies temporary 32- and 64-bit BAR programming, and restores original BAR dwords with readback. Device decoder and bus mastering stay disabled. The negative profile closes the non-prefetchable window. It reports a checked refusal after sizing restoration, with no assignment writes.
- All 32 locked PCI host tests, strict Clippy, formatting, lockfile metadata, bare-metal crate build and native port/timer compilation exited 0 under WSL2 Rust 1.88.0. See `target/bnix/platform/p418-tests.log`. Three new fixtures verify aligned non-overlapping placements, window errors and restoration after a partial 64-bit programming failure. Guest results await lead integration.
- Placements are numeric evidence only. This transaction leaves no persistent assignment, CPU mapping, DMA ownership, or device activation.

## P-419 scoped VirtIO common configuration MMIO

- Portable checkpoint `e9d65ed` adds a reversible BAR lease with a temporary Memory Space Enable scope and a bounded common-register probe. The probe checks reset state, queue zero and its disabled state, reads feature page one, then restores the previous feature selector and confirms device reset. All 35 locked PCI host tests, strict Clippy, formatting, locked metadata and the `x86_64-unknown-none` build exited 0 under WSL2 Rust 1.88.0. See `target/bnix/platform/p419-portable-tests.log`.
- `kernel/src/drivers/pci.rs` shares the bounded q35 late-insertion gate and reads the complete conventional PCI configuration snapshot. `kernel/src/drivers/pci_mmio.rs` admits the common register page only inside the verified BAR and bridge window. The dedicated mapper independently checks firmware memory ownership, address width, alias exclusion and supervisor UC/NX permissions. Decode is enabled only for the typed volatile register scope. Revocation verifies decode is off before reclaiming the mapping, then the outer PCI transaction restores the original BARs. The driver checks frame-count equality and never enables bus mastering or DRIVER_OK.
- On WSL2 Rust 1.88.0, a combined scratch tree based on runner `2d9ff6f` and kernel mapper `0eb9f48` passed strict kernel VM-test Clippy and `cargo xtask test --suite virtio-mmio`. Actual q35 OVMF used two reserved 1 MiB bridge windows and QMP late insertion of modern VirtIO block with queue size 8. Guest exit 33 in 2.75 seconds confirmed the `BNIX_VIRTIO_MMIO` marker. ISO SHA-256 was `abec689175e35dcf3b081596d1068614c8644aa523b77412d5fabb684d843583`. See `target/bnix/platform/p419-native-tests.log`. Main integration and the full milestone gate remain lead-owned.
- Next, establish explicit DMA frame ownership and reset quarantine before wiring an actual read from a deterministic, disposable block fixture. P-419 performs no sector reads and retains no device or mapping ownership after return.

## P-420 read-only queue activation preparation

- Portable PCI code now opens MEM/BME with INTx disabled only within an exclusive callback. It restores exact Command before allowing BAR restoration and fails closed if Command restoration does not read back. The caller owns DMA initialization, reset, quarantine and MSI/MSI-X exclusion. The reader can require negotiated read-only media before configuring any queue. It supports bounded reset acknowledgement after init or I/O failure.
- All 37 locked PCI tests, strict host Clippy, locked offline metadata and the freestanding crate build exited 0 on WSL2 Rust 1.88.0. Cases verify no BAR writes under failed Command restoration, refusal before queue programming for writable media, actual synthetic payload delivery and bounded reset failure. See `target/bnix/platform/p420-portable-tests.log`.
- A host QMP/qtest preflight with QEMU 8.2.2 and OVMF exit 0 observed four distinct pages in the freshly added function's unassigned BAR4. Common, ISR, device and notification were at offsets 0, 0x1000, 0x2000 and 0x3000. The polling fixture uses common, device and notification and will discover them dynamically. See `target/bnix/platform/p420-host-preflight.log`.
- The native transport slice needs the lead-owned grouped mapper and pinned DMA32 token before its isolated fixture can safely run. No sector has been read by a native guest in this checkpoint.

## P-420 native disposable read

- `kernel/src/drivers/pci_read.rs` checks interrupt modes, derives the three capability pages from the live PCI snapshot and reversible BAR placement, and maps the common, device and notification regions using the lead-owned grouped UC/NX mapping. The device must start reset, negotiate read-only media, and report the expected geometry before the probe can submit a read. The fixture asserts all 512 bytes from LBA 7.
- `kernel/src/drivers/pci_read_queue.rs` uses one owned zeroed DMA32 frame containing disjoint descriptor, available, used, header, status and payload spans. Its aligned index operations surround the request with release/acquire ordering. Read completion is bounded and uses the portable descriptor and completion validation. No storage command other than read is supported.
- Device reset acknowledgement and exact Command readback precede grouped MMIO revocation, BAR restoration and DMA frame reclamation. An ambiguous reset or Command failure quarantines the frame and halts the probe. Read errors after verified reset still reclaim the frame. The guest verifies no net frame loss before the success marker.
- Combined scratch from exact runner `ef79a17` with its mapper dependency `e27ba39` passed strict VM-test kernel Clippy and `cargo xtask test --suite virtio-read`. Actual q35/OVMF late insertion with one BSP, two 1 MiB bridge windows, eight queue entries and a disposable read-only 2 MiB image passed with exit 33 in 3.22 seconds. Empty slot passed with exit 33 in 5.61 seconds. ISO SHA-256 was `05814f00d02385235f3264b8bf126b7042634cd5d82480d7811ac12580be4c94`. See `target/bnix/platform/p420-native-tests.log`. These results leave the main regression gate to the lead.
- Continued M4 work should exercise repeated bounded reads through the existing read-only block-device contract against a disposable GPT image. This probe has no production driver registration, general storage stack, filesystem, or IOMMU support.

## P-421 GPT discovery through native VirtIO

- The existing exclusive read-only queue now runs bounded sector or GPT workloads with one shared DMA, reset, Command readback, MMIO revocation and BAR restoration path. `kernel/src/drivers/pci_read_gpt.rs` implements the existing `BlockDevice` trait by splitting bounded exact reads into 512-byte requests over one VirtIO split queue. Its two 16 KiB scratch buffers are fallibly allocated from the initialized kernel heap.
- The GPT workload checks both copies through `bnix-gpt`. The fixture requires the expected disk GUID and usable span, confirms the single entry's type, identity, attributes and extent, then uses `PartitionDevice` to reject an out-of-bounds read and verify every byte of relative LBA 7. Alternate profiles require backup-only selection after primary header CRC damage or rejection after both CRCs fail. The markers include expected physical read counts of 67, 35 and 2 and are emitted only after verified teardown.
- Combined scratch based on the accepted P-420 integration `79cc6dd` passed locked offline metadata, strict kernel VM-test Clippy and 49 locked host tests (12 GPT and 37 PCI VirtIO). The scratch added the VM-only GPT dependency and regenerated its lock offline. See `target/bnix/platform/p421-host-tests.log`. Kernel manifest, lock and independent host-generated disposable images are lead-owned. Guest profile verification is pending runner integration at this checkpoint.

### Independent P-421 QEMU replay

- WSL2 reran strict VM-test Clippy and all 49 host tests from the combined scratch. Three independently generated Python `struct`, `uuid` and `zlib` GPT images then booted as disposable read-only VirtIO fixtures through the existing one-BSP q35/OVMF QMP runner. All guests exited 33 and emitted the exact cleanup and outcome markers. Matching copies completed 67 physical reads in 2.70 s. Primary header CRC damage selected backup after 35 reads in 2.91 s. Damage to both header CRCs rejected both copies after 2 reads in 2.73 s.
- The original P-420 sector and empty-slot profiles were replayed on the same source. Both passed with guest exit 33 in 3.79 s and 5.49 s. Scratch script and aggregate output are `target/bnix/platform/p421-compile.sh` and `target/bnix/platform/p421-independent-qemu.log`. The `p421-{matched,backup,reject}.serial.log` files preserve the guest evidence.
- The lead's exact `virtio-gpt` automation and milestone regression remain separate integration checks. P-421 leaves the queue scoped to one probe and adds no VFS registration or writable storage. The next storage work is the smallest stable read-only device/partition registry or root-backend contract agreed by the lead.

## P-422 read-only FAT32 ESP access

- `crates/bnix-fat32/` provides an independent allocation-free, `no_std` and unsafe-free reader over the existing `bnix_gpt::block::BlockDevice` contract. It accepts a uniquely borrowed, stable partition view and caller-owned scratch, output and nonzero traversal budgets.
- The layout checks the FAT32 boot record, logical sector and cluster size, reserved area, selected or mirrored FAT extent, data boundaries, cluster count and root cluster before deriving an address. It follows checked cluster links with bounded, constant-space cycle detection and compares mirrored entries as used. Reads enforce exact transfer lengths and expose only the declared bytes of a short-name root file. The caller discards output after an error that may have copied a prefix.
- WSL2 Rust 1.88.0 standalone pinned workspace passed formatting, locked metadata, all six new filesystem and 12 existing GPT host tests, strict host and freestanding Clippy and the `x86_64-unknown-none` build. A read-only host interop example opened a disposable `sgdisk` GPT image containing an independently `mformat`-formatted ESP and an `mcopy`-installed payload. GPT copies matched, all 73,123 file bytes matched and the complete image SHA-256 stayed identical. See local `target/bnix/platform/p422-{host-tests,interop}.log` and `p422-check.sh`.
- The supported format is FAT32 revision 0 with 512 to 4096 byte sectors, up to 32 KiB clusters, one active or up to two mirrored FATs, and ASCII 8.3 root aliases. Long-name reconstruction, subdirectory traversal, device registration, repair, crash consistency and filesystem writes remain future work. This slice supplies an ESP-compatible reader. The persistent root filesystem format remains an ADR decision under the M4 specification.
- Reference for the BPB, FAT entry encodings, cluster count and short directory entry layout. [Microsoft FAT32 File System Specification v1.03](https://cscie92.dce.harvard.edu/fall2025/Microsoft%20Extensible%20Firmware%20Initiative%20FAT32%20File%20System%20Specification%2C%20Version%201.03%2C%2020001206.pdf)

## P-423 native FAT32 ESP probe

- `kernel/src/drivers/pci_read_blocks.rs` shares the existing bounded sector adapter and GPT scratch allocation across storage probes. The old sector and GPT paths retain their 4,096-block geometry checks and serial verdicts. The FAT32 workload admits only its separate 73,728-block fixture and a single ESP at LBAs 2048 through 71679 after matched GPT validation.
- `kernel/src/drivers/pci_read_fat32.rs` uses `PartitionDevice` and the portable FAT32 reader over the live read-only VirtIO queue. The valid profile checks all 1,101 bytes of a three-cluster file and an untouched output tail. The corrupt profile requires a FAT mirror disagreement at the first data cluster and checks that the entire output buffer is untouched. Both markers are emitted only after the existing reset, PCI Command, BAR, MMIO and DMA teardown checks.
- Combined scratch on `c794bc6` with a scratch-only optional dependency, lock and dispatch passed strict VM-test kernel Clippy and all 55 FAT32, GPT and VirtIO PCI host tests. Independent `sgdisk` GPT images containing Python-built FAT structures were attached over QMP to one-BSP q35/OVMF. Both guests exited 33. Valid read took 4.09 s and the mirror-corruption test took 3.26 s. Byte comparisons confirmed neither attached image changed.
- In the same combined scratch, `cargo xtask test --suite virtio-read` and `cargo xtask test --suite virtio-gpt` retained all five expected exit-33 sector and GPT cases. See local `target/bnix/platform/p423-independent-qemu.log`, `p423-{valid,corrupt}.serial.log` and `p423-check.sh`. The lead owns the exact integrated manifest, lock, dispatch and test runner. Before publication the specialist branch needs the integrated dependency for VM-test compilation.
- This validates a temporary read-only ESP path. Persistent mounts, namespace and permission enforcement, and filesystem writes remain outside the probe.
