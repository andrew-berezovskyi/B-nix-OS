# Q-668 scene and catalogue index verification

Replay the exact archived revisions with Rust 1.88.0 under WSL2. In each clean archive, run locked offline Cargo metadata, workspace formatting, the package tests, strict host and x86_64-unknown-none Clippy, and the locked freestanding release build.

| Exact revision | Package | Test result |
| --- | --- | --- |
| 3dd392ade50906faed59533c4474168ff369f3e2 | bnix-render | 76 passed |
| 7a3d874d5ac825c1d76a865da989a6a630ebb4d0 | bnix-package | 50 passed |

All listed checks exited 0. Independent logs were retained under target/bnix/qa as q668-3dd392a.log and q668-7a3d874.log.

The renderer verifies the source rectangle and every alpha byte before modifying scratch pixels. A failed opacity check restores regular composition without partial copies. The fast path honors row strides and padding, translates negative layer origins into bounded offsets, and preserves source-over ordering for translucent layers above an opaque seed. Tests covered exact fallback parity, mixed channel formats, late transparency, odd stride, and strict damage boundaries.

The catalogue binder passes the exact index bytes to the caller's authenticator, reconciles canonical shape and order, re-parses the original manifest bytes, and checks their length and SHA-256 against the authenticated release row. It also pins coverage to the requested channel and rejects release substitution and malformed shape. The package service must use the binder for this index. Native signature verification, trusted key or domain policy, freshness, and the cryptographic hash provider remain separate integration requirements.
