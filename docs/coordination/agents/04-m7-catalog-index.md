# P-709 authenticated catalogue index binding

The allocation-free `bnix_package::catalog_index::bind` passes the entire immutable catalogue index to a trusted authenticator. It then checks that each signed release record agrees with its supplied parsed manifest, original manifest bytes, and release channel. The original bytes are parsed again and compared with the supplied manifest. This rejects a changed public field even when the supplied original bytes are intact. A trusted SHA-256 callback receives the exact original byte slice, and the verifier compares its result with the digest in the authenticated index.

## Version 1

The index is UTF-8 with tab-separated fields and LF line endings. It fits within 24 KiB and lists at most 128 releases. The header contains `BNIX-CATALOG`, version `1`, the coverage channel, and either `complete` or `partial`. Each remaining line contains `release`, package ID, numeric version, release channel, decimal manifest length, and lowercase SHA-256. Channels are `stable`, `beta`, and `development`. Release rows are unique and sorted by package ID and version. The index must exactly match the supplied sequence, with no extra, omitted, or reordered records.

A successful result is the existing immutable `Snapshot`, pinned to the authenticated coverage channel. Requesting a session for another channel fails. Legacy snapshot construction remains available for consumers that already authenticate their inputs through another format. Native integration still needs a reviewed signature verifier, key and repository identity policy, freshness and rollback limits, a SHA-256 provider, and the existing payload and transaction checks. This format delegates signature and freshness checks to the authenticator, including any externally authenticated envelope.

## Verification

Pinned WSL formatting, locked offline metadata, all 50 package tests, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build returned exit code 0. Five new cases cover exact input slice binding and cross-channel isolation, rejected authentication, substituted manifest fields or same-length bytes, invalid entry shape and metadata, and pre-authentication index size rejection. The callbacks in these tests are deterministic fixtures for the binding contract.
