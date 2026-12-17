# Native package manifest version 1

This format validates metadata for the experimental M7 package service. Authentication, archive decoding, authorization, installation, updates, and rollback have separate gates. A valid manifest supplies claims, including the requested installation scope. It grants no rights.

## Encoding

Use UTF-8 without a byte-order mark. Lines end in LF, including the final line. Use exactly one ASCII tab between columns. Blank records, extra columns, and unknown fields are rejected. Header fields are mandatory and appear in this order. The example shows a native app and uses a sample digest.

```text
BNIX-PACKAGE	1
id	org.bnix.sample
version	1.2.3
arch	x86_64
kind	app
scope	user
min-os	2.0.0
title	Sample
description	Sample native app
publisher	B-nix
category	utilities
license	Proprietary label
entry	bin/sample
icon	-
file	bin/sample	exec	12	0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
```

IDs and categories are lowercase ASCII tokens of up to 64 bytes. Dotted segments start with a lowercase letter and permit lowercase letters, digits, and hyphens. A segment cannot end in a hyphen. The architecture is explicitly `x86_64`. Package kinds are `app`, `service` and `library`. Requested scopes are `user` and `system`. Trusted deployment policy independently decides whether to grant scope. The minimum OS field records a version for later compatibility checks.

Versions are stable numeric `major.minor.patch` triplets. Components are decimal `u32` values without redundant leading zeroes. Numeric ordering applies. Prereleases, build metadata and version ranges are outside this version of the format.

Titles and publishers allow up to 96 UTF-8 bytes. Descriptions allow 512 bytes. The license field is a descriptive label of up to 96 bytes. The parser does not validate SPDX expressions or the publisher's authority. Text fields are nonempty and exclude control characters and surrounding whitespace.

Apps and services require a relative `entry` path naming a nonempty executable file. Libraries use `-` for entry. An optional `icon` references a nonempty data file or uses `-`.

## Records

After the header, emit zero or more locale records, zero or more dependency records, and one or more file records. Sort each group by its first value in increasing byte order. Duplicate keys and changes to group order are rejected.

| Record | Columns after the record name |
| --- | --- |
| `locale` | Language code `en` or `uk`, localized title, localized description |
| `dep` | Package ID, exact required version |
| `file` | Relative path, `data` or `exec`, decimal byte length, lowercase SHA-256 hex digest |

Paths have slash-separated components, up to 240 bytes overall and 64 bytes per component. Components allow ASCII letters, digits, periods, hyphens and underscores. Absolute paths, empty components, dot traversal, backslashes, links, specials and file/directory name collisions are rejected. Paths are case-sensitive. The parser rejects self-dependencies. The installer must independently validate real filesystem traversal, object types, capability scope, decompression bounds and payload hashes.

Maximum manifest size is 64 KiB, with 32 dependencies and 128 files. The maximum declared length is 64 MiB per file and 256 MiB overall. SHA-256 fields represent expected file hashes. The authenticated catalog index binds original manifest bytes. The trust policy also needs to cover the archive or its payload. The parser avoids dynamic allocation and iteration yields borrowed data.

Unknown header versions, record types and unsupported values fail closed. Add a new format version when introducing a field that changes validation or execution. This format includes no installation hooks.

## Provisional uncompressed package archive version 1

This experimental container carries original v1 manifest bytes and raw payloads for a single package. Every integer uses unsigned little-endian encoding.

| Offset | Bytes | Field |
| --- | --- | --- |
| 0 | 8 | Literal ASCII `BNIXPKGA` |
| 8 | 1 | Version byte `0x01` |
| 9 | 4 | Original manifest byte length, from 1 through 65,536 |
| 13 | Manifest length | Complete manifest, including its final LF |
| 13 plus manifest length | Sum of declared file lengths | Raw file payloads concatenated in manifest `file` order |

Each file consumes exactly its declared byte length. A zero-length data file consumes no bytes and retains its manifest entry. Paths come exclusively from the manifest. The container has no separate directory entries, padding, compressed sections, or trailing bytes. The manifest's 128-file, 64 MiB per-file, and 256 MiB total payload limits apply, so the largest possible container is 13 bytes plus 64 KiB plus 256 MiB. Unknown versions, malformed manifests, truncated payloads, and trailing bytes fail validation before the reader presents any file.

