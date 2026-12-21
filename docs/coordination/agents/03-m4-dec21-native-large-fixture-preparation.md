# M4 scoped large-file disposable media preparation

Base `94d6fd480f62b1f9fb74f634ba5e896687db4b03`. The prior independent tag `0x42` oracle (`06fb1ca`) and native 1,984-block HeapGuard adoption are integrated. The existing ordinary tag `0x40` device policy still admits only its original 600-byte file and exact fixture. This narrow host step does not enroll tag `0x42` in the kernel, attach a device or expose new native permissions.

The existing private `Disk::create_with_geometry` constructor now accepts the exact additional 73,728-sector fixture size alongside its previously supported sizes. The host test reuses the already pinned independent `image()` and `expected_publication()` encoders. It creates an exclusive temporary directory and two uniquely named ordinary regular-file images through the real runner constructor. The test verifies actual regular-file type and 37,748,736-byte length, then checks the first file's pinned pristine hash (`dbac976f801939c167c51574d2eacdc7f59d0f0da1995cef3f6a4920c21817a0`). The actual runner full-media comparator rejects that initial image when publication is expected. Independently encoded sectors 15, 16, 17, 18 are written through the open regular file, synced with `File::sync_all`, then checkpoint slot 0 is written and synced again. A fresh readback through the runner comparator and SHA-256 confirms the exact complete published digest (`5afa179ef1313a273ac7261904451783996b6dd6874de8e9f987f349ae8b1d08`). The second separately created initial-only fixture is compared against the pristine digest and must have a distinct path. No actual QEMU or VirtIO command was submitted. This test provides real disposable host file creation and byte-oracle evidence; it does not establish native storage durability.

## Verification

Pinned WSL offline Rust 1.88.0, `CARGO_BUILD_JOBS=1`, `CARGO_INCREMENTAL=0`. All commands exit 0:

- `cargo fmt --all -- --check`
- `cargo test --locked -p xtask large_fixed_range_disposable_media_uses_pinned_whole_image_oracles -- --nocapture` — 1/1 passed in 1.79 seconds (37.76-second host build).
- `cargo clippy --locked -p xtask --all-targets -- -D warnings` — strict host lint passed in 16.76 seconds.
- `test ! -e /tmp/bnix-large-fixed-range-3566-1797869585241208750` — confirms both test-created regular files and all their exclusively created directories were removed after success. Failure would retain the temporary path for diagnosis.

Exact logs are under `target/bnix/native-large-fixture-preparation/`. No QEMU, new kernel storage profile, guest deadline or native dispatch change occurred.

## Next reviewed dependency

A distinct authorized tag `0x42` kernel profile must use the existing exclusive late Q35 transport, explicit 73,728-sector disk and matched GPT/partition LBA 64–69,695, complete retained inventories and exactly the canonical `docs/notes/report` five-byte update at offset 75. Its new guard has 1,088 words per bank; four 8,704-byte requests round to 65,536 buddy bytes in the current 256 KiB arena. Actual allocation, fragmentation and cleanup must be observed. Exact metadata and large data provenance must be validated explicitly; the current small tag `0x40` policy must remain unchanged. A full fresh Ring 3 read of 32 MiB under the existing 256-byte ABI takes 131,072 calls and at least 262,144 device commands. An additional full-payload kernel admission scan, if used to preserve exact original wire identity, further increases the read budget. Use bounded progress evidence and real measured duration before proposing any dedicated host watchdog; retain current guest transport deadlines and all existing verdicts. General native writable policy is outside this fixture preparation.
