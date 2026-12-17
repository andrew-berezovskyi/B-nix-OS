# 05 UI and Applications Engineer

## 2026-12-17 end-of-day checkpoint

Apps work paused on integration baseline `94b60a15be4ed357afb19deb66032324fd2bb177`. The changes below are reachable from that baseline. Evidence is for the portable models and the interactive Rust host preview. Native M5 application acceptance remains open.

| Work item | Implementation and fixes | Integration | Verification and outcome |
| --- | --- | --- | --- |
| A-549 Files tabs | `97b7dec23939ea8c49c039d822cde33074094d49`, `87c172b11398ad0b57cf05b99cef72bd3003a1d8` | `ac0380c73815df63f2a0645fb29a4d4eb3d30d0d` | Four independent histories. Q-707 reproduced stale Close and slot reuse and the follow-up retires old targets before another paint. |
| A-550 Files sort and labels | `d793861c29a2c981686b86ecb76bd2ce08b6697f`, `1d81c5988e276575e30f023638540b10b8c0a907` | `3fb6f6c73ff239c839fdcd8cb2e7a9abc0aec0c2`, `39bb7f04b8cbddca2d4bc62797b0363f7c65735d` | Q-714 and Q-716 verified sorting, language bounds and stale actions. |
| A-551 Files List and Tiles | `07ed69d4842d150f97e2e140d3903774db0148b0` | `7aad51b17f5ba70dc4e2a33cdbe3977acbc53cce` | Q-718 passed ten focused cases. Both presentations share ordering and stable entry identity. |
| A-552 Editor vertical navigation | `65c83ef219c7bfd922112549a85e93e791d57041`, `2f85fa0c5d94b00d9de8c1822d9193a79ddc47d5` | `ff24a32d4136ac86ab2631dfb19cf3b9eb4ccd67` | Q-721 detected scalar-column drift. Q-723 verified the grapheme-column repair across short CRLF rows. |
| A-553 Terminal paging | `72dd07d8f69df36f627f28d8bce1cb6db8334037` | `4c51669211c56cec347954f24ef5f92a7858e844` | Q-727 verified retained output and recalled draft. The combined viewer keyboard test passed after integration. |
| A-554 Two-pane Files | `2c4e3c3a7b7841db3fd6b451f30e9a38858bda26` | `12c6e780008ebc24118d25a58b22d842e76b672d` | Q-729 verified independent pane state and stale hit retirement in floating and compact views. |
| A-555 Files mutation reconciliation | `e58322cdecc84dd2f36e67595c8a49d257085118` | `1f753e6b5b51fcf49e233097f9a5d34ffd0dc27c` | Q-733 verified a guarded unknown result, definite refusal retries, cancellation and replacement identity. |
| A-556 Task Monitor termination review | `68e3eca34c0361bd74334b4a463862e8a8c0bdeb` | `d8bd1a27ebc2af0263322b900a138f63624fb112` | Q-736 passed ten checks. Acknowledgment leaves the process visible until a later trusted snapshot. |
| A-557 Toolkit semantics | `d88547482b3fd3a3c4063768e913ba0c5884a8e1` | `2ff9b3daac553748560cd7de343228d61136bd31` | Q-740 passed 26 tests. Labels and actions follow the current modal scope. |
| A-558 Toolkit confirmation | `4825f44a1f61adb0eae14f00d0adb6cbd6bc3265`, `6351d984e08d94527220f72b210ce6d2b2fc401a` | `3ee38f98d5b4972fa53f885b1896fd53b5159e5f` | Q-745 caught Enter on automatic fallback. Q-747 passed 33 tests after requiring deliberate Confirm focus. |
| A-559 Editor session restore | `3ba52d283fb5a6ad1807caf65c8300130e3c2637` | `19c1b11d7c11042d59786c838bede74b8a41b267` | Q-750 verified preservation of dirty bytes across Lock and dismissal. Restore compares the exact current bytes and saved session baseline. |
| A-560 Files pane keyboard focus | `9846a7eaa8d92f6cd128bf45b5a7504bcf65dd87` | `b26bb8cd3d8e02b87f95641945fd4fb2a6615b7d` | Q-754 verified focused Split navigation and Files, Editor, Terminal and viewer regressions. |
| A-561 Files location editing | `d24a924aec62e1d7fba78327456118e08dc9489a` | `5a480c7895c3edda2ef899451eb787a6fec12358` | Q-756 passed 14 checks. Only the canonical preview directories are admitted. |
| A-562 Task Monitor keyboard selection | `f558e54e0bb1dc1c924a76e95eb1f550a1cad6f4` | `c5fb2aa5f1ab5ae6798b554314ae5ec3be9385f8` | Independent QA covered PID reuse and system overlays. App validation passed 10 model and 100 xtask tests. |
| A-563 Task Monitor painted identity | `bc8904481f609e7af410cfde43379c0819046144` | `75529324ebb38fae5a59b5832ac31658fc10e875` | Independent QA passed five exact cases. App validation passed 10 model and 102 xtask tests, including stale clicks and PID 267. |
| A-564 Calculator caret | `9d4735d158e0547f858aa69759f6cfb84b369ae9` | `13e1010fa8d1f60c51fbb4f5fd8c5dfafbe57651` | Independent QA passed nine checks. App validation passed 4 Calculator, 28 text-buffer and 106 xtask tests. Movement and forward Delete use visible buttons. |
| A-565 Terminal selection publication | `7b398c236b9937660eb6cfae3148c62a17472248` | `e56d524d8269292e0ed618541b50b6a1a0e7a327` | QA and Apps passed 25 unit cases and one compile-fail doctest. Selection borrows one exact visible scrollback projection and passes validated UTF-8 to a caller-owned sink. |

