# 05 Apps control worktree handoff

## A-521 Silver Birch progress and slider controls

The `codex/team-apps-controls` branch starts from `2080311`. The `controls::range` module in `crates/bnix-ui-theme` adds fully clipped rounded software paint recipes for determinate and indeterminate progress, and for a horizontal slider. Progress validates its completion count against a nonzero total. Indeterminate animation accepts an explicit caller phase independent of measured progress. Slider validates inclusive signed bounds and nonzero step. Keyboard changes saturate at endpoints and disabled controls ignore input. Paint uses the existing Silver Birch theme, interaction roles and focus tokens.

Pinned Rust 1.88.0 under WSL2 passed formatting, ten host tests (three added), strict host and target Clippy, and a freestanding `x86_64-unknown-none` build with the existing workspace lock. Initial fixture imports assumed palette constants that the crate does not expose. The fixture now uses the real theme mode API, and all final commands exited zero. Tests check the full signed scale, disabled input, determinate and animated progression, focus colors, clipped pixels and odd stride for all three themes. See `target/apps-a521/validation.log`. Native compositor integration and guest evidence remain pending.
