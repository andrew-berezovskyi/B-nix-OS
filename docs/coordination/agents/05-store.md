# 05 Apps Store worktree handoff

## A-520 Store browsing model

The `codex/team-apps-store` branch starts from package base `b3780a8`. The `store` module in `crates/bnix-package` browses bounded caller-provided installed records and catalog offers. It accepts up to 128 entries per source with one record per package ID, a 96-byte search query, and a validated exact category selector. Name sorting folds ASCII case and breaks ties by ID. Installed includes packages with no current catalog offer. Updates lists strictly newer offers and retains the service-provided offline, incompatible or policy-blocked status when applicable. The caller is responsible for authentication, scope and which candidate to advertise. The model performs no network, installation or disk operations.

Pinned Rust 1.88.0 under WSL2 passed formatting, ten host tests (three Store cases), strict host and target Clippy and a freestanding `x86_64-unknown-none` build against the existing workspace lockfile. Every Cargo command ran with `--locked --offline` and exited zero. See `target/apps-a520/validation.log`. The next Store step is to bind the package service snapshot and authorization states, then verify genuine install, version changes and rollback in a guest once those interfaces are ready.