`bnix_package::archive::Archive` exposes the exact borrowed manifest for catalogue verification and the exact borrowed file slices for `payload::verify`. Use `Archive::stage` with a caller-owned slice of `StagedFile` descriptors when passing the payload to that verifier. Structural parsing provides no proof of authenticity. The caller authenticates the manifest and verifies every payload digest with trusted providers against the same immutable bytes before any use. No archive extraction, persistent staging, or installation is performed by the reader.

`bnix_package::archive::encode` writes the canonical frame into a caller-owned byte buffer. The writer parses the supplied original manifest and checks exact staged paths, lengths, and SHA-256 digests with the supplied provider before making any changes to the output. The returned byte count identifies the archive prefix. Failed validation and insufficient capacity leave the buffer untouched.

For a catalog-backed check, use `Session::verify_archive` inside the scoped `Active::with_snapshot` operation. The catalogue binder retains the authenticated original manifest sequence. Supply the requested package ID and numeric version explicitly. The session requires an admitted, platform-compatible indexed release and exact equality between the archive manifest bytes and that release's authenticated bytes, then verifies the ordered payload with caller-owned scratch and the trusted SHA-256 provider. This is content verification. Dependency resolution, downgrade checks, and authorization still govern installation.

## Offline dependency planning

The resolver takes a catalog sorted by package ID and numeric version, explicit roots sorted by ID, a sorted snapshot of installed versions, and the current OS version. It accepts up to 128 catalog entries, 32 roots, 128 installed packages, and a traversal depth of 32. Each requested dependency must resolve to one exact catalog version. Multiple requested versions of one package, cycles, missing entries, unmet minimum OS versions, and downgrades fail the plan. Identical shared dependencies produce one step.

A successful plan lists catalog indices in dependency-first order. Each step identifies an install, upgrade, or unchanged installed version. This covers the requested graph. Before execution, supply the original catalog and a complete installed snapshot to the [installed graph validator](coordination/agents/04-m7-installed-graph.md). It checks the whole final scope, including unchanged consumers, exact reverse dependencies, cycles, and collisions between claimed file paths or their ancestors. The validator bounds the final state to 128 packages and 1,024 paths. The service is responsible for authenticating both snapshots and preserving the binding between the plan and its original catalog through transactional execution.

## Authenticated catalog index version 1

The catalog index binds an ordered set of package manifests to their release channels and records coverage for one requested update channel. The wire format uses UTF-8 without a byte-order mark. Each field separator is one ASCII tab (hex 09), and each line ends with one LF (hex 0A), including the final line. The grammar below uses `TAB` and `LF` to represent those bytes. Quoted tokens are literal and case-sensitive.

```text
index   = "BNIX-CATALOG" TAB "1" TAB channel TAB coverage LF
          { release }
release = "release" TAB package-id TAB version TAB channel TAB
          manifest-length TAB manifest-sha256 LF
channel = "stable" | "beta" | "development"
coverage = "complete" | "partial"
```

- The header is mandatory. Zero release rows are allowed. The entire index, including delimiters, is at most 24,576 bytes, with at most 128 release rows.
- `package-id` and `version` use the manifest grammar above. Sort rows strictly by bytewise package ID and then by the numeric version triplet. A given ID and version can appear once even when it is eligible for multiple requested channels. Rows for the same ID may carry different channels at different versions.
- `manifest-length` is the exact number of original manifest bytes, including its final LF. Encode it as unsigned ASCII decimal from 1 through 65,536 without a sign, whitespace, or leading zeroes.
- `manifest-sha256` is the SHA-256 digest of those complete original manifest bytes, as exactly 64 lowercase ASCII hexadecimal digits. Hash the original byte sequence before any normalization or reserialization.
- Unknown index versions, record names, channels, and coverage values fail closed. So do missing or extra fields, blank rows, CRLF, duplicate or unordered rows, and missing final LF.

For example, the following is a schematic index with a sample manifest length and digest. The column separators shown are literal tabs.

```text
BNIX-CATALOG	1	beta	partial
release	org.bnix.sample	1.2.3	stable	512	0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
```

### Coverage and trust

The header channel identifies the request scope for the coverage statement. Each row channel identifies the channel of one release. A Stable request admits Stable releases. Beta admits Stable and Beta. Development admits all three. Higher-channel rows may be present in an index, but the selector ignores them for a request that does not admit them. The bound snapshot rejects sessions for a request channel different from the one in its authenticated header, even when the two admission policies overlap.

