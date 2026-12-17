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

Maximum manifest size is 64 KiB, with 32 dependencies and 128 files. The maximum declared length is 64 MiB per file and 256 MiB overall. SHA-256 fields represent expected file hashes. Future authenticated metadata must cover the original manifest bytes and the archive or its payload as specified by the trust policy. The parser avoids dynamic allocation and iteration yields borrowed data.

Unknown header versions, record types and unsupported values fail closed. Add a new format version when introducing a field that changes validation or execution. This format includes no installation hooks.

## Offline dependency planning

The resolver takes a catalog sorted by package ID and numeric version, explicit roots sorted by ID, a sorted snapshot of installed versions, and the current OS version. It accepts up to 128 catalog entries, 32 roots, 128 installed packages, and a traversal depth of 32. Each requested dependency must resolve to one exact catalog version. Multiple requested versions of one package, cycles, missing entries, unmet minimum OS versions, and downgrades fail the plan. Identical shared dependencies produce one step.

A successful plan lists catalog indices in dependency-first order. Each step identifies an install, upgrade, or unchanged installed version. This covers the requested graph. Before execution, supply the original catalog and a complete installed snapshot to the [installed graph validator](coordination/agents/04-m7-installed-graph.md). It checks the whole final scope, including unchanged consumers, exact reverse dependencies, cycles, and collisions between claimed file paths or their ancestors. The validator bounds the final state to 128 packages and 1,024 paths. The service is responsible for authenticating both snapshots and preserving the binding between the plan and its original catalog through transactional execution.

## Offline update selection

The update selector uses a caller-authenticated catalog snapshot of sorted manifests, channel metadata bound to the corresponding entries, and a completeness statement for the selected channel. The catalog is limited to 128 entries. An unavailable catalog has partial coverage. Authentication of the snapshot, its completeness, and its age remains a separate responsibility.

Stable admits Stable releases. Beta admits Stable and Beta releases. Development admits all three channels. Selection considers the installed package ID and version, platform architecture, minimum OS version, and admitted channel. It chooses the highest compatible version strictly newer than the installed version. A partial snapshot can supply an available update, with the result limited to the visible entries.

If no compatible update is available, a newer admitted release blocked by platform requirements yields Blocked. Current requires complete evidence and an exact compatible installed version in the selected channel. Ahead requires complete evidence that compatible catalog versions are all older, with no newer admitted blocked candidate. Missing or incomplete evidence otherwise yields Unknown.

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

Using the pinned toolchain, run `cargo test --locked -p bnix-package`, `cargo clippy --locked -p bnix-package --all-targets -- -D warnings` and `cargo build --locked -p bnix-package --target x86_64-unknown-none`. These checks exercise metadata only. Native package installation and the M7 acceptance matrix remain open.
