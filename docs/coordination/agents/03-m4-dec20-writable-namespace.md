# M4 writable namespace owner handoff

The isolated portable work starts from `ebfbc4e9c0fa4e706ab68a8e9dfde65d5533f170`, branch `codex/m4-dec20-writable-namespace`. It composes the existing shallow RootFS namespace publisher with `WritableMount` and does not introduce an operating-system syscall or native storage adapter.

## Implemented behavior

- `WritableMount::edit_namespace` receives the trusted existing or fresh inode identity and typed rename, unlink, create, mkdir or rmdir request. Effective credentials come from the mount's registered process. The already admitted complete checkpoint, including root LBA and checksum, is compared during the existing namespace resolution before any mutation.
- A crate-private guarded entry point shares the existing `namespace_edit::apply` implementation. After root directory permission, source identity and type validation and destination absence checks, the serialized mount can inspect its own live handle table before publication. Public direct namespace operations retain the existing wire format, placement and publisher behavior.
- A committed rename updates every live handle of the exact inode only after the confirmed next generation. The name changes without replacing its inode, access mode or independent cursor. Same-name rename is unchanged. An inconsistent local handle naming the source or destination fails closed.
- Unlink and rmdir require dependent regular-file handles to be closed or their processes retired. Root permission denial precedes the live handle check. Creation requires a caller-owned fresh inode, rejects live reuse and independently protects both retained checkpoint inventories. The mount exposes shallow regular-file handles only. Recursive namespace operations and directory descriptors are outside this slice.
- The mount retains its old checkpoint and handle fields on refusal. A stale/inconclusive checkpoint or uncertain transport/publication poisons further I/O until recovery, while explicit handle closure and process retirement remain available. Directory extents and caller-provided external pins retain the existing reservation policy.
- Existing `WritableMount::write` now checks the full cached checkpoint using the existing private root scratch before invoking the range publisher. A checksum-valid substituted root with the same volume and generation cannot authorize a stale write. The preflight occurs after descriptor access and cursor arithmetic checks, and short root scratch still returns the existing scratch refusal. A stale preflight neither advances the cursor nor writes to disk.

## Actual evidence

WSL2 with pinned Rust 1.88.0 and the existing cached target ran these commands successfully:

```sh
cargo test --locked --offline -p bnix-rootfs --quiet
cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings
cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings
```

Final RootFS result is **100 passed, zero failed**. The six added cases exercise cross-process handle rebinding and permissions, denied-before-busy removal, retirement and fresh-ID constraints, mkdir/rmdir/full refusal, uncertain publication with unchanged handle fields, checksum-valid same-generation substitution for both mutators, and inconsistent live destination refusal. All prior direct namespace and file tests remain passing. The test fixtures are in-memory regular sectors and require no native block device. Exact evidence is in `C:/Users/aa200/.codex/worktrees/m4-dec20-write-at-cuts/OS/target/bnix/writable-namespace-host/final-tests.log`, `final-clippy-host.log`, and `final-clippy-free.log`.

The native ordinary scoped writable fixture still admits a single specific range-write sequence. Before integrating user namespace syscalls, extend that controlled transport authority and native adapter with independent exact image and restart oracles for each authorized operation. A trusted durable inode allocator, writable path policy, namespace interruption coverage and general production mount are separate acceptance requirements.