`complete` asserts that the authenticated repository supplied its full candidate set for the request channel. It permits a compatible matching release to yield Current or compatible older releases to yield Ahead under the selection rules below. An empty complete index yields Unknown for an installed package. `partial` permits Available for an observed compatible newer release, or Blocked for an observed newer admitted release that fails platform checks. It cannot establish Current or Ahead.

The service must authenticate the original index bytes before trusting any release or coverage claim. The caller supplies an authenticator that verifies those exact bytes in the expected repository domain under its trusted key or pinned digest policy. The trust policy governs key selection, rotation and revocation, freshness, expiry, and rollback protection. Version 1 carries no repository ID, key ID, signature, timestamp, or sequence field. Supply and authenticate any required repository identity and freshness evidence outside the index, with the evidence bound to its original bytes. Source trust and freshness cannot be inferred from a valid digest string alone.

`bnix_package::catalog_index::bind` checks the complete manifest sequence, byte lengths and SHA-256 digests using the caller's trusted digest provider. It parses the original bytes and checks that their parsed fields match the manifest objects exposed to downstream selection. Package payload verification and authorization for installation are separate steps.

`bnix_package::catalog_index::encode` writes the canonical index from the same sorted release sequence and a trusted SHA-256 provider. It validates the source and output capacity before writing, returns the number of index bytes written, and leaves the entire output untouched on failure. It produces unsigned bytes for the repository authoring service.

## Signed catalog trust statement version 1

The catalog service can wrap a v1 index in the trust policy of `bnix_package::catalog_trust`. The signing input is the following fixed 98-byte statement. Offsets are zero-based. All integer fields are unsigned. Sign and authenticate all 98 original bytes in the expected catalog trust domain. The signature and any key identifiers are carried separately. The service enforces its permitted algorithms, repository key scope, key rotation, and revocation.

| Offset | Bytes | Signed field |
| --- | --- | --- |
| 0 | 8 | Literal ASCII `BNIXTRST` |
| 8 | 1 | Version byte `0x01` |
| 9 | 32 | Repository identity pinned by the service, as raw bytes |
| 41 | 1 | Catalog coverage channel, `0x00` Stable, `0x01` Beta, `0x02` Development |
| 42 | 8 | Nonzero catalog sequence, little-endian |
| 50 | 8 | Issuance time in UTC seconds since the Unix epoch, little-endian |
| 58 | 8 | Expiry time in UTC seconds since the Unix epoch, little-endian |
| 66 | 32 | Raw SHA-256 of the complete encoded index, including its final LF |

The statement has no delimiter, padding, or trailing bytes. The encoder is `Checkpoint::encode_statement`. It emits unsigned statement bytes for an external signer. The verifier requires the repository identity and channel requested by the service. The embedded index's coverage channel must equal the statement channel.

Issuance is inclusive and expiry is exclusive. Expiry must follow issuance and respect the service's maximum validity interval. At preparation and activation, the supplied trusted clock must show an age within the service's maximum inclusive age. Activation rejects a clock reading earlier than preparation.

### Detached signature envelope version 1

The envelope carries one detached signature for the 98 original statement bytes. It is exactly 106 bytes, with no trailing bytes or padding. The algorithm and key ID are routing fields for the verification service.

| Offset | Bytes | Field |
| --- | --- | --- |
| 0 | 8 | Literal ASCII `BNIXSIGN` |
| 8 | 1 | Version byte `0x01` |
| 9 | 1 | Algorithm byte `0x01`, plain Ed25519 as defined by RFC 8032 |
| 10 | 32 | Opaque key ID, interpreted in the configured repository scope |
| 42 | 64 | Raw detached Ed25519 signature |

