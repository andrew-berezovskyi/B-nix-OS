# 05 Apps live preview handoff

## A-527 Interactive host app panels

The `codex/team-apps-preview` checkpoint starts from `3103282`. The isolated app module drives four host preview panels. Files validates and filters an explicit read-only fixture directory and provides file content previews. Terminal uses the existing decoder, viewport and command history, and only interprets local help, echo and clear commands. Settings uses the staged portable panel with a canonical in-memory acknowledgement; an applied theme is available to the host preview owner. Store browses parsed local package manifests and installed records without installation. App status labels identify preview or fixture behavior.

Pinned Rust 1.88.0 under WSL2 formatted the module and ran three host tests with a disposable harness implementing the agreed `App` and `Ui` interface. Strict Clippy passed and a host run exercised drawing all four panels against viewport geometry assertions. Cargo ran `--locked --offline` using the fixture lockfile. See `target/apps-a527/validation.log`. The integration owner must enroll the existing Files, Terminal and Settings dependencies in xtask and verify the actual host event loop. Native app launch, storage, persistence and compositor integration remain pending.

## A-528 Store details and session appearance synchronization

Store now opens a package by its stable fixture ID after checking the current localized section and query. The detail panel shows the parsed package ID, version, category, and license and explains why installation is unavailable. Back returns to the same section and search. Search input is inactive while details are displayed. The fixture catalog remains offline.

Host appearance events update the clean Settings panel's theme, locale, and reduced-motion values while preserving the saved scale and focused row. A dirty panel retains its draft and last acknowledged values until the user applies or discards the draft. The event loop can read the last acknowledged preferences after Apply. This preview stores preferences in memory.

Under WSL2 with pinned Rust 1.88.0, rustfmt and all five locked offline harness tests passed. Strict Clippy passed. The host harness run checked panel bounds, the package information and unavailable status sent for rendering, the Back-only action on the detail panel, and the restored filtered list. See `target/apps-a528/validation.log`. Full event loop and browser verification use the integration checkout.

## A-529 Calculator, Text Editor, and Task Monitor panels

Calculator evaluates typed and keypad expressions through the bounded fixed-point calculator and reports syntax, limits, overflow, and division errors. Text Editor supports UTF-8 insertion and deletion, scalar cursor movement, line numbers, and saving and restoring a bounded snapshot in this preview session. Task Monitor uses the portable decoder and view model to sort and select three explicitly labeled sample processes. Unavailable sample metrics show N/A. No host process, file, or native telemetry access is involved.

Pinned Rust 1.88.0 on WSL2 passed rustfmt, eight locked offline app tests, and strict Clippy in a disposable host harness. Its run verified input dispatch, representative paint calls at 330 × 310 logical pixels, the evaluated result, editor save status, and visible sample and unavailable metric labels. See `target/apps-a529/checks.log`. The integration owner supplies the three extra xtask dependencies and App variants, then checks the real host event loop and visual fit.

## A-530 English and Ukrainian panel labels

Calculator, Text Editor, and Task Monitor use the current preview locale for their controls, feedback and status. Typed expressions and documents keep their original text. WSL2 Rust 1.88.0 formatting, strict Clippy and eight locked host harness tests passed. A harness run checked representative English and Ukrainian paint calls and compact 330 × 310 logical bounds. See `target/apps-a530/checks.log`. The integration checkout exercises typography and visible layout in the browser.
