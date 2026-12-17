# Native integration master plan

## Stabilization checkpoint

Source revision `26b5bf22dfd66e65903402680325d08eca385226`. The owner paused new low-level implementation in the current cycle. M5, M7, M8 and M10 remain in progress. The [master specification](SPEC.md) sets milestone acceptance, the [parallel plan](coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) defines current scope, and the [high-level handoff](RESUME_HIGH_LEVEL.md) records component and test history. The [kernel handoff](RESUME_KERNEL.md) owns M4 recovery and persistent-root evidence. The [architecture decisions](DECISIONS.md) define process-owned roots, checked user copies, syscall entry, static ELF startup and initramfs.

Portable evidence covers a library or freestanding build. Host evidence covers the CLI or Rust desktop and its fixture adapters. Private QEMU evidence covers a named sample and its guest verdict. Normal-image evidence identifies the exact artifact, input medium and guest verdict. Milestone acceptance requires the corresponding normal-image workflows in the specification.

The final component integration is `94b60a15be4ed357afb19deb66032324fd2bb177`. The [reference inventory](checkpoints/2026-12-17-refs.md) maps the component and archived branch names to their full SHAs. Read the [stabilization checkpoint](checkpoints/2026-12-17.md) for the published branch and CI evidence.

## Integrated checkpoints and evidence

| Track | Paths and exact checkpoints | Verified scope |
| --- | --- | --- |
| M5 desktop | [Renderer](../crates/bnix-render/src), [GUI protocol](../crates/bnix-gui-protocol/src), [Rust host shell](../xtask/src/desktop_preview/live.rs). BNWS `c26a205`, order `abf4520`, painted tabs `aac2517`, no-follow family `8319d4d`, host picker `c98464a`, receiver-bound damage `e1ac2f9` and immutable reads `010a57d`. | I-527 passed 111 locked xtask cases on its exact tip. Both host output profiles share one logical frame. The protocol binds damage and immutable reads to receiver and attachment identity. Native endpoint authentication, framebuffer ownership and authorized input remain gated. |
| M5 apps and preferences | [Preview bindings](../xtask/src/desktop_preview/live/apps.rs), [Toolkit focus](../crates/bnix-ui-focus/src), [theme](../crates/bnix-ui-theme/src), [preferences](../crates/bnix-preferences/src), [workspace codec](../crates/bnix-render/src/workspace/definitions.rs). | Host Files and Task Monitor use explicit fixtures. BNWS v1 contains ordered names and active ordinal and restores an empty session. Native VFS, clipboard, terminal process I/O, real counters and per-user preference storage remain open. |
| M7 packages | [Package model](../crates/bnix-package/src), [local catalogue CLI](../crates/bnix-package/examples/catalog-checkpoint/README.md) and [package format](PACKAGE_FORMAT.md). Immutable archive handoff `6de92a8`, staging fit `f3497c5`, exact admission before staging `b8f9d5d`. | The local CLI verifies scoped Ed25519 statements, exact catalogue and payload bytes, validity and sequence under an anchored checkpoint lock. The provider still owns live capacity, installed state, trusted keys and time, and activation. |
| M8 installer | [Installer model](../crates/bnix-installer-model/src), [EFI fixture](../crates/bnix-installer-model/examples/efi-fixture-dispatch/README.md), [first-run fixture](../crates/bnix-installer-model/examples/first-run-fixture/README.md). Measured dispatch record `6893735`, integration `d4cc4d8`. | The host measures four EFI payloads and checks exact review, target and capacity. It round-trips the dispatch record. A first-run fixture verifies durable compare-and-replace across processes. Prepared GPT/FAT32 VirtIO media booted the normal shell under OVMF on `qemu64` and `max`. Blank-disk execution, native Live and restart remain gated. |
| M10 SDK | [SDK guide](../sdk/README.md), [CLI staging](../sdk/rust-cli/stage.sh), [freestanding UI build](../sdk/ui-components/build-native.sh). Reproducible compiler metadata `3b42c78`, exact signed-plan ELF export `f30b452`. | Q-749 produced byte-identical UI ELF files across clean roots. The exact signed-plan CLI ELF ran in dedicated QEMU images using the normal kernel on `qemu64` and `max`. A separate Ring 3 sample verifies UI pixels in private memory. Regular installed launch and native GUI presentation remain open. |

Exact clean archive `d90df476d332289c35b8a2d4e522036f5c872f80` passed 770 Rust checks, ten Python cases, eight RootFS crash/reopen pairs and the EFI fixture report round-trip. The profile replay exercised 1280 × 720 and 1920 × 1080. Earlier integration `82b8e91f11ea942a1cceaaa7acf761510b5e5a9c` has a recorded successful full Rust/UEFI workflow. The separate `b9634b7` workflow saw a RootFlush timeout in the after-2 case instead of the required Request(Io) verdict. Its corresponding local case at `d90df47` reopened successfully. Keep lab replays and workflow verdicts with their distinct revisions. Later mainline `b7a0aef` passed its own full workflow. [Recorded host, QEMU and CI evidence](RESUME_HIGH_LEVEL.md)