Apps validation used pinned Rust 1.88.0 under WSL2. The scoped Cargo tests used `--locked --offline`. Formatting, strict Clippy, the applicable freestanding package checks and the exact-commit lock guard exited zero. The latest Apps logs in the `team-apps-monitor-painted/OS` worktree are `target/apps-files-tabs/monitor-painted-checks.log`, `target/apps-files-tabs/calculator-caret-checks.log` and `target/apps-files-tabs/terminal-copy-checks.log`. The worktree-local `target/` logs are outside Git.

The pause audit checked all 12 Apps worktrees with `git status --porcelain` and recorded their heads. All 12 were clean, and no Apps build or validation processes remained in WSL. The recent implementation heads are retained on their `codex/team-apps-*` branches, including `codex/team-apps-monitor-painted`, `codex/team-apps-calculator-caret` and `codex/team-apps-terminal-copy`.

### Stopped before A-566

A-566 began with a read-only inspection of Terminal's painted viewport and the Editor's source hit maps and drag lifecycle. There is no A-566 branch, source patch or test result. The open proposal is to reuse the shared glyph hit map for Terminal, convert each painted row's UTF-8 boundaries to cells and bind the drag to that exact window and view. A repaint, output or page change, resize, focus loss or covering overlay must invalidate stale hit state before input can act on it. Verify clipped rows and compact scaling rather than assuming every stored column is visible. The host preview has no authorized clipboard service wired for this workflow.

### Resume order

1. Read `AGENTS.md`, the Apps entries in the team board, the integration record and the M5 desktop specification. Verify the current integration SHA and each relevant worktree before making edits. Keep the low-level pause and existing native milestone gates.
2. Once feature work resumes, start A-566 from current integration. Bind only verified visible cells, carry exact painted view identity through a drag and cancel when that identity or scope changes. Test real output with UTF-8 cells, forward and reverse drag, compact scaling, page changes and lock or cover. Route publication through the A-565 caller-provided sink only once an authorized clipboard boundary exists.
3. Wire the portable models to native services as their contracts become available. Files requires authorized VFS identities and reconciliation evidence. Terminal requires native PTY or equivalent process IO and clipboard authorization. Editor requires native document load and save. Settings requires authenticated persisted preferences, and Task Monitor requires trusted telemetry and process lifecycle services. Toolkit focus and semantics require native window and input integration with accessible action delivery.
4. Run targeted locked host and freestanding checks first. Record native QEMU evidence only after using the real service paths and meeting the M5 acceptance criteria.

## A-501 Calculator arithmetic

