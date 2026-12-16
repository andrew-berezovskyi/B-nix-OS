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

## Next step

Register the crate in the workspace and host CI during lead integration. Agree on an explicit device geometry and bounded block-read contract, then connect the parser to a disposable VirtIO block image and verify intended read-only error handling and valid partition enumeration in QEMU after the milestone gates permit integration.
