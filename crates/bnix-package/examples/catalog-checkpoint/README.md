# Local catalogue checkpoint provider

This Linux/WSL example provides the compare-and-persist operation for `catalog_trust::Pending::activate`. Use a provisioned, service-owned private directory on a local Linux filesystem with support for file and directory synchronization. The directory and its parents must be trusted and stable. Every service writer for that directory must obey the same advisory lock. Supply an absolute path to the trusted util-linux `flock` executable. Use an existing checkpoint from trusted storage for normal updates. Bootstrap is explicit for first enrollment.

Each repository and coverage channel has one derived filename. The file holds the exact 98-byte canonical checkpoint statement. The provider rejects invalid lengths, malformed framing, unexpected scope, nonregular entries, and insecure directory or record permissions. Only a missing directory entry is reported as absent. The standalone `compare` command expects the caller to have already verified the proposed checkpoint. It does not verify a signature, authorize packages, or perform native activation.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  compare /usr/bin/flock "$CHECKPOINT_DIRECTORY" "$REPOSITORY_HEX" stable bootstrap accepted.bin

cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  read /usr/bin/flock "$CHECKPOINT_DIRECTORY" "$REPOSITORY_HEX" stable
```

A normal update substitutes a file containing the exact previous checkpoint for `bootstrap`. The read command writes the exact current checkpoint bytes to standard output and exits unsuccessfully if the checkpoint is unavailable.

## Verify and activate a signed catalogue

The `activate` command combines local Ed25519 verification, the exact catalog/index binder, the catalogue trust policy, and this checkpoint provider. Install the package examples with the pinned workspace build or invoke them through Cargo. Supply the trusted util-linux and OpenSSL 3 executables by absolute path, plus the pinned repository, coverage channel, key identifier, and canonical Ed25519 public key in SPKI DER.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  activate /usr/bin/flock "$CHECKPOINT_DIRECTORY" /usr/bin/openssl \
  "$REPOSITORY_HEX" stable "$KEY_ID_HEX" public.der \
  "$UTC_SECONDS" "$MAX_AGE_SECONDS" "$MAX_VALIDITY_SECONDS" resume \
  statement.bin repo.index envelope.bin stable reader.manifest
```

Use `bootstrap` only after authorized first enrollment. It requires an absent checkpoint. `resume` reads the current durable checkpoint and fails if state is missing, malformed or outside the scope. A concurrent change before publication rejects the activation through the same compare-and-persist operation.

The final arguments are up to 128 release-channel and original-manifest path pairs in exact index order. An empty index requires no pairs. The command checks the original statement signature, index digest and coverage channel, every original manifest and its digest, expiry and rollback, and reports acceptance only after the checkpoint provider confirms durability. `UTC_SECONDS` is caller-supplied UTC for this operation. For production, a trusted service must obtain the time from its clock provider and enforce the pinned key and policy. This command activates catalogue metadata. It performs no package installation.

## Query the authenticated current catalogue

The `offer` command repeats signature, expiry, index, and original-manifest
verification for the supplied catalogue. It requires that exact checkpoint to
already be current. The provider holds its anchored directory lock while
confirming checkpoint durability and choosing the offer. The command reports
the observed catalogue sequence and one of `available`, `incompatible`, or
`absent` for the requested package and target OS version. Channel and scope
come from the pinned catalogue and explicit target. The target architecture
is x86-64. An absent result describes the supplied catalogue's admitted releases.
The query leaves package and checkpoint contents unchanged.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  offer /usr/bin/flock "$CHECKPOINT_DIRECTORY" /usr/bin/openssl \
  "$REPOSITORY_HEX" stable "$KEY_ID_HEX" public.der \
  "$UTC_SECONDS" "$MAX_AGE_SECONDS" "$MAX_VALIDITY_SECONDS" \
  statement.bin repo.index envelope.bin reader user 1.0.0 stable reader.manifest