Branch `codex/team-apps` started from `a932d6e`. The first component is `crates/bnix-calculator`, an allocation-free and dependency-free `no_std` library. Its grammar supports decimal literals, unary signs, parentheses, and the four standard infix operations. It preserves precedence and left associativity. Signed 64-bit millionths represent values. Checked narrowing bounds each result and i128 intermediates keep multiplication and division precise before truncation toward zero. Inputs are capped at 256 UTF-8 bytes and 16 nested parentheses. Excess literal precision, malformed syntax, division by zero, and representational overflow are explicit errors. Canonical display drops trailing fractional zeros.

Linux under WSL2 with pinned Rust 1.88.0 ran `rustfmt --edition 2024 --check crates/bnix-calculator/src/lib.rs` (exit 0). A disposable standalone copy ran `cargo +1.88.0 test --offline` (exit 0, four tests), `cargo +1.88.0 clippy --offline --all-targets -- -D warnings` (exit 0), the strict Clippy check for `x86_64-unknown-none` (exit 0), and `cargo +1.88.0 build --offline --target x86_64-unknown-none` (exit 0). Outputs are in `target/apps-a501/validation.log`. Verified component only. QEMU and native UI were not run. Workspace registration and CI are assigned to the lead.

## A-502 Toolkit focus and modality

The independent `crates/bnix-ui-focus` library provides fixed-capacity target order and modal stack storage. A toolkit owner assigns stable widget and modal identities and supplies the ordered list of candidates for one window. Traversal wraps in either direction and skips hidden, disabled, or out-of-scope targets. An empty active modal keeps focus in its own scope. Nested closure restores the saved widget if still eligible and otherwise focuses the first remaining target. Duplicate targets, capacity breaches, wrong modal closure and ineligible focus requests leave the existing state unchanged.

The pinned WSL2 Rust 1.88.0 checks exited zero. These include `rustfmt --edition 2024 --check crates/bnix-ui-focus/src/lib.rs`, `cargo +1.88.0 test --offline` (four tests), strict Clippy on host and `x86_64-unknown-none`, and `cargo +1.88.0 build --offline --target x86_64-unknown-none`, using a disposable standalone copy. Logs are in `target/apps-a502/validation.log`. The model has no native keyboard, compositor, screen reader or QEMU integration yet.

Next, connect the focus model and Calculator core to the native toolkit view once the window and input contract is available. Give each recreated control a fresh identity and use the parser's error enum for localized feedback. Verify keyboard traversal, modal dismissal, restoration, and Calculator output inside B-nix OS.

## A-503 Terminal stream decoder

The independent `crates/bnix-terminal-model` library incrementally decodes UTF-8 and yields typed output events. Supported controls are LF, CR, BS, HT, CSI `A/B/C/D`, CSI `H/f`, and SGR reset, bold on/off and eight ANSI foreground and background colors with defaults. Cursor positions are one-based and the screen owner clamps them to its viewport. CSI accepts at most eight parameters and three digits per parameter. Unsupported SGR is dropped as a group, and malformed CSI is discarded until a final byte or a new escape. OSC, DCS, SOS, PM and APC are discarded with constant state through their terminator, including OSC clipboard commands. The decoder has no side effects beyond emitting typed events. EOF replaces an incomplete UTF-8 scalar and drops incomplete controls.

Pinned Rust 1.88.0 under WSL2 passed formatting, four reference tests, strict host and bare-metal Clippy, and a build for `x86_64-unknown-none` using a disposable standalone copy. All exited zero. Log `target/apps-a503/validation.log` records the output. Native Terminal IO, screen rendering, scrollback, accessibility and QEMU testing remain open. Connect the decoder to a bounded owned grid after the native shell IO path is ready, then verify scrollback and viewport updates with actual guest output.

## A-504 UTF-8 Text Editor buffer

The independent `crates/bnix-text-buffer` library owns a fixed-size byte buffer containing validated UTF-8. Its cursor and selection anchor are byte offsets on scalar boundaries, with movement in logical storage order. Checked range replacement and paste update text and collapse the selection at the inserted text end. Reversed or out-of-bounds ranges, offsets inside a scalar, invalid UTF-8 paste and exhausted capacity preserve the existing text and selection.

