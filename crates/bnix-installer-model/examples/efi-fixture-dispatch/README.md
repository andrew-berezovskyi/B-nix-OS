# Read-only EFI fixture approval and inventory check

This x86-64 Linux/WSL example uses a report from
`tools/installer/verify-boot-fixture.py --inventory`. It reads only the fixed
four staged EFI files and checks their exact byte lengths and SHA-256 digests
through the shared installer execution model. Supply a trusted absolute
`sha256sum` path and an explicitly created disposable regular target. The tool
opens the target only to pin and compare metadata, checks its real byte length,
and never reads or writes its contents. The caller supplies reserved bytes for
this fixture sizing scenario.

```sh
cargo build --locked --offline -p bnix-installer-model --example efi-fixture-dispatch
tool="$PWD/target/debug/examples/efi-fixture-dispatch"
fixture=$(mktemp -d)
truncate -s 128M "$fixture/copy-target.raw"
"$tool" review /usr/bin/sha256sum "$fixture/copy-target.raw" "$VERIFIED_INVENTORY" 1048576
```

Review the choices, then pass the printed `review=` value without its prefix
to the verification command. Use a trusted staged snapshot of the normal
boot tree whose payloads produced the verified inventory.

```sh
"$tool" verify /usr/bin/sha256sum "$fixture/copy-target.raw" "$VERIFIED_INVENTORY" 1048576 "$STAGED_TREE" "$REVIEW_TOKEN"
```

The review token binds the inventory bytes, reserve, target identity, capacity
and change timestamps. It carries neither user identity nor report
provenance. The caller must obtain the report from the verified fixture reader
and explicitly approve the displayed review. The harness feeds that approval
and its modeled lease into the existing wizard and inventory APIs. Only a
successful revalidation and exact byte-and-capacity check yields a local
fixture ticket. No copy executor is invoked. This does not prove a native
installation, filesystem footprint, or boot success for the target.

## Round-trip EFI fixture evidence

Use `evidence` in place of `verify` to obtain a canonical binary report after
the same checks. `inspect` validates a record from standard input, recalculates
the planned capacity and verifies the SHA-256 of the exact canonical review
input with the explicitly supplied provider.

```sh
"$tool" evidence /usr/bin/sha256sum "$fixture/copy-target.raw" "$VERIFIED_INVENTORY" 1048576 "$STAGED_TREE" "$REVIEW_TOKEN" > "$fixture/evidence.bin"
"$tool" inspect /usr/bin/sha256sum < "$fixture/evidence.bin"
```

The 336-byte v1 record starts with ASCII `BNIXEFID`, version byte `1` and seven
zero bytes. It carries six unsigned 64-bit little-endian numbers for fixture ID
and revision, capacity, reserve, required and remaining bytes. Four signed
64-bit little-endian values record modification seconds and nanoseconds then
change seconds and nanoseconds. They are followed by the 32-byte review digest
and the original 208-byte measured EFI inventory. There are no trailing
bytes. Inspection establishes report consistency. The digest does not
authenticate its source, and neither command recreates an execution ticket.

Replay against normal build artifacts with the opt-in test.

```sh
python3 crates/bnix-installer-model/examples/efi-fixture-dispatch/test-fixture.py \
  "$tool" target/release/xtask target/bnix/normal/iso --sha256sum /usr/bin/sha256sum
```
