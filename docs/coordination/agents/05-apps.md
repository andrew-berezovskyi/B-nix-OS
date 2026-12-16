# 05 UI and Applications Engineer

## A-501 Calculator arithmetic

Branch `codex/team-apps` started from `a932d6e`. The first component is `crates/bnix-calculator`, an allocation-free and dependency-free `no_std` library. Its grammar supports decimal literals, unary signs, parentheses, and the four standard infix operations. It preserves precedence and left associativity. Signed 64-bit millionths represent values. Checked narrowing bounds each result and i128 intermediates keep multiplication and division precise before truncation toward zero. Inputs are capped at 256 UTF-8 bytes and 16 nested parentheses. Excess literal precision, malformed syntax, division by zero, and representational overflow are explicit errors. Canonical display drops trailing fractional zeros.

Linux under WSL2 with pinned Rust 1.88.0 ran `rustfmt --edition 2024 --check crates/bnix-calculator/src/lib.rs` (exit 0). A disposable standalone copy ran `cargo +1.88.0 test --offline` (exit 0, four tests), `cargo +1.88.0 clippy --offline --all-targets -- -D warnings` (exit 0), the strict Clippy check for `x86_64-unknown-none` (exit 0), and `cargo +1.88.0 build --offline --target x86_64-unknown-none` (exit 0). Outputs are in `target/apps-a501/validation.log`. Verified component only. QEMU and native UI were not run. Workspace registration and CI are assigned to the lead.

Next, implement a toolkit model for bounded keyboard focus, including modal traversal and validated restoration. Use that model for the Calculator keypad and display after a native window and input contract is available. The parser's error enum is suitable for mapping to localized UI messages. Locale formatting and interactive history remain out of scope for this component.
