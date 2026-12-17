# 05 Apps live preview handoff

## A-527 Interactive host app panels

The `codex/team-apps-preview` checkpoint starts from `3103282`. The isolated app module drives four host preview panels. Files validates and filters an explicit read-only fixture directory and provides file content previews. Terminal uses the existing decoder, viewport and command history, and only interprets local help, echo and clear commands. Settings uses the staged portable panel with a canonical in-memory acknowledgement; an applied theme is available to the host preview owner. Store browses parsed local package manifests and installed records without installation. App status labels identify preview or fixture behavior.

Pinned Rust 1.88.0 under WSL2 formatted the module and ran three host tests with a disposable harness implementing the agreed `App` and `Ui` interface. Strict Clippy passed and a host run exercised drawing all four panels against viewport geometry assertions. Cargo ran `--locked --offline` using the fixture lockfile. See `target/apps-a527/validation.log`. The integration owner must enroll the existing Files, Terminal and Settings dependencies in xtask and verify the actual host event loop. Native app launch, storage, persistence and compositor integration remain pending.