Rust 1.88.0 on WSL2 passed formatting, four host tests, strict host and bare-metal Clippy, and a freestanding build for `x86_64-unknown-none`. The Cargo commands ran on a disposable standalone copy and all exited zero. See `target/apps-a504/validation.log`. Grapheme-cluster and visual bidirectional movement, undo, text editing widgets, persistence, and native QEMU tests remain open. Use scalar boundaries for storage invariants and layer grapheme-aware UI motion above this component when a reviewed segmenter becomes available.

## A-505 Settings preference record

The independent `crates/bnix-preferences` library encodes a fixed 16-byte little-endian version 1 record for theme, locale, scale and reduced motion. Defaults are dark, English, 100% scale and reduced motion off. It accepts Light, Dark and HighContrast and English or Ukrainian. Scale is a reduced rational from 50% through 400% inclusive, with each input component bounded to 1024. The input domain matches the compositor custom scale contract in D-509 without a dependency on renderer code. Decode checks exact length, magic, declared length, version, reserved flags and bytes, enums and scale before constructing preferences. The schema has no credential or account fields. Corrupt input returns an explicit error so the future Settings service can retain its last valid configuration or apply first-boot defaults.

Rust 1.88.0 on WSL2 passed formatting, four host tests with independent byte fixtures and corrupt inputs, strict host and freestanding Clippy, and the `x86_64-unknown-none` build. Cargo ran offline on a disposable standalone copy. All commands exited zero. See `target/apps-a505/validation.log`. File persistence, permission checks, authenticated settings application, additional preferences, GUI and native QEMU tests remain open. Integrate the codec with the Settings service after an authenticated settings interface and persistent user storage are available.

The D-509 alignment follow-up reran the same pinned checks with exact scale endpoints, compositor component bounds and five presets. All exited zero. See target/apps-a505-scale/validation.log.

## A-506 Files absolute path model

The independent `crates/bnix-files-path` library validates and normalizes absolute UTF-8 paths for the Files interface. Input is bounded to 4096 bytes and each component to 255 bytes, even if an accepted dot-dot would later remove it. ASCII slash separates components. Duplicate and trailing separators and dot components are removed, dot-dot pops a component, and attempts to pop the root fail. Invalid UTF-8, NUL and relative paths fail explicitly. Component spelling and case are preserved. The lexical policy cannot resolve symbolic links, credentials, mount crossings or access checks. Those operations require the native VFS.

Pinned Rust 1.88.0 under WSL2 passed formatting, four reference tests, strict host and bare-metal Clippy, and a freestanding build for `x86_64-unknown-none` in a disposable standalone copy. All commands exited zero. See `target/apps-a506/validation.log`. Drive and directory operations, persistence, and native QEMU testing remain open. Keep this model limited to lexical presentation and validate actual Files operations through the VFS once native handles are available.

## A-507 Task Monitor sample validation

The independent `crates/bnix-task-monitor` library validates an internal portable snapshot with at most 256 sorted process records. It bounds the exact length and record count and rejects unknown flags, nonzero reserved bytes, duplicate or unordered PIDs and absent metrics with nonzero payloads. Nonzero PID and generation values identify a process across snapshots. CPU and resident memory values are optional and valid zero values remain distinct from missing data.

CPU usage uses checked differences of monotonic wall time and aggregate process runtime and reports basis points of one logical CPU. Multiple simultaneous threads can legitimately exceed 100 percent. Missing metrics, reused PIDs, counter resets and non-increasing timestamps produce no usage value. Wide intermediates preserve exact whole basis points for the full counter range. The caller must use snapshots from the same boot and clock domain.

Pinned Rust 1.88.0 under WSL2 passed formatting, four reference tests, strict host and bare-metal Clippy, and the offline build for `x86_64-unknown-none` from a disposable standalone copy. All commands exited zero. See `target/apps-a507/validation.log`. The record layout is an internal model and does not define a native telemetry ABI. Process discovery, authorization, native counter sourcing, rendering and QEMU evidence remain open. Integrate only after a reviewed kernel or service observation contract exists and verify samples against actual process lifetime and resource accounting.

## A-508 Terminal command recall