## Desktop adapter ownership

| Component | Existing source and checkpoint | Native binding and acceptance |
| --- | --- | --- |
| Shell, Dock and Launcher | [Shell state](../xtask/src/desktop_preview/live.rs), [painting](../xtask/src/desktop_preview/live/paint.rs), [Dock model](../crates/bnix-render/src/dock.rs), [Launcher model](../crates/bnix-render/src/launcher.rs). Dock grouping `34c935c` and exact painted routing `5c09e73` are portable and host-verified. | Bind running app IDs to the supervised process and window registry. Dispatch the painted action once against the current authenticated session. Check application launch, focus, close, removal of stale items and multiple windows per app. |
| Control Center, workspaces and Snap | [Workspace panel](../xtask/src/desktop_preview/live/workspace_panel.rs), [arrangement](../xtask/src/desktop_preview/live/arrangement.rs) and [workspace model](../crates/bnix-render/src/workspace.rs). Exact workspace picker `c98464a` passed independent host tests. | Deliver authentic keyboard/pointer events through compositor focus. Bind settings toggles to privileged service capabilities. Persist canonical names and order before restoring them in a fresh session. Test modal ownership, collapsed displays, stale clicks, cover, size changes and Snap placement before a native output commit. |
| Typography, icons and cursors | [Font assets](../assets/fonts), [text layout](../crates/bnix-text-layout/src), [Fluent assets](../assets/icons/fluent), [cursor art](../crates/bnix-render/src/desktop_art/cursor.rs). Font import `4484020` and grapheme-safe wrap `9cc7aa1` are host-verified. Approved production assets and third-party terms are tracked together. | Stage pinned fonts and icons with their notices, reuse native raster and scaling, and measure glyph cache and cursor damage. Verify hotspot, light/dark and contrast modes, both languages and denied cursor ownership. Finish any remaining approved cursor assets under their documented provenance requirements. |
| Files and Text Editor | [App bindings](../xtask/src/desktop_preview/live/apps.rs), [editor](../xtask/src/desktop_preview/live/apps/editor.rs) and [text buffer](../crates/bnix-text-buffer/src). Reviewed fixture paths `d24a924` and guarded Editor restore `3ba52d2`. | Bind exact entry identity, operations, application data and clipboard to the authorized VFS and session. Verify denied paths and writes, uncertain operations, dirty buffer recovery, rename and restart persistence. |
| Terminal | [Terminal model](../crates/bnix-terminal-model/src), including exact visible selection `7b398c2`. | Connect spawned process I/O with bounded scrollback, then bind the borrowed selection to the authenticated clipboard. Verify UTF-8, exit, scroll, keyboard ownership and selection across history without exporting hidden data. |
| Settings and Calculator | [Preferences](../crates/bnix-preferences/src), [Calculator model](../crates/bnix-calculator/src), [Calculator controls](../xtask/src/desktop_preview/live/apps/calculator.rs). Preference encoding `432707a` and caret controls `9d4735d`. | Return acknowledgement for stored settings and preserve prior values on service failure. Apply scale, locale, theme and accessibility capabilities through the session provider. Test real keyboard focus and both app outputs without granting Calculator system privileges. |
| Task Monitor | [Process view model](../crates/bnix-task-monitor/src) and [host app](../xtask/src/desktop_preview/live/apps/monitor.rs). Exact painted identity `bc89044` and one-time termination review `68e3eca`. | Supply authoritative process generations and supported resource counters. Require a fresh authorized termination receipt. Exercise PID reuse, inaccessible processes, application exit, cancellation and honest missing statistics. |

## Native provider sequence

### M5 desktop

1. Establish an authorized framebuffer handoff with bounded user mappings and headless fallback once the low-level gate opens. Preserve actual pitch, pixel-format and ownership checks.
2. Bind negotiated GUI endpoints to an authenticated session and process. Attach verified buffer generations, keep the buffer immutable through repaint and release its lease on present, cancellation or teardown. Reject stale endpoint, receiver and surface identities with live peer tests.
3. Run the supervised compositor in Ring 3. Deliver input to the exact focused or captured target. The authentication service owns cover state, lock and logout. Retire input before handing control to authentication. Verify app exit, display cleanup and compositor restart.
4. Bind Files and Editor to the authorized VFS, Terminal to process I/O, Task Monitor to real process data, and Settings to acknowledged persistent providers. Restore workspace definitions into a fresh empty session. Keep local fixtures for independent regressions.
5. Use QMP input, screenshots and functional state assertions in both resolutions, themes and languages. Include odd strides, malformed surfaces, authenticated first login, process crash, lock, reboot preferences and headless fallback. [Desktop acceptance](M5_DESKTOP_SPEC.md)

