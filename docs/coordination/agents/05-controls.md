# 05 Apps control worktree handoff

## A-521 Silver Birch progress and slider controls

The `codex/team-apps-controls` branch starts from `2080311`. The `controls::range` module in `crates/bnix-ui-theme` adds fully clipped rounded software paint recipes for determinate and indeterminate progress, and for a horizontal slider. Progress validates its completion count against a nonzero total. Indeterminate animation accepts an explicit caller phase independent of measured progress. Slider validates inclusive signed bounds and nonzero step. Keyboard changes saturate at endpoints and disabled controls ignore input. Paint uses the existing Silver Birch theme, interaction roles and focus tokens.

Pinned Rust 1.88.0 under WSL2 passed formatting, ten host tests (three added), strict host and target Clippy, and a freestanding `x86_64-unknown-none` build with the existing workspace lock. Initial fixture imports assumed palette constants that the crate does not expose. The fixture now uses the real theme mode API, and all final commands exited zero. Tests check the full signed scale, disabled input, determinate and animated progression, focus colors, clipped pixels and odd stride for all three themes. See `target/apps-a521/validation.log`. Native compositor integration and guest evidence remain pending.

## A-522 Toolkit viewport scrolling

The `scroll` module in `crates/bnix-ui-focus` tracks one content axis and a bounded visible interval. It clamps arbitrary signed deltas, page navigation and Home or End commands. Extent changes clamp the old offset even when input is disabled. Reveal validates a nonempty half-open content interval, moves the least amount to reveal a fitting interval, and aligns the leading edge of an oversized interval. Disabled, empty and non-scrollable views ignore navigation.

Pinned Rust 1.88.0 under WSL2 passed formatting, sixteen host tests (four new), strict host and freestanding Clippy and the `x86_64-unknown-none` build. All locked offline commands exited zero. See `target/apps-a522/validation.log`. The next native step is to route Toolkit input to viewport commands and verify clipped content, focus reveal and scrollbar painting in a guest.

## A-523 Modal dialog keyboard policy

The `dialog` module in `crates/bnix-ui-focus` layers keyboard policy over the existing focus owner. Opening needs a visible enabled control in the declared scope. Initial focus falls back to the first eligible control when its preferred ID is unavailable. Tab and BackTab stay in the active dialog even if its controls disappear. Escape requests cancellation only when allowed. Enter revalidates the specified default each time and never substitutes another control for a disabled or stale default. The dialog owner explicitly closes the active modal after an accepted request, restoring its prior eligible focus or the focus model's fallback.

Pinned Rust 1.88.0 under WSL2 passed formatting, twenty host tests (four new), strict Clippy on host and bare metal and the freestanding `x86_64-unknown-none` build. All locked offline commands exited zero. See `target/apps-a523/validation.log`. The next native step is to bind the dialog keyboard requests to app-owned authorization and compositor input, then verify modal traversal and restoration in QEMU.
