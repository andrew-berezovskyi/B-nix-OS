# M4 independent ordinary fixed-range image oracle

This host-only isolated branch `codex/m4-dec20-native-fixed-range-oracle`
is based on `ba93dcc09ce3cef937c89a5bc77155e92d4e69a3`, including the
verified portable mounted fixed-range writer. The new test-only oracle
in `xtask/src/vm/virtio_namespace/nested_service.rs` independently uses
the existing deterministic nested fixture generator and exact v1
encoders. It does not invoke the new range writer, allocator, driver,
or native path. The prior nested image fixtures and their individual
hashes are unchanged.

The proposed separately enrolled ordinary synthetic Q35 profile uses
distinct tag 0x40, explicit 4096x512 regular-file geometry and partition
64..=2047. It shares the existing exact tag3b fixture layout and the
initial checkpoint pair (generation 7/root 2 and generation 12/root 3).
It authorizes only a single five-byte RANGE patch at offset 75 of
`docs/notes/report` (600 bytes, inode 4, UID 1001/GID 2002, mode 0660).
The other file `sibling` retains its five guard bytes. The expected new
sector sequence relative to the partition is:
- 15: former first file sector (11) with bytes 75..80 replaced.
- 16: replacement file inode, original identity/mode/length, two
  extents 15..16 (new) and 12..13 (unchanged shared suffix).
- 17: unchanged index identities with report metadata moved to 16.
- 18: new root referencing the original directory leaf and new index.
- FLUSH, checkpoint slot 0 (generation 13/root 18), FLUSH.

The exact changed absolute sectors are 64,79,80,81,82. Every other byte,
including all original predecessor data sectors, stays unchanged.
Independently reconstructed QA full raw and logical SHA-256 values
are embedded and checked:

- Initial image b264ab35f770510066550c6885221cb4d5a691667e5f869f4093ec2bd36410f5.
- Published image c697091c0679cd54513845d27c52c0ad10f870c68f328966f3388b383d9a55cd.
- Published logical file 053a22a35f536dfe6bb847866cb0a5fb216eecf899f294b7d1403d880aa1ffaa.

The host test verifies both entire image hashes, exact changed-sector
allowlist, patched logical bytes, retained original suffix, and
decoded current/previous checkpoint identities, root/index/inode
records with their checksums. QA independently constructed the wire
bytes without this Rust fixture. Its regular-file reference artifacts
are in the independent QA worktree
`target/qa/native-fixed-range-evidence`.

Verification under pinned WSL Rust, one Cargo job and existing cache:
- `cargo test --locked --offline -p xtask nested_service` (4/4, exit 0,
  including the new oracle and three previous nested oracle tests).
- `cargo clippy --locked --offline -p xtask --all-targets -- -D warnings`
  (exit 0).
- `cargo fmt --all` (exit 0).

Logs `target/bnix/native-fixed-range-host/{oracle,clippy}.log`.
The exact oracle is test-only until native integration is authorized.
A future coordinated `q35-rootfs-nested-fixed-range-v1` and separate
`q35-rootfs-nested-fixed-range-reopen-v1` profile must retain the same
exclusive late synthetic Q35 device admission, matched identities,
dual-inventory guard and exact phase/sector byte checks. The native
adapter must restrict the writable path, content, cursor and phase to
the approved single operation, refuse other writes and namespace
operations before backend I/O, retain existing credentials, and use the
mounted fixed-range entry through the current 128-byte syscall.
Fresh read-only replay and readonly-feature refusal need actual QEMU
verdicts and full unchanged/changed image hashes. No common runner,
driver, kernel, ABI, device authority or QEMU change was made here.
