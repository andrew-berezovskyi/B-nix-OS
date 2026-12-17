# P-710 catalogue freshness and rollback

The portable `catalog_trust` policy accepts a fixed statement, its exact index bytes, and the index's release inputs. The caller supplies an authenticator implemented with its approved keys, trust domain and cryptographic provider. It also supplies a trusted SHA-256 provider and UTC time in seconds since the Unix epoch. The policy limits the statement to 98 bytes and checks its authenticated repository ID, coverage channel, sequence, validity interval, age and index digest. It then invokes the existing catalogue index binder to validate the embedded coverage channel and original manifests.

## Statement version 1

| Offset | Size | Encoding |
| --- | --- | --- |
| 0 | 8 | ASCII `BNIXTRST` |
| 8 | 1 | Version byte `01` hexadecimal |
| 9 | 32 | Repository identity assigned and pinned by the service |
| 41 | 1 | Coverage channel, 0 Stable, 1 Beta, 2 Development |
| 42 | 8 | Nonzero sequence, unsigned little-endian |
| 50 | 8 | Inclusive issuance time, unsigned little-endian UTC seconds |
| 58 | 8 | Exclusive expiry time, unsigned little-endian UTC seconds |
| 66 | 32 | Raw SHA-256 of the entire original catalog index |

The service authenticates every statement byte in the expected repository domain. Signatures and key identifiers are external. Expiry must be strictly after issuance. The service configures maximum validity and maximum accepted age. A consumer must provision authentic time and explicitly authorize first enrollment. Loss or unreadability of an existing checkpoint is a service error and requires a recovery policy.

The durable checkpoint stores all parsed fields, keyed by repository and channel. Issuance time and sequence cannot move backwards. An equal sequence permits only the same checkpoint. The prepared snapshot remains inaccessible until activation rechecks time and the caller confirms that the exact expected checkpoint was compared and the replacement durably stored as one operation. Expected absence is part of the comparison during enrollment. An identical replacement still requires comparison. The service must serialize or atomically arbitrate checkpoint writers, and recheck the active catalogue's age and identity at the eventual native transaction boundary.

## Verification

Pinned WSL formatting, locked offline metadata, all 56 package tests, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build returned exit code 0. Five new cases exercise signature-callback rejection, exact statement and index identity, malformed fields and wrong namespaces, future/expired/old time and activation regression, rollback and equivocation, persistence refusal, bootstrap races and idempotent repeats. Authentication, hashing, and persistence use test fixtures. Native key management, trusted clock provisioning, and crash-safe storage remain service work.