```

## Verify a local package archive

Use `verify-archive` on x86-64 Linux or WSL with an explicit package ID,
numeric release version, installation scope, and target OS version.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  verify-archive /usr/bin/flock "$CHECKPOINT_DIRECTORY" /usr/bin/openssl \
  "$REPOSITORY_HEX" stable "$KEY_ID_HEX" public.der \
  "$UTC_SECONDS" "$MAX_AGE_SECONDS" "$MAX_VALIDITY_SECONDS" \
  statement.bin repo.index envelope.bin reader 1.0.0 user 1.0.0 reader.bnpkg \
  stable reader.manifest
```

The command authenticates the catalogue before reading the archive. It reads
up to 16 MiB from a pinned regular archive file into memory and rejects a
terminal symlink or special file before opening it for I/O. Under the same
durable-checkpoint guard as `offer`, it asks the catalogue session to verify
the exact eligible release, its original manifest, and all payload file
digests from that same buffer. OpenSSL computes SHA-256 from the supplied
bytes over standard input. Success identifies the observed catalogue sequence,
package ID, version and verified payload count. The result describes the
verified bytes in this invocation. Installation, dependency resolution, and
retaining the verified bytes for execution require their own service operations.
[open(2)](https://man7.org/linux/man-pages/man2/open.2.html) ·
[openssl-dgst(1)](https://docs.openssl.org/3.0/man1/openssl-dgst/)

## Report updates for explicitly supplied installed manifests

Use `updates` on x86-64 Linux or WSL to compare exact local installed-manifest
evidence with the authenticated current catalogue. Supply the target scope and
OS version followed by a count and that many installed manifest paths, in
strictly increasing package ID order. The catalogue release-channel and
original-manifest pairs follow. The command accepts 1–128 installed regular
files, up to 64 KiB each and 2 MiB in total. It reads them only after catalogue
authentication and rejects a terminal symlink or special file before opening
it for I/O.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  updates /usr/bin/flock "$CHECKPOINT_DIRECTORY" /usr/bin/openssl \
  "$REPOSITORY_HEX" stable "$KEY_ID_HEX" public.der \
  "$UTC_SECONDS" "$MAX_AGE_SECONDS" "$MAX_VALIDITY_SECONDS" \
  statement.bin repo.index envelope.bin user 1.0.0 1 current-reader.manifest \
  stable reader.manifest
```

The report identifies the observed catalogue sequence and shows `available`,
`current`, `ahead`, `blocked`, or `unknown` for each supplied package ID and
version. An available row includes the selected release version. A matching
release in partial coverage can still report unknown. The installed evidence
is supplied by the caller. A package service must establish that it represents
the desired installed scope and resolve dependencies before any transaction.

## Plan dependencies for an exact release

Use `plan` on x86-64 Linux or WSL with the exact package ID and release
version, target scope and OS version, and complete installed evidence for the
target. Supply installed files using the same caps and ordering as `updates`.
The count `0` explicitly supplies an empty installed snapshot.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  plan /usr/bin/flock "$CHECKPOINT_DIRECTORY" /usr/bin/openssl \
  "$REPOSITORY_HEX" stable "$KEY_ID_HEX" public.der \
  "$UTC_SECONDS" "$MAX_AGE_SECONDS" "$MAX_VALIDITY_SECONDS" \
  statement.bin repo.index envelope.bin reader 1.0.0 user 1.0.0 0 \
  stable reader.manifest stable runtime.manifest
```

Planning requires complete coverage in the signed index and the exact current
durable checkpoint. The existing resolver and final installed-graph validator
check the proposed metadata changes together with unchanged packages. The
report lists dependency-ordered `install`, `keep` and `upgrade` rows for the
observed catalogue sequence. These rows describe a proposed metadata plan.
A package service separately verifies payloads, checks authorization and
applies any transaction.

## Verify all local archives required by a dependency plan

Use `verify-plan` with the same explicit root release and installed snapshot
as `plan`. Supply an archive tuple count after the installed manifest count.
After the installed manifest paths, supply the archive tuples in strictly
increasing package ID order. Each tuple has a package ID, numeric release
version and local archive path. Every install or upgrade step requires one
exact archive. Keep steps require zero archives.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  verify-plan /usr/bin/flock "$CHECKPOINT_DIRECTORY" /usr/bin/openssl \
  "$REPOSITORY_HEX" stable "$KEY_ID_HEX" public.der \
  "$UTC_SECONDS" "$MAX_AGE_SECONDS" "$MAX_VALIDITY_SECONDS" \
  statement.bin repo.index envelope.bin reader 1.0.0 user 1.0.0 0 2 \
  reader 1.0.0 reader.bnpkg runtime 1.0.0 runtime.bnpkg \
  stable reader.manifest stable runtime.manifest
```

The x86-64 Linux or WSL host command admits up to 16 pinned regular archives,
16 MiB of combined archive bytes and 128 payload files. The caller supplies
a trusted OpenSSL executable. After signature and catalogue validation,
archive bytes are read into bounded buffers. The command then holds the exact
durable checkpoint guard while resolving and validating the graph, matching
the full declared archive set, and checking the authenticated manifest and
every payload digest for each required release. The payload phase uses at
most one OpenSSL SHA-256 process per file. The report is emitted only after
every required archive passes. The report describes the bytes verified in
that invocation. A host consumer can call `BoundPlan::verify_archives` to access the original
verified payload slices in dependency order together with the exact bound
plan and installed snapshot. Keep this borrowed access within the current
`Active::with_snapshot` guard. Installation or later use needs a separate
transaction binding and authorization.

`export-plan-entry` accepts the same arguments. It writes only the exact
verified executable bytes for the requested root release to standard output
after all archives have passed. A kept release or a library without an
executable entry returns an error with no output. The command does not
resolve an output path, install or start the executable. Treat output as
complete only after a successful process exit.

After building the examples, an opt-in local end-to-end check makes an ephemeral external signing key, verifies the signed fixture, and exercises scope, time, tampering, bootstrap/resume, rollback, authenticated offers, local archive verification, and installed-version update reports, dependency plans, and exact plan archive sets. Its only generated files are in a fresh temporary directory.

```sh
cargo build --locked --offline -p bnix-package --example catalog-checkpoint --example catalog-envelope
python3 crates/bnix-package/examples/catalog-checkpoint/test-activate.py \
  target/debug/examples/catalog-checkpoint --envelope target/debug/examples/catalog-envelope \
  --openssl /usr/bin/openssl --flock /usr/bin/flock
```

## Lock and durability

The provider keeps a directory descriptor open and resolves its bounded filenames under that directory through `/proc/self/fd`. Each call separately opens the anchored directory inode and gives `flock` a duplicate of the new descriptor. Linux associates the lock with that open file description, so the parent retains the lock after the child exits and until the parent closes its guard. Separate calls have separate lock descriptions even when using one provider. [flock(2)](https://man7.org/linux/man-pages/man2/flock.2.html) · [flock(1)](https://man7.org/linux/man-pages/man1/flock.1.html)

The provider compares the exact prior checkpoint or absence while locked. It writes a fresh private regular file, synchronizes its contents, atomically renames it within the anchored directory, and synchronizes the directory before returning success. An identical candidate still requires the comparison and synchronization. If publication or synchronization returns an error, no success is acknowledged and the caller must reload the current checkpoint before proceeding. A crash before rename can leave a staging file, which is never interpreted as a checkpoint. [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html) · [fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)

An activation adapter passes the prior and candidate values from `Pending::activate` into `Store::compare_and_persist` and maps only `Ok(true)` to an activation acknowledgement. Preserve any I/O error in the service diagnostic. The standalone command proves neither native installation nor recovery after power loss.

The opt-in tests use fresh private directories on the local Linux filesystem. Run them with `BNIX_TEST_FLOCK=/usr/bin/flock cargo test --locked --offline -p bnix-package --example catalog-checkpoint -- --ignored --test-threads=1`. This isolates the test cases because a sibling test's fork can transiently retain a close-on-exec lock descriptor until exec. The competing-writers test still launches two concurrent writers within its own case.