### M7 packages, Store and updates

1. Supply scoped trust roots and trusted time, authenticate exact catalogue state and compare against a durable anti-rollback checkpoint. Sequence secure network delivery behind M6 networking and TLS.
2. Bind each reviewed operation to the installed snapshot, exact verified plan and archive bytes, final dependency and ownership graph, and a live storage reservation. Revalidate before writes. Persist an authenticated result so Store reflects the committed state after cancellation, interruption and restart.
3. Install, launch, update and remove a native app from a locally signed repository in a normal guest. Exercise tampering, architecture, dependency conflicts, downgrade policy, path traversal, full disk and interrupted old-or-new recovery. Verify boot failure and rollback separately. [Package boundaries](PACKAGE_FORMAT.md)

### M8 installer, Live and first run

1. Discover a trusted target and bind exact identity, review, measured files, capacity, approved plan and exclusive lease before execution. Use a freshly created regular-file virtual disk, preserve bytes on cancel and reject a replaced or resized target.
2. Bind formatting, payload copying, boot setup and durable acknowledgement to the reviewed operation. Reconcile uncertain execution before issuing another request. Install to a blank guest disk, reboot without ISO and verify files and configuration after restart.
3. Deliver selected locale and keyboard through a trusted Live session launcher. Apply installation-bound first-run drafts through exact compare-and-replace. Verify consumption and durable recovery, then test native first-user setup and login. Keep physical hardware and encryption behind their VM and storage acceptance gates. [Installer acceptance](SPEC.md)

### M10 SDK and developer workflow

1. Preserve pinned cross builds, exact staging and independent clean-root reproducibility. Keep payload identity intact through verification, ELF admission and guest execution.
2. After native M7 activation and process policy are available, reproduce the clean-host SDK build and install, launch, debug and remove the sample in a running guest. After the M5 protocol and compositor gates, launch an independently built GUI app and verify presentation, input and cleanup.
3. Keep the private-init CLI and private-canvas UI regressions alongside the normal-image workflow. Gate the assistant on a tested configured backend and isolated process access. Require opt-in for network use, enforce denied file and command access, keep secrets out of logs and give an actionable error for absent backend configuration. Track the native compiler separately. [Developer scope](coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md)

## Shared boundaries and integration order

| Order | Dependency and handoff |
| --- | --- |
| 1 | Resume M4 recovery and device gates when the owner lifts the pause. Keep isolated root-integrity, namespace-edit and display-paging refs and preserve their diagnostic logs. |
| 2 | Bring up the M5 compositor on the authorized framebuffer, IPC and process services. Agree per-user settings and session semantics with M8. Stabilize the shared storage provider before binding M7 package or M8 installer writes. |
| 3 | Verify normal desktop and app services. Honor M6 before M7 acceptance. M7 transactions and M8 installation can reuse storage recovery guarantees while retaining distinct operation identities, authorization and tests. |
| 4 | Connect M10 through accepted M7 package launch and M5 service contracts and follow the remaining milestone sequence in the master specification. Preserve private regression profiles and the production recipe independently. |

Serialize shared ABI, service ownership, root manifests and lockfiles, CI workflows, runner profiles and normal boot packaging through the integration lead. Keep SDK changes with the owning workspace lockfile. Kernel and provider owners establish ownership and fail-closed guarantees, while clients use published contracts. Review dependencies before launching parallel work and keep each branch scoped and reproducible. [Team board and owners](coordination/BOARD.md)

## Restart and verification gates

1. Confirm the repository-local GitHub account, origin, branch heads, clean worktrees and exact checks. Read the latest signed-off handoffs and preserve current stabilization scope.
2. Run `bash tools/qa/check-lock.sh --ref HEAD` and `bash tools/qa/host-checks.sh` against the exact candidate with the pinned toolchain. Retain locked lint and freestanding checks. Reuse the [testing guide](TESTING.md), [signed SDK fixture](../tools/qa/sdk-catalog-smoke.py), [SDK verification](../sdk/verify.sh) and [prepared disk runner](../tools/qa/uefi-disk-boot.sh).
3. Keep production boots, sample guests and host interaction evidence separate. Use disposable regular-file disk images and the same image within an interruption/reopen pair. Save exact source, CPU, firmware, RAM, vCPUs, exit statuses, artifact hashes, guest markers and log paths. Keep timeout verdicts visible until the required exact profile passes.
4. Independently review code, tests and shared-file ownership. Integrate validated changes by ordinary merge or fast-forward, then update the board, status and handoffs. On resume, start with the earliest open acceptance gate and assign independent work only where dependencies permit it. [Session handoff](RESUME.md)
