# Desktop and UI handoff

## D-501 scalar software composition

Base `0d2d8b7`. Branch `codex/team-desktop` uses the isolated `team-desktop/OS` checkout. The commit containing this handoff carries the renderer checkpoint.

- `crates/bnix-render/Cargo.toml` defines the dependency-free crate.
- `crates/bnix-render/src/lib.rs` validates nonzero dimensions, byte pitch and the final visible row extent before borrowing slices. Scalar source-over clips signed source placement to destination bounds and the supplied damage rectangle. It accepts RGBA8888 and BGRA8888 byte orders and preserves row padding.
- `crates/bnix-render/src/tests.rs` checks exact reference pixels, nontrivial destination alpha, transparent and opaque endpoints, malformed premultiplied samples, odd pitches, short buffers, negative origins and extreme coordinates.

Composition uses encoded 8-bit samples, rounded integer source-over and no color-space conversion. A processed rectangle reports the destination coverage, which can include fully transparent pixels. Mutable borrowing provides exclusive access to the destination while composing. A future IPC adapter must establish immutable snapshots or ownership-transfer guarantees before constructing any surface from shared memory. Display mapping, device formats, damage accumulation, and native guest presentation have separate acceptance gates.

## Verification

Ubuntu WSL2 with Rust 1.88.0. The crate was copied to a disposable directory to test independently of workspace registration. Build artifacts and the full log are in the desktop worktree under `target/desktop-d501/`.

| Command | Actual result |
| --- | --- |
| `rustfmt --edition 2024 --check crates/bnix-render/src/lib.rs` | Exit 0 |
| `cargo +1.88.0 test --offline` in the standalone crate | Exit 0, 6 passed |
| `cargo +1.88.0 clippy --offline --all-targets -- -D warnings` in the standalone crate | Exit 0 |
| `cargo +1.88.0 build --offline --target x86_64-unknown-none` in the standalone crate | Exit 0 |
| `cargo +1.88.0 clippy --offline --target x86_64-unknown-none -- -D warnings` in the standalone crate | Exit 0 |

The current slice has host and bare-metal compile evidence. QEMU presentation is pending the display ownership, native rendering, and earlier milestone gates.

## Resume

1. Have the lead register the crate in the workspace and CI. From the repository root, run `cargo test --locked -p bnix-render` and `cargo build --locked -p bnix-render --target x86_64-unknown-none`.
2. Develop a bounded damage tracker with old/new bounds for moved and resized surfaces. Test disjoint, overlapping, off-screen, and capacity-limit cases.
3. When native prerequisites pass, exercise software composition through a checked Ring 3 display contract and verify guest pixels in QEMU.

## D-502 bounded damage tracking

This checkpoint follows `95a6540`. `crates/bnix-render/src/damage.rs` tracks up to 16 distinct clipped rectangles. Moving or resizing a window marks both old and new bounds. Overflow keeps the damage conservative by replacing pending rectangles with full-output coverage. Empty and off-screen rectangles are ignored, and an exact duplicate consumes no additional slot. Overlap is permitted, so a consumer must reconstruct each damaged region before blending its layers.

The D-501 standalone WSL commands were repeated against D-502 using Rust 1.88.0. Formatting, strict Clippy on both targets and the `x86_64-unknown-none` build exited 0. All 10 host tests passed, including four new checks for clipped old/new bounds, ignored positions and duplicates, overflow plus reset, and full-output invalidation. The full log and target directory are under `target/desktop-d502/` in this worktree. No guest QEMU run was performed for this host-independent slice.

Next, define an experimental GUI message framing contract with the lead and validate it in a freestanding parser before a native IPC integration. Keep user buffer ownership under the shared-memory contract.

## D-503 experimental GUI handshake framing

This checkpoint follows `d175a6c`. `crates/bnix-gui-protocol/` is a dependency-free freestanding codec for complete GUI handshake frames. The byte order is little-endian. The 16-byte header carries the four-byte `BNXG` magic, u16 framing revision 1, u16 opcode, u32 total frame byte length, and zero u32 reserved field. The receive ceiling is 4,096 bytes. Currently defined frames are exactly 20 bytes.

Experimental opcode 1 offers an inclusive minimum and maximum as two nonzero u16 values; opcode 2 accepts a nonzero u16 protocol version followed by a zero u16 reserved field. The server selects the highest common version; the client verifies the selection against its original offer. Protocol version 1 is the only current protocol. Unknown opcodes, invalid version ranges, nonzero reserved fields, and incomplete or excessive frames fail explicitly. The transport and session are responsible for message ordering, peer identity and authorization. The codec carries no pointers, device rights or syscall IDs.

Rust 1.88.0 under WSL2 passed formatting, four standalone host tests, strict Clippy for host and bare metal, and `cargo build --offline --target x86_64-unknown-none`, all with exit 0. Tests use fixed reference bytes, both version negotiation outcomes, and malformed frame mutations. The full log is `target/desktop-d503/validation.log`. Registration and CI integration remain with the lead. No transport, native guest connection or QEMU display gate is claimed.

A useful next independent surface task is to validate logical dimensions, pixel stride and checked byte budgets separately from handle ownership construction. Agree with the lead on budget policy and whether to keep it separate from experimental wire message IDs.
