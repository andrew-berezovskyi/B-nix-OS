# P-708 immutable staged package payloads

The allocation-free `bnix_package::payload::verify` accepts an authenticated manifest, a strictly path-sorted list of staged files, and a trusted SHA-256 callback. The caller must provide sealed backing storage whose contents stay immutable throughout verification and subsequent use. The staged list contains logical relative paths and complete byte slices.

The verifier bounds the list to 128 files and checks the whole path set and every byte length before hashing. Unsafe, repeated, out-of-order, missing, and extra paths fail closed. The callback hashes the exact staged slice for each manifest entry, and the verifier compares its digest against the canonical SHA-256 declaration. The verifier yields a borrowed `VerifiedPayload` only after every file passes. Each file descriptor exposes its manifest path, manifest kind, and the exact checked byte slice. The optional entry descriptor uses the original manifest entry and the same checked bytes.

The verifier uses the digest provider supplied by the caller. Its native adapter must authenticate the manifest, supply a reviewed SHA-256 implementation and use the sealed bytes directly. Reopening a pathname or substituting a different buffer loses that binding. Archive decoding, storage isolation, executable admission and durable activation remain separate service work.

## Verification

Pinned WSL returned exit code 0 for formatting, locked offline metadata, all 45 package tests, strict host and freestanding Clippy, and the locked freestanding build. Four new cases cover exact pointer binding, zero-length data, missing/extra/unsafe/unsorted/repeated paths and input capacity, short and long payloads before hashing, and mismatched digests without a partial verified result. Known-answer digests exercise the verifier boundary, and the fixture callback does not test a SHA-256 algorithm.
