# M4 ordinary nested-general guest integration handoff

Base: specialist 4895edf and exact lead 4b9e440 (ordinary merge 67983b3). Branch: `codex/m4-dec20-nested-general-integration`. Adapter/runner source 96efb3823dfbdfd57a3b67f6b91914853509864e.

The explicit tag-0x3d device selector now reaches the existing ordinary native mount with a distinct `WriteMode::NestedGeneral`. This mode authorizes canonical nested regular-file open, streaming write, empty-file creation and unlink using the portable exact checkpoint owner. Rename and directory creation/removal remain unsupported. A pre-backend path gate rejects writable opens, create and unlink outside direct regular-file children of the canonical docs/notes parent; read-only opens are unaffected. Existing tag-0x3b and 0x3c strict modes retain their operation restrictions.

The private storage-probe shell commands are `rw-nested-general` and `rw-nested-general-refused`. The writable workload creates and observes the empty regular file docs/notes/created, refuses duplicate and directory creation, verifies EOF, writes the six-byte nested patch at offset 510 through the existing report descriptor and checks a separate peer cursor and sibling data. It reopens created, refuses unlink while the descriptor is live, refuses rmdir, closes it, unlinks it and verifies absence. The private probe first verifies EOPNOTSUPP for writable sibling and ancestor opens, creation outside the notes parent, and sibling/ancestor unlink. Expected ownership evidence: five successful persistent opens, 23 persistent read bytes, six persistent written bytes. The fresh readonly workload verifies the complete patched report and sibling, reports created absent, rejects attempted mutation and uses the normal shell cat path. Expected ownership evidence: three persistent opens and 1205 persistent read bytes. The stock shell regression requires both private commands to be unknown.

The explicit suite is `cargo xtask test --suite storage-native-nested-service`. It builds normal storage-write and read-only profiles, prepares only uniquely created disposable regular-file images, runs the commit/reopen/readonly-refusal cases separately on qemu64 and max, requires exact markers and owner accounting, and compares complete raw images after every run. The independent host encoder assembles the known writes for generations 13, 14 and 15 using the checked record codecs without using filesystem allocation or mutation planners. The initial raw image and complete published image match the independently supplied QA SHA-256 digests:

- Initial: d2d4eacc1b48e50c995896a1b93289e70f156585402233968726c5d4cc5331e3
- Published: 6ff145a4f33015e669430881d9f26e35e26c8f2bb6570772e1fc9fe2d645f085

Actual checks on the adapter source:

- `cargo test --locked --offline -p xtask general_oracle_matches_independent_exact_image_hashes -- --nocapture` exit 0, both hashes matched by a diskless host test using sha256sum.
- `cargo clippy --locked --offline -p xtask --all-targets -- -D warnings` exit 0.
- Strict target Clippy for kernel storage-write-service with explicit q35-rootfs-native-nested-v1, storage-service with q35-rootfs-native-nested-reopen-v1, and vm-test all exit 0.
- `cargo clippy --locked --offline -p bnix-shell --target x86_64-unknown-none --features storage-probe -- -D warnings` exit 0.
- Rustfmt and Git diff --check passed for the scoped files.

The oracle test log is in ignored `target/bnix/native-root-service/native-nested-integration-oracle.log`. Prior portable source has 141 passing RootFS tests and the exact 17-write/six-FLUSH trace. No QEMU runs or CI edits were performed in this specialist integration cycle. The actual native suite, stock shell regression, and any integrated hardware timing or lifecycle findings remain lead-owned. Release the exclusive guest window only after coordination.

The subsequent mutable-path scope follow-up was formatted and passed Git diff --check after the exclusive guest window transferred to the kernel agent. Its exact target compile and native negative/positive checks remain pending lead verification.