Reject unknown versions, unknown algorithms, truncation, and trailing bytes. Pass the complete original statement to plain Ed25519 without prehashing it or adding an envelope prefix. [RFC 8032, Ed25519](https://www.rfc-editor.org/rfc/rfc8032.html#section-5.1)

`bnix_package::catalog_signature::prepare` validates envelope framing and passes the exact statement, expected repository and channel, key ID, algorithm, and signature bytes to the caller's verification provider. The provider must require the ID and algorithm to match a configured key authorized for that exact scope, apply key rotation and revocation policy, and verify the signature. Unknown, revoked, or incompatible keys must fail. The envelope metadata carries no trusted public key and grants no permission to try fallback keys. The existing catalogue trust policy still checks freshness, the authenticated index and the durable checkpoint before exposing the catalogue.

### Local envelope authoring and verification

On Linux or WSL, use the `catalog-envelope` example with an explicitly chosen OpenSSL 3 executable and a pinned Ed25519 public key in canonical SubjectPublicKeyInfo DER. Configure the expected repository, channel, and opaque key ID from a trusted local source. The repository and key ID arguments are 64 lowercase hexadecimal digits each. Keep signing keys with the external signer. The example never reads a private key.

The following commands assume the caller already has a canonical `statement.bin`, its exact `repo.index`, the pinned `public.der`, and an externally generated `signature.raw`. The external signer uses plain Ed25519 over the unmodified statement file. OpenSSL 3's `pkeyutl` uses `-rawin` and a regular input file for that operation. [OpenSSL 3.0 pkeyutl manual](https://docs.openssl.org/3.0/man1/openssl-pkeyutl/#ed25519-and-ed448-algorithms)

```sh
cargo run --locked --offline -p bnix-package --example catalog-envelope -- \
  wrap /usr/bin/openssl "$REPOSITORY_HEX" stable "$KEY_ID_HEX" \
  public.der statement.bin repo.index signature.raw new-envelope.bin

cargo run --locked --offline -p bnix-package --example catalog-envelope -- \
  verify /usr/bin/openssl "$REPOSITORY_HEX" stable "$KEY_ID_HEX" \
  public.der statement.bin repo.index new-envelope.bin
```

Both commands verify the detached signature, the pinned scope and the exact index digest. They reject a public key with a different algorithm encoding. The host helper accepts the canonical Ed25519 SPKI structure with absent algorithm parameters and the raw 32-byte public key. [RFC 8410, Subject Public Key Information Fields](https://www.rfc-editor.org/rfc/rfc8410.html#section-4)

`wrap` publishes a fresh envelope without replacing an existing path. The helper invokes the selected provider with private temporary input files and process-local OpenSSL configuration. It performs local artifact verification only. Full release validation, repository enrollment, freshness and rollback checks still use the scoped catalogue policy and the service's durable checkpoint.

### Durable checkpoint

The trust policy compares the complete checkpoint in the same repository and coverage channel. Sequence and issuance time cannot decrease. An equal sequence is accepted only when all signed fields match the previously accepted checkpoint. A higher sequence may skip values. The service selects bootstrap explicitly on first enrollment, with an expected absent checkpoint. Loss of a checkpoint for an existing repository requires recovery of the trust state.

The service must compare the exact prior checkpoint, or expected absence, against current durable state and make the replacement durable as one atomic operation. It acknowledges success only when both the comparison and durable replacement succeeded. An identical replacement still requires the comparison. A concurrent write, unreadable state, or persistence failure withholds the prepared snapshot. Authenticate and prepare again using the current durable checkpoint after a conflict.

The local Linux and WSL example implements the callback with an anchored private directory, an advisory lock, atomic replacement and file and directory synchronization. Its read-only commands reauthenticate the catalogue and check exact durable checkpoint equality under the lock. `offer` selects the eligible release, `verify-archive` verifies bound manifest and payload bytes, and `updates` checks the caller's installed manifests. `plan` requires complete authenticated coverage and validates the dependency order and final installation graph. `verify-plan` additionally checks the exact archive set for every install or upgrade. Each result describes the observed catalogue sequence. Installation, downloads and native persistence have separate acceptance tests. [Local catalogue checkpoint example](../crates/bnix-package/examples/catalog-checkpoint/README.md)

`Pending::activate` returns an `Active` catalogue with its checkpoint and freshness policy attached. Each `Active::with_snapshot` use supplies the current durable checkpoint and a fresh trusted UTC reading. An exact mismatch, a time regression, or expired evidence refuses access. The callback borrows the catalogue for that operation and cannot return a borrowed session or bound plan. The caller must serialize that use with checkpoint changes and revalidate live transaction state before changing installed packages.

`BoundPlan::verify_archives` returns an immutable `VerifiedPlan` scoped to the same activated callback. An admitted plan exposes the original verified manifest and file slices in dependency order. Every non-Keep step needs its exact archive, and unexpected archives refuse admission. `check_staging_capacity` uses the storage provider's nonzero allocation unit, available bytes and explicit reserve to check all new files and the reserve with checked rounding. Old payload sizes are reported separately and give no credit toward staging. The result is a sizing decision. A future writer needs an atomic reservation, revalidation and a durable transaction before applying the plan.

### Byte vector

The index bytes are `BNIX-CATALOG\t1\tbeta\tpartial\n`, with the escapes denoting a tab or LF byte. Their SHA-256 is `983c0f014c3ccf1280be3fddd6bd0de9196601f6b701b4cab02c946a2ccc169a`. The repository identity is bytes `00` through `1f` in increasing order, the channel is Beta, the sequence is 42, issuance is 1700000000, and expiry is 1700003600. The resulting 98 signing bytes are shown in hex.

```text
42 4e 49 58 54 52 53 54 01 00 01 02 03 04 05 06
07 08 09 0a 0b 0c 0d 0e 0f 10 11 12 13 14 15 16
17 18 19 1a 1b 1c 1d 1e 1f 01 2a 00 00 00 00 00
00 00 00 f1 53 65 00 00 00 00 10 ff 53 65 00 00
00 00 98 3c 0f 01 4c 3c cf 12 80 be 3f dd d6 bd
0d e9 19 66 01 f6 b7 01 b4 ca b0 2c 94 6a 2c cc
16 9a
```

## Offline update selection

The update selector uses a caller-authenticated catalog snapshot of sorted manifests, channel metadata bound to the corresponding entries, and a completeness statement for the selected channel. The catalog is limited to 128 entries. An unavailable catalog has partial coverage. Authentication of the snapshot, its completeness, and its age remains a separate responsibility.

Stable admits Stable releases. Beta admits Stable and Beta releases. Development admits all three channels. Selection considers the installed package ID and version, platform architecture, minimum OS version, and admitted channel. It chooses the highest compatible version strictly newer than the installed version. A partial snapshot can supply an available update, with the result limited to the visible entries.

If no compatible update is available, a newer admitted release blocked by platform requirements yields Blocked. Current requires complete evidence and an exact compatible installed version among the admitted releases. Ahead requires complete evidence that compatible catalog versions are all older, with no newer admitted blocked candidate. Missing or incomplete evidence otherwise yields Unknown.

An available selection becomes an offline update plan only after rechecking the installed snapshot and rerunning selection under the current catalog and target policy. Exact dependency resolution then yields ordered actions. All selected dependencies must follow the same channel and target restrictions, and downgrades are refused. The update service must authenticate content, run the installed graph validator, and revalidate state before transactional activation.

## Store snapshots

The Store reads bounded caller-supplied catalog offers and installed manifests. Catalog rows expose availability, including offline, incompatible, and policy-blocked offers. Installed rows remain visible without a corresponding offer. Updates displays strictly newer service-selected offers. The application detail view reuses the same manifest localization as browsing. Search accepts English or Ukrainian text, uses Unicode lowercase in the localized view, and falls back to the default manifest title and description when a translation is missing. Sorting uses lowercase code point order and package ID as the tie break.

The package service must select offers with the update policy before presenting them to the Store. It owns catalog authentication, installation state, screenshot metadata, release notes, and permitted actions. There is no live Store service behind these models yet.

The [offline check scheduler](coordination/agents/04-m7-check-schedule.md) accepts explicit monotonic time, an automatic check interval or manual policy, and caller-reported outcomes. Each check has a session-scoped ticket. Stale and duplicate results cannot advance the scheduler. The native transport and authorization adapters remain separate.

The [separate presentation format](coordination/agents/04-m7-presentation.md) binds release notes and screenshot metadata to the authenticated package ID, version and channel. Screenshot dimensions, content hash and size are declarations to be checked by the asset loader before rendering. The host Store command reads manifest metadata from explicit local inputs and labels the resulting preview as offline.

Use the [immutable catalog snapshot adapter](coordination/agents/04-m7-catalog-snapshot.md) to expose plan steps as borrowed release references. A selection or validated plan stays tied to its original catalog and installed scope. The adapter accepts authentication as a caller prerequisite.

The [package transaction state model](coordination/agents/04-m7-package-transaction.md) binds receipts to a nonreused operation and phase. An uncertain commit moves to explicit reconciliation before commit or rollback is acknowledged. Service adapters own receipt authentication, replay-safe work, durable state and proof of actual activation.

The [payload verifier](coordination/agents/04-m7-payload.md) preflights path completeness, order, and exact lengths, then checks digests using the service's supplied SHA-256 implementation. Its result borrows the exact checked payload slices. Production storage must preserve that byte identity through staging and activation.

## Verification

Using the pinned toolchain, run `cargo test --locked -p bnix-package`, `cargo clippy --locked -p bnix-package --all-targets -- -D warnings` and `cargo build --locked -p bnix-package --target x86_64-unknown-none`. These checks exercise the portable metadata and payload formats. Native package installation and the M7 acceptance matrix remain open.
