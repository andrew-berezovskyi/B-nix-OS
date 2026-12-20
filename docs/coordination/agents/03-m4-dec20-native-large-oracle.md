# M4 provisional ordinary 32 MiB fixed-range fixture oracle

Base `840445ba2a26b35040755a6e68e30bb79931901d`. The previous exact host binary is retained at `target/bnix/mounted-scale-acceptance-host/840445b-bnix_rootfs-test`, SHA-256 `619b62520291e414f147af2f303465f4664f9ae0285dd5e384838f91b439673a` (40,641,704 bytes).

The present ordinary fixed-range service is enrolled for tag `0x40`, a 4,096-sector disk, partition LBA 64–2,047, and an exact 600-byte nested report. A 32 MiB regular file requires 65,536 sectors for payload alone. The actual authority uses `Guard<31>` with 1,984 bits, matched GPT, exact known tree bytes and one fixed five-byte canonical operation. The existing device and permission policy cannot admit the larger case. This test-only candidate does not enroll a new device or media profile.

## Independent fixture

The provisional tag `0x42` image has 73,728 sectors of 512 bytes (36 MiB), primary and backup GPT with usable LBAs 34–73,694, partition slot one at LBA 64–69,695 (69,632 sectors), the existing synthetic GUID family, and the ordinary nested owner UID 1001/GID 2002. It uses the existing root generation-seven slot zero at relative root 2, generation-twelve slot one at root 3, the existing `docs/notes/report` and `sibling` directory/inode positions, and owner mode 0660 for report inode 4. Its immutable 32 MiB report has two reversed physical extents `[36000,68768)` and `[256,33024)` in logical order. Each half uses `(position * 17 + (position >> 9) + salt) mod 256` where position is relative to that half and salts are 0x42/0xb7 respectively. The adjacent guard sectors use 0x91, 0x92, 0x93 and 0x94. Relative sector 14 contains `guard` and the sibling is unchanged.

The independently encoded publication patches five bytes `RANGE` at logical offset 75, stages relative 15 (one copied and patched data sector), 16 (inode retaining `[36001,68768)` and `[256,33024)` after new `[15,16)`), 17 (index), 18 (root), flushes, writes checkpoint slot zero for generation 13/root 18, then flushes again. Only absolute LBAs 64 and 79–82 differ. The predecessor remains generation 12/root 3. The test constructs one disposable in-memory image, saves five small old/new sectors, restores the original, performs the actual portable canonical mounted range operation, verifies exact events, and compares the entire image to the independently encoded expected hash. Both complete inventories and a fresh named-file reader verify all 33,554,432 bytes before and after publication. No host file or block device is opened for storage.

- Initial SHA-256 `dbac976f801939c167c51574d2eacdc7f59d0f0da1995cef3f6a4920c21817a0`
- Published SHA-256 `5afa179ef1313a273ac7261904451783996b6dd6874de8e9f987f349ae8b1d08`
- Initial report CRC-32 `9c5330a8`, published CRC-32 `f7a183e7`
- Exact transport model: 5 writes, 2 flush acknowledgments, 1 checkpoint publication. The host model logs ordering; it does not establish physical persistence.

## Verification

Pinned WSL offline toolchain, `CARGO_BUILD_JOBS=1`, `CARGO_INCREMENTAL=0`. `cargo fmt --all -- --check` passed. The first focused compilation attempted private `Reader::open_path_access` and failed; corrected to the existing public read-only `open_path`. The corrected focused test passed in 3.59 seconds. After pinning the observed independent wire digests and full logical CRCs, `cargo test --locked -p xtask large_fixed_range_oracle_and_portable_publication_match_exact_bytes -- --nocapture` passed 1/1 in 4.04 seconds. `cargo clippy --locked -p xtask --all-targets -- -D warnings` passed. All logs are under `target/bnix/native-large-oracle-host/`, including the first compile failure.

## Remaining prerequisites

A separate opt-in portable heap-backed publication guard must retain the old inline API, exact phase/ownership/poison checks and bounded allocation; this geometry requires 1,088 64-bit words per bitmap (current, previous, staged and pending). Avoid large stack temporaries. Existing native block abstractions accept an explicit expected disk capacity, but the service profile, inventory geometry and prospective sector/identity checks require a separately reviewed enrollment. Keep the late exclusive Q35 endpoint, queue, DMA, credentials, canonical path and exact operation scope unchanged. Ordinary read-only Ring 3 full-file verification with the existing 256-byte capture requires 131,072 calls and at least 262,144 device commands (metadata and data). Measure actual runtime under an exclusive guest window before deciding whether a distinct host-only test budget is necessary, keeping all current guest transport deadlines unchanged. No native enrollment, kernel/driver/runner change or QEMU run occurred.