The `history` module in `crates/bnix-terminal-model` stores a fixed number of explicitly submitted commands with a per-entry UTF-8 byte cap. It evicts the oldest entry at capacity, ignores adjacent duplicates, and rejects blank, oversized or control-bearing inputs without mutating history or navigation. Older and newer traversal returns text for editing. A caller-owned draft is independent of the ring and the caller is responsible for omitting private commands. No history operation executes a command or accesses persistent storage.

Rust 1.88.0 under WSL2 passed formatting, eight host tests (four new history cases and four prior decoder cases), strict host and freestanding Clippy, and a build for `x86_64-unknown-none` in a standalone copy with Cargo offline. All exited zero. See `target/apps-a508/validation.log`. Wire only accepted native submissions to history, retain the active draft outside the ring, and verify per-session recall and private-command policy in the native Terminal. Native keyboard, shell IO, persistent history and QEMU acceptance remain open.

## A-509 Files pane navigation

The `navigation` module in `crates/bnix-files-path` provides fixed-capacity history for one Files pane. Back and forward first return a candidate path. History moves only after the caller successfully opens the matching directory and confirms the result. Failed or mismatched opens leave the active path unchanged. A new successful visit truncates the forward branch, replaces the oldest entry when full and deduplicates the current path. The path model adds a lexical parent accessor for an Up request.

Pinned Rust 1.88.0 on WSL2 passed formatting, eight host tests (four new), strict host and bare-metal Clippy and the offline freestanding build for `x86_64-unknown-none`. All commands exited zero from a disposable standalone copy. See `target/apps-a509/validation.log`. Native VFS, permission checks, GUI event integration and QEMU verification remain open. Connect each pane to its own history only after the directory-open path is available, then verify failed or denied opens leave the displayed directory and history unchanged.

## A-510 Terminal visible viewport

The `viewport` module in `crates/bnix-terminal-model` consumes allowlisted decoder events into a fixed grid of visible cells. It records per-cell foreground, background and bold attributes, clamps cursor movement, and delays wrapping until another character arrives. Scrolling recycles the oldest row in a fixed ring and preserves the column on line feed. The portable model stores one Unicode scalar per cell. It leaves grapheme width, font shaping, pixel rendering and scrollback to later layers.

Pinned Rust 1.88.0 under WSL2 passed formatting, twelve host tests (four new viewport cases), strict host and target Clippy, and a freestanding `x86_64-unknown-none` build, all with exit zero from a disposable standalone copy. See `target/apps-a510/validation.log`. The Terminal now has a portable viewport between parsed output and the renderer. Native process IO, renderer integration, and guest verification remain open.

## A-511 Text Editor line and deletion actions

The existing `crates/bnix-text-buffer` library now moves the cursor or its active selection edge to the start or end of a logical line. LF delimits lines and an adjacent CR belongs to the CRLF separator. Movement does not rewrite the input. Deleting a selection removes the validated byte range, while an unselected delete removes one adjacent Unicode scalar and reports a no-op at the document boundary. Both actions reuse the existing scalar-boundary and range replacement invariants.

Pinned Rust 1.88.0 on WSL2 passed formatting, six host tests, strict Clippy on host and `x86_64-unknown-none`, and the freestanding build. Cargo ran `--locked --offline` after generating the standalone fixture lockfile offline. Every command exited zero. See `target/apps-a511/validation.log`. Native input dispatch, undo, grapheme-aware editing and persistence remain open.

## A-512 Task Monitor sorting and selection

The `view` module in `crates/bnix-task-monitor` builds fixed-capacity rows from validated snapshots. It sorts by ascending PID or descending CPU and resident bytes, places unavailable values last, and breaks metric ties by PID. Selection follows a matching PID and generation across refresh and resort. Process disappearance or PID reuse clears the selection. Oversized refreshes preserve the current rows and selection. Snapshot PID lookup uses the validated record order for binary search.

Pinned Rust 1.88.0 on WSL2 passed formatting, seven host tests, strict host and freestanding Clippy, and the `x86_64-unknown-none` build. Cargo ran with `--locked --offline` using a generated standalone fixture lockfile. All commands exited zero. See `target/apps-a512/validation.log`. The next native step is to bind reviewed, authorized process data to the view and verify refresh, selection reuse and termination policy with real guest processes. The existing internal sample format remains unchanged.

## A-513 Settings edit acknowledgement

The `edit` module in `crates/bnix-preferences` separates the applied preference value from a retryable draft. Imports validate a complete existing preference record before modifying the draft. Unchanged drafts bypass the backend. A changed draft submits canonical encoded bytes and advances the local applied value only upon explicit success. Backend failure preserves the previous applied value and the draft. Discard restores the last acknowledged value. The caller-owned backend must provide atomicity for any external effect.

Pinned Rust 1.88.0 under WSL2 passed formatting, seven host tests, strict host and freestanding Clippy and the `x86_64-unknown-none` build. Cargo ran with `--locked --offline` using an independently generated standalone fixture lockfile. All commands exited zero. See `target/apps-a513/validation.log`. The real Settings backend, persistence, authenticated application, native UI and QEMU remain open.

## A-514 Text Editor save acknowledgement

The `document` module in `crates/bnix-text-buffer` keeps the editable UTF-8 buffer and a fixed-capacity copy of the last acknowledged bytes. Untitled documents have no saved baseline, including when empty. Edits that restore the exact prior bytes need no write. A save passes the exact current bytes to the caller-owned storage backend and advances the baseline only on acknowledgement of success. Errors preserve the unsaved text, selection and saved baseline. Explicit restore returns to the last acknowledged text; untitled documents without a baseline remain intact. Destination selection and external atomicity belong to the storage backend.

Pinned Rust 1.88.0 under WSL2 passed formatting, nine host tests, strict host and bare-metal Clippy and the `x86_64-unknown-none` build. Cargo ran with `--locked --offline` from a disposable standalone fixture after offline lock generation. All commands exited zero. See `target/apps-a514/validation.log`. The app will require an authorized native writer, actual durable error handling, UI confirmation and QEMU read, edit, save and reopen evidence before acceptance.

## A-515 Confirmed Files mutations

The `actions` module in `crates/bnix-files-path` stages rename and unlink for an observed entry identified by directory, entry, generation and original name. Rename accepts a single nonempty validated UTF-8 name up to 255 bytes and rejects dot, dot-dot, slash and NUL. Only explicit confirmation calls the supplied backend. Backend success updates or clears selection. Refusal preserves the same pending request for retry. Cancel or an externally observed change to identity or name invalidates the staged action. The authorized native backend must check the live identity and name as part of the actual mutation and own overwrite policy and atomicity.

Pinned Rust 1.88.0 on WSL2 passed formatting, twelve host tests, strict host and bare-metal Clippy, and the `x86_64-unknown-none` build. Cargo ran with `--locked --offline` in a standalone fixture with an offline-generated lockfile. All commands exited zero. See `target/apps-a515/validation.log`. Native Files callbacks, storage mutations, GUI confirmation and QEMU evidence remain open.

## A-516 Keyboard-driven Settings panel

The `panel` module in `crates/bnix-preferences` adds a portable focus and input controller for Theme, Locale, Scale, Reduced Motion, Apply and Discard. Focus wraps in either direction. Theme cycles through the approved light, dark and high-contrast choices. Scaling steps through the approved 100%, 125%, 150%, 175% and 200% presets, keeping a valid custom value until explicitly changed. Editing changes only the draft. Apply uses the existing edit session to submit canonical preference bytes to the authorized caller backend. An unchanged draft or inactive adjustment performs no write. Backend refusal retains the current focus and retryable draft. Discard restores the last applied value.

Pinned Rust 1.88.0 under WSL2 passed formatting, eleven host tests, strict host and freestanding Clippy, and the `x86_64-unknown-none` build. Cargo ran with `--locked --offline` from a disposable standalone fixture. All commands exited zero. See `target/apps-a516/validation.log`. This is portable Settings input and state, pending native key mapping, themed widgets, the authenticated Settings service, on-disk effects and QEMU validation.

## A-517 Declarative Toolkit layout

The `layout` module in `crates/bnix-ui-focus` compiles borrowed rows, columns and leaf declarations into a bounded set of placements. Groups add explicit spacing and align to the leading edge. Checked arithmetic rejects unrepresentable geometry and layouts outside the viewport. Compilation rejects empty leaves, duplicate widget identities and excess tree depth, node count or leaf capacity. Stable widget identities link placements to focus declarations in tree order. Comparing compiled layouts reports old and new rectangles for moves, rectangles for arrivals or removals, and retained rectangles when the caller changes a leaf paint revision. The renderer owns viewport clipping.

Pinned Rust 1.88.0 on WSL2 passed formatting, eight host tests, strict host and target Clippy, and the offline freestanding build for `x86_64-unknown-none`. Cargo ran `--locked --offline` against a disposable standalone copy. All commands exited zero. See `target/apps-a517/validation.log`. The next step is to bind these layout and focus declarations to real app views and compositor damage, then verify rendering and input from Ring 3. Native GUI evidence remains pending.

## A-519 Toolkit tab strips

The `tabs` module in `crates/bnix-ui-focus` connects a bounded tab strip to the existing focus owner. Keyboard traversal wraps, skips disabled tabs, and keeps the active app pane or session separate until explicit activation. Pointer activation updates both identities. Reordering preserves surviving widget IDs. Removing or disabling the active tab falls back to the resulting eligible focus. Empty or fully disabled strips have no focus or active tab. Duplicate or over-capacity declarations and stale activation requests leave control state unchanged.

Pinned Rust 1.88.0 under WSL2 passed formatting, twelve host tests, strict host and target Clippy, and the `x86_64-unknown-none` build. Cargo ran `--locked --offline` in a disposable standalone fixture. All commands exited zero. See `target/apps-a519/validation.log`. Files and Terminal can bind their own pane and session lifetimes to these stable tab identities when native app input and rendering are available.

## A-524 Terminal viewport text selection

The `selection` module in `crates/bnix-terminal-model` selects a half-open range of visible cells with checked directional anchor and head endpoints. Copy text follows visual row order, including scrolled viewports, with LF between rows and spaces for unoccupied cells. A preflight calculates the exact UTF-8 size before writing to caller storage. Invalid selections, invalid extension or an undersized buffer preserve the affected state or output. The Terminal caller owns selection lifetime after viewport changes and any later clipboard action.

Pinned Rust 1.88.0 under WSL2 passed formatting, sixteen host tests (four new), strict Clippy on host and bare metal and the `x86_64-unknown-none` build. Cargo ran with `--locked --offline`; all commands exited zero. See `target/apps-a524/validation.log`. Pointer selection, an authorized clipboard integration and native QEMU verification remain open.

## A-525 Shared Files listing order

The `listing` module in `crates/bnix-files-path` accepts a bounded, caller-provided directory snapshot using the same stable directory, entry and generation identity as Files actions. It rejects entries from other directories, duplicate directory-entry IDs and duplicate exact names. List and tile views can share borrowed rows filtered by query, kind or hidden status and sorted by name or available byte size. Unicode lowercase conversion supports English and Ukrainian case-insensitive search. Original spelling and normalization remain intact. Unknown sizes sort after reported sizes, ties are deterministic, and a full identity can locate its row after sorting without selecting a reused generation.

Pinned Rust 1.88.0 under WSL2 passed formatting, fifteen host tests (three added), strict host and freestanding Clippy and a locked offline `x86_64-unknown-none` build. All commands exited zero. See `target/apps-a525/validation.log`. Directory IO, pagination beyond one bounded snapshot, native Files widgets and guest evidence remain open.

## A-526 Localizable Settings route search

The `search` module in `crates/bnix-preferences` exposes four stable routes for Theme, Language, Display Scale and Reduced Motion. Each route binds a category and an existing Settings panel row. Search accepts bounded caller-supplied localized labels, independently falls back to English on invalid labels, and matches Unicode lowercase forms or the stable route identifier. It shows per-route caller-supplied availability, defaulting to missing service. Search does not change settings or infer capabilities from the host.

Pinned Rust 1.88.0 under WSL2 passed formatting, fourteen host tests (three new), strict host and freestanding Clippy, and the locked offline `x86_64-unknown-none` build. All commands exited zero. See `target/apps-a526/validation.log`. Native Settings must supply its actual resource catalog and authenticated service capability state before verifying search, focus and error display in the guest.
