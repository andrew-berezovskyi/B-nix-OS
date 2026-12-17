# Desktop and UI handoff

## December 17 stop

I-527 `c98464a0ae19844696b89d1d495388377e6b5ef5` is integrated after independent testing. The Rust selector captures the live source workspace and focused leaf, requires a deliberate destination and leaves the original workspace active. QA passed ten panel cases, including stale input and cover. D-565 stopped at a proposal for a conditional BNWS settings record. No implementation started. Native endpoint authentication, buffer rights and display ownership remain gated. [December 17 checkpoint](../../checkpoints/2026-12-17.md)

## D-501 scalar software composition

Base `0d2d8b7`. Branch `codex/team-desktop` uses the isolated `team-desktop/OS` checkout. The commit containing this handoff carries the renderer checkpoint.

- `crates/bnix-render/Cargo.toml` defines the dependency-free crate.
- `crates/bnix-render/src/lib.rs` validates nonzero dimensions, byte pitch and the final visible row extent before borrowing slices. Scalar source-over clips signed source placement to destination bounds and the supplied damage rectangle. It accepts RGBA8888 and BGRA8888 byte orders and preserves row padding.
- `crates/bnix-render/src/tests.rs` checks exact reference pixels, nontrivial destination alpha, transparent and opaque endpoints, malformed premultiplied samples, odd pitches, short buffers, negative origins and extreme coordinates.

Composition uses encoded 8-bit samples, rounded integer source-over and no color-space conversion. A processed rectangle reports the destination coverage, which can include fully transparent pixels. Mutable borrowing provides exclusive access to the destination while composing. A future IPC adapter must establish immutable snapshots or ownership-transfer guarantees before constructing any surface from shared memory. Display mapping, device formats, damage accumulation, and native guest presentation have separate acceptance gates.

## Verification

Ubuntu WSL2 with Rust 1.88.0. The crate was copied to a disposable directory to test independently of workspace registration. Build artifacts and the full log are in the desktop worktree under `target/desktop-d501/`.

| Command | Actual result |
| --- | --- |
| `rustfmt --edition 2024 --check crates/bnix-render/src/lib.rs` | Exit 0 |
| `cargo +1.88.0 test --offline` in the standalone crate | Exit 0, 6 passed |
| `cargo +1.88.0 clippy --offline --all-targets -- -D warnings` in the standalone crate | Exit 0 |
| `cargo +1.88.0 build --offline --target x86_64-unknown-none` in the standalone crate | Exit 0 |
| `cargo +1.88.0 clippy --offline --target x86_64-unknown-none -- -D warnings` in the standalone crate | Exit 0 |

The current slice has host and bare-metal compile evidence. QEMU presentation is pending the display ownership, native rendering, and earlier milestone gates.

## Resume

1. Have the lead register the crate in the workspace and CI. From the repository root, run `cargo test --locked -p bnix-render` and `cargo build --locked -p bnix-render --target x86_64-unknown-none`.
2. Develop a bounded damage tracker with old/new bounds for moved and resized surfaces. Test disjoint, overlapping, off-screen, and capacity-limit cases.
3. When native prerequisites pass, exercise software composition through a checked Ring 3 display contract and verify guest pixels in QEMU.

## D-502 bounded damage tracking

This checkpoint follows `95a6540`. `crates/bnix-render/src/damage.rs` tracks up to 16 distinct clipped rectangles. Moving or resizing a window marks both old and new bounds. Overflow keeps the damage conservative by replacing pending rectangles with full-output coverage. Empty and off-screen rectangles are ignored, and an exact duplicate consumes no additional slot. Overlap is permitted, so a consumer must reconstruct each damaged region before blending its layers.

The D-501 standalone WSL commands were repeated against D-502 using Rust 1.88.0. Formatting, strict Clippy on both targets and the `x86_64-unknown-none` build exited 0. All 10 host tests passed, including four new checks for clipped old/new bounds, ignored positions and duplicates, overflow plus reset, and full-output invalidation. The full log and target directory are under `target/desktop-d502/` in this worktree. No guest QEMU run was performed for this host-independent slice.

Next, define an experimental GUI message framing contract with the lead and validate it in a freestanding parser before a native IPC integration. Keep user buffer ownership under the shared-memory contract.

## D-503 experimental GUI handshake framing

This checkpoint follows `d175a6c`. `crates/bnix-gui-protocol/` is a dependency-free freestanding codec for complete GUI handshake frames. The byte order is little-endian. The 16-byte header carries the four-byte `BNXG` magic, u16 framing revision 1, u16 opcode, u32 total frame byte length, and zero u32 reserved field. The receive ceiling is 4,096 bytes. Currently defined frames are exactly 20 bytes.

Experimental opcode 1 offers an inclusive minimum and maximum as two nonzero u16 values; opcode 2 accepts a nonzero u16 protocol version followed by a zero u16 reserved field. The server selects the highest common version; the client verifies the selection against its original offer. Protocol version 1 is the only current protocol. Unknown opcodes, invalid version ranges, nonzero reserved fields, and incomplete or excessive frames fail explicitly. The transport and session are responsible for message ordering, peer identity and authorization. The codec carries no pointers, device rights or syscall IDs.

Rust 1.88.0 under WSL2 passed formatting, four standalone host tests, strict Clippy for host and bare metal, and `cargo build --offline --target x86_64-unknown-none`, all with exit 0. Tests use fixed reference bytes, both version negotiation outcomes, and malformed frame mutations. The full log is `target/desktop-d503/validation.log`. Registration and CI integration remain with the lead. No transport, native guest connection or QEMU display gate is claimed.

A useful next independent surface task is to validate logical dimensions, pixel stride and checked byte budgets separately from handle ownership construction. Agree with the lead on budget policy and whether to keep it separate from experimental wire message IDs.

## D-504 checked GUI surface descriptors

The desktop branch fast-forwarded to `a932d6e` before this slice. Experimental opcode 3 uses the existing frame header and a 24-byte payload with LE u32 width, height, pitch, format, and LE u64 declared backing extent. Formats 1 and 2 are premultiplied RGBA8888 and BGRA8888. The parser applies caller-specific caps plus absolute limits of 16,384 pixels per axis, 256 KiB pitch, and 512 MiB backing. The final visible row must fit in the declared extent, which must itself fit the independently reported allocation. Padding after the last visible row is optional. Only validated descriptors can be encoded.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol` passed eight tests. Rustfmt, strict Clippy for host and bare metal, and `cargo build --locked --offline -p bnix-gui-protocol --target x86_64-unknown-none` exited 0. See `target/desktop-d504/validation.log`. This slice does not map backing storage or establish peer authority.

Next, validate bounded per-surface damage rectangles in a separate experimental payload.

## D-505 bounded GUI damage framing

This checkpoint follows `8198aeb`. Experimental opcode 4 carries LE u16 count, zero LE u16 reserved, and exactly count records containing LE u32 x, y, width and height. The reader applies caller and protocol caps (32 rectangles, 532 total bytes). Each rectangle has nonzero size and must fit within a validated surface. Out-of-bounds wire geometry is rejected before use. Internal renderer clipping for layout and output damage remains separate. Encoding writes one complete frame to a caller-owned slice without allocating or changing unused bytes.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol -p bnix-render` passed 22 host tests, including four new damage frame cases. Rustfmt, strict Clippy for host and bare metal, and the freestanding protocol build exited 0. See `target/desktop-d505/validation.log`. Native IPC and display execution were not run.

A further independent slice could establish a pure, host-tested Silver Birch theme token model and contrast assertions while display and native IPC prerequisites mature.

## D-506 opaque Silver Birch theme tokens

The dependency-free `bnix-ui-theme` crate provides opaque sRGB semantic tokens for light, dark, and dark-polarity high-contrast modes. The seven approved base colors are unchanged. Ordinary surfaces, text roles, status foregrounds, borders, accent and selection pairs, and focus colors have explicit values. Focus provides separate colors for normal surfaces and the interior of accent and selection fills. This slice does not apply theme settings or render text and focus rings.

On WSL2 with Rust 1.88.0, the isolated crate passed four host tests covering exact approved RGB values, sRGB formula endpoints, normal and large text, status and disabled text, and focus, selection, and control-boundary contrast. The tests use an independent implementation of the W3C relative luminance formula. Minimum ratios are 4.5:1 for normal text and 3:1 for large text and control boundaries. High-contrast mode raises the text targets to 7:1 and 4.5:1. Disabled text is included in the local tests. [WCAG 2.2](https://www.w3.org/TR/WCAG22/#contrast-minimum)

The tests used a disposable copy of the crate until workspace registration. `cargo +1.88.0 test --offline`, rustfmt, strict host and `x86_64-unknown-none` Clippy, and `cargo +1.88.0 build --offline --target x86_64-unknown-none` exited 0. Log and build artifacts are under `target/desktop-d506/`. These measurements cover the specified opaque colors. Native rendering, focus visibility, and accessible behavior require separate guest verification.

Next independent slice: a bounded focus-order model for visible and enabled controls, including forward/backward traversal, removal, and modal scope. Agree with the lead on logical tree and widget ID ownership before adding it.

## D-507 compositor window stack

The allocation-free `bnix_render::window_stack` module tracks at most 32 windows on one output. IDs are local to a stack and are monotonic for its lifetime. Closing a window frees its slot without making the old ID valid again. New windows appear at the front without taking existing focus. Explicit focus raises a visible window and preserves sibling order. Hiding or closing the focused window falls back to the frontmost remaining visible window.

Hit testing uses front-to-back rectangular bounds with exclusive right and bottom edges. It excludes hidden windows and points outside the output. Clipped bounds use wide-coordinate arithmetic for partial and fully off-screen windows. Moving changes geometry without changing identity or order. This slice does not route input or authorize any caller. It models one output and rectangular hit regions. Alpha-based hit regions, resize negotiation and compositor event delivery remain separate.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 14 host tests including four new window-stack cases. Rustfmt, strict host and bare-metal Clippy, and `cargo build --locked --offline -p bnix-render --target x86_64-unknown-none` exited 0. See `target/desktop-d507/validation.log`. Native input and QEMU display were outside this component check.

A next independent compositor slice can attach output damage to move, visibility, close and z-order transitions, with a reference scene test for the pixels uncovered by a window move.

## D-508 damage from compositor window transitions

The allocation-free `bnix_render::window_stack` now owns the existing bounded damage accumulator. Insertion, visibility, close, resize, move and focus or z-order changes mark conservative output damage. Move and resize mark both old and new bounds. Closing and hiding a focused window also mark the newly focused window, allowing the consumer to update decorations. Hidden geometry changes leave output damage unchanged. Consumers can inspect accumulated rectangles and clear them after successful presentation. The existing 16-rectangle budget still falls back to full output.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 18 host tests, including four new cases. The reference scene compares per-pixel topmost window and focus state before and after a move, confirming coverage of exposed and newly covered areas. Rustfmt, strict host and bare-metal Clippy and the freestanding renderer build exited 0. See `target/desktop-d508/validation.log`. Native QEMU presentation remains outside the portable component check.

## D-509 output-local fractional scale geometry

The allocation-free `bnix_render::scale` module converts between physical pixels and logical coordinates for one caller-selected output. Presets are 100%, 125%, 150%, 175%, and 200%. Custom ratios are reduced, with both positive components at most 1,024 before reduction and an inclusive 50–400% bound. Empty physical extents and logical extents wider than the u32 domain fail early.

Point conversion floors each axis and rejects points outside the source extent. Fractional transforms are lossy. Both damage transforms clip to the source, round the leading edges down and trailing edges up, and clip again to the destination. Adjacent rectangles may share a boundary pixel. These coverage rules serve repainting, while point sampling serves hit testing. The caller owns output selection and translation to the output-local origin.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 22 host tests, including four new scale tests covering mixed-scale outputs, fractional and clipped coverage, invalid ratios, and coordinate edge cases. Rustfmt, strict host and target Clippy, and the freestanding build all exited 0. See `target/desktop-d509/validation.log`. The fixtures do not exercise native input or real multi-output presentation.

## D-510 surface attachment generations

The allocation-free `bnix_gui_protocol::surface_registry` manages up to 32 validated descriptors per registry. Attaching a surface gives it a local slot and a monotonic generation. Detach retires the key. Replacement always assigns a fresh generation, including resize and replacement with equal dimensions. Generation exhaustion is permanent for that registry, preserving existing attachments when a replacement fails. A compositor must retain keys and any queued damage under the same owning registry.

Damage decoding uses the live descriptor. The queued damage type retains the generation and consumers recheck it immediately before borrowing the rectangles. Stale keys fail even when old rectangles happen to fit the new dimensions. The codec fields and native IPC are unchanged. Key routing and authority remain compositor and transport responsibilities.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol -p bnix-render` passed 38 host tests, including four new cases for invalid damage, valid retries, stale queued damage after replacement or detach, slot reuse, and generation exhaustion. Rustfmt, strict host and bare-metal Clippy, and the freestanding GUI protocol build all exited 0. See `target/desktop-d510/validation.log`. No native IPC or QEMU graphics tests were run.

## D-511 checked software framebuffer conversion

The desktop branch fast-forwarded to `2f18ecd` before this slice. The allocation-free `bnix_render::presentation` module converts a same-size software frame to a caller-owned opaque 32-bit little-endian output buffer. It validates non-overlapping 8-bit RGB fields, positive dimensions, byte pitch, and the last visible row extent. The source uses premultiplied RGBA8888 or BGRA8888. Conversion flattens it against the caller's explicit opaque background and zeros the output's unused bits. Each call clips damage to the output and preserves bytes outside the processed pixels, including row padding. A source dimension mismatch fails before writing. Format, bounds, and alpha arithmetic remain independent of devices.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 26 host tests, including four new checks for checked layout and field masks, RGB conversion and alpha endpoints, clipped updates on unequal odd pitches with canaries, and rejection without mutation. Rustfmt, strict Clippy for host and bare metal, and `cargo build --locked --offline -p bnix-render --target x86_64-unknown-none` exited 0. See `target/desktop-d511/validation.log`.

The output API writes ordinary mutable byte slices. The eventual display owner must provide appropriate storage, device mapping, synchronization and publication. No device or guest presentation was attempted. The next portable step is a reference scene joining damage, stack order, composition and output conversion across surface moves.

## D-512 portable damage-to-output scene repaint

`bnix_render::scene` joins the window stack, bounded output damage, scalar compositing and RGB output conversion. Repaint validates the output sizes and frame set before writing. Layer order is derived from compositor state, independent of caller ordering. Each dirty rectangle is rebuilt from an opaque background before blending, including overlapping damage. The persistent output updates only those pixels and damage is cleared after conversion. New output buffers need explicit invalidation; window content changes without geometry changes use window invalidation. These components operate on caller-owned ordinary software buffers.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 29 host tests including three new scene cases. An independent full reference redraw matches incremental conversion across patterned overlap, movement, raising, and removal. A preflight failure preserves scratch, output and pending damage for a valid retry. A further case tests changed window content and background. Rustfmt, strict host and bare-metal Clippy, and the freestanding build all exited 0. See `target/desktop-d512/validation.log`. Device mapping, synchronized display publication, native GUI ownership and QEMU presentation were outside this portable check.

## D-513 experimental compositor input framing

The allocation-free `bnix_gui_protocol::input` codec adds experimental opcode 5 within framing revision 1. The fixed 28-byte frame carries kind, action, control code and mask followed by two little-endian i32 coordinates. It supports key press/release/repeat and pointer motion/button transitions. Key codes 1–255 index the compositor's physical key table. The modifier mask contains Shift, Control, Alt and Meta bits. The pointer mask contains primary, secondary, middle, back and forward button bits. Coordinates are client-local logical coordinates and can be signed under capture. Reserved and unknown fields fail explicitly without changing the existing handshake, surface and damage frames.

A bounded stream validator checks ordered key and button transitions, requiring a released initial state and rejecting inconsistent button snapshots without mutating state. Frames carry no caller-selected receiver. A compositor must enforce delivery through its trusted endpoint, drop queued events when target identity or focus/capture becomes stale, and reset or resynchronize stream state before rerouting. Physical key tables, localized text, scroll, focus/capture notifications, timestamps and actual IPC remain separate work.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol` passed 20 host tests. Four new cases cover exact reference bytes, every truncation, trailing data, unknown controls, and invalid transitions followed by valid retries. Rustfmt, strict host and target Clippy, and the freestanding build all exited 0. See `target/desktop-d513/validation.log`. No keyboard, pointer or GUI event was delivered in QEMU by this portable codec.

## D-514 bounded compositor input routing

The allocation-free `bnix_gui_protocol::input_router` tracks up to 16 endpoint identities and 32 pending events per router. The caller binds each opaque, non-recycled receiver identity to its authenticated transport endpoint. Keyboard events route to focus. Pointer events route to capture when set and otherwise to focus. Route changes, teardown of an active recipient and overflow clear the FIFO, invalidate already dequeued deliveries, and block further input until the compositor acknowledges the current resynchronization ticket after resetting affected input state. A stale ticket cannot unblock a newer route. Counter exhaustion prevents generation reuse. Dispatch verifies generation, route and active receiver again before the synchronous callback.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol` passed 25 host tests, including five new routing cases. They cover focus and capture, pending and dequeued stale events, detach and slot reuse, FIFO wrap, overflow recovery, and terminal generation exhaustion. Rustfmt, strict host and freestanding Clippy, and the bare-metal build all exited 0. See `target/desktop-d514/validation.log`.

The model carries no new wire fields. Endpoint authentication and actual resynchronization messages remain transport responsibilities. Asynchronous delivery buffers require a corresponding endpoint-lifetime check, and no native QEMU input was exercised.

## D-515 software cursor composition and damage

The desktop branch fast-forwarded to `24c9d18`. The existing scene renderer now blends a compositor-owned premultiplied cursor bitmap above the window stack. Cursor geometry validates a hotspot within a maximum 128-by-128 pixel image and checks origin subtraction. Repositioning or replacing the cursor marks old and new clipped bounds. Hiding it repaints the exposed scene. The cursor stays outside window hit testing. Invalid cursor frames leave scratch, output and pending damage intact for retry.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 31 host tests. The new pixel fixture compares the complete persistent output against an independent full reference on odd bitmap, scratch and output pitches across cursor placement, clipped movement and hide. The geometry fixture covers empty and oversized images, invalid hotspots and coordinate overflow. Rustfmt, strict host and target Clippy, and the freestanding renderer build all exited 0. See `target/desktop-d515/validation.log`. This slice uses synthetic pixel fixtures. Native cursor delivery and display device integration remain behind the M4 gate.

## D-516 bounded GUI frame-buffer lifecycle

The desktop branch fast-forwarded to `aecc689`. `bnix_gui_protocol::buffer_pool` models up to 16 attached buffers per owning compositor session. A buffer is writable, queued for one exact commit, or being read. It cannot be submitted again or detached while queued or in use. A queued commit may be discarded before reading, and only the matching read completion makes an in-use buffer writable again. Buffer generations and commit serials never wrap or reuse a previous value. Sequence exhaustion blocks new work while allowing existing work to drain.

These states define ordering, not memory ownership enforcement. The compositor must establish immutable content separately through a snapshot or a verified writable-mapping policy before submitting, and must stop all access before completing. Identity transport, GUI wire frames and native scanout are unchanged.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol` passed 30 host tests, including five new cases for completion and duplicate rejection, stale events on reuse or replacement, exact cancellation, out-of-order completion across buffers, and safe drainage after exhaustion. Formatting, strict host/target Clippy and the freestanding build all exited 0. See `target/desktop-d516/validation.log`. No native QEMU display or mapping behavior was exercised.

## D-517 bounded client/window teardown

The compositor window stack now issues local, non-recycled client IDs for up to 16 clients and associates owned windows with those IDs. Authorization verifies the live client and exact window owner. The existing compositor-owned insert and mutation methods remain available for trusted scene operations. The future session adapter must bind a client ID to its authenticated endpoint and check authorization before applying a queued client request.

Disconnect removes all windows owned by that client in a single bounded pass, retains the surviving painter order, marks the exposed regions, and restores focus only after the removal pass. Hidden windows do not add damage. New clients can use freed client slots while retired IDs stay invalid. This slice changes the local renderer model and leaves endpoint, I/O, buffer teardown, and native process lifecycle to later integration.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 34 host tests. Three new cases verify ownership and stale clients, retained order and focus, and pixel-for-pixel comparison of a repaint after disconnect against a full reference of the surviving scene. Rustfmt, strict host and target Clippy, and the freestanding renderer build all exited 0. See `target/desktop-d517/validation.log`. Native display and IPC were not exercised.

## D-518 compositor window pointer capture

The renderer window stack now grants capture only to the live owner of the topmost window at a compositor-observed press. Capture routes all subsequent pointer positions to that exact window with signed, checked window-local coordinates, even outside the window or when another window is raised. Other clients cannot acquire or release its capture. Release, compositor input reset, hidden or removed windows, and client disconnect clear capture. Without capture, normal topmost hits apply. Compositor-owned windows can block pointer delivery to clients beneath them.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 37 host tests. Three new cases cover ownership and overlap, capture persistence through raising, hide/close/disconnect, replacement client isolation, compositor-owned hits, and checked signed-coordinate failures. Formatting, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d518/validation.log`.

This is compositor-local geometry and ownership policy. The session adapter must authenticate requests, supply genuine press events, and update the protocol router so queued deliveries remain generation-fenced. Platform input and QEMU display integration were outside this slice.

## D-519 compositor resize negotiation

The renderer now keeps one pending resize offer per client-owned window. The compositor supplies inclusive nonzero size constraints. A new offer replaces the previous generation, but claiming or cancelling that offer does not change the current geometry or damage. The exact live owner must commit the current ticket with a validated immutable software frame of the requested size. An accepted commit keeps the current window origin, marks old and new bounds, and consumes the ticket. Same-size replacement also marks the content dirty. Direct trusted resize, close and disconnect invalidate prior offers. Counter exhaustion preserves previously issued offers.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 41 host tests. Four new cases verify stale and mismatched proposals, wrong-owner rejection, exact damage only after acceptance, cancellation and teardown, safe counter exhaustion, and pixel recovery when the scene keeps presenting the old frame until the replacement arrives. Formatting, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d519/validation.log`.

The component is a compositor-local contract. Stable buffer ownership, message delivery and passing the accepted bitmap to the next repaint remain session responsibilities. Native display and QEMU desktop acceptance were not exercised.

## D-520 Silver Birch shell chrome geometry

The renderer now has a logical shell layout for a fixed 36-pixel top panel, the system menu button, caller-supplied clock and status entries, and a centered bottom Dock. The caller supplies app/status/menu counts and measured label widths. Narrow and short outputs expose only whole items that fit and report the visible counts. A visible Dock reduces the usable window area. A bounded menu popup has hit precedence over Dock and workspace. Padding and inter-item gaps consume chrome hits without selecting an app. The model neither generates device states nor supplies artwork or actions.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 45 tests. Four new tests cover edge-aligned layout, caller-owned items, exclusive hit regions and gaps, popup occlusion, narrow output, and equivalent logical hits on 100% and 150% displays. Formatting, strict host and target Clippy, and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d520/validation.log`. Native panel, popup actions, keyboard focus, and QEMU presentation remain outside this component check.

## D-521 damage-clipped Silver Birch shell painting

The software scene now paints the configured panel, Dock and menu after composing windows and before composing the cursor. A caller supplies the palette, selected app/status/menu slots and optional premultiplied bitmaps for actual shell items. No text or application/device state is inferred. Artwork must name an existing unique slot and fit its geometry. Validation completes before pixel writes. The popup is painted above Dock and workspace, and opening, closing or replacing shell chrome invalidates both old and new visible regions. To refresh artwork alone, reapply the shell configuration before repainting. The shell layout and software scene use the same pixel extent at this boundary.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 47 tests. Two new cases verify caller artwork and alpha, popup over Dock, panel over window pixels, exposed pixels after removal, untouched bytes outside damage and padding, and preflight rejection without modifying buffers or consuming damage. Formatting, strict host/target Clippy and the locked bare-metal build all exited 0. See `target/desktop-d521/validation.log`. Native input, asset deployment, scanout synchronization and QEMU desktop presentation remain outside this software test.

## D-522 mirrored titlebar controls and workspace placement

The renderer's window chrome model places Close outermost, Maximize or Restore in the middle, and Minimize innermost for both configurable sides. It returns complete nonoverlapping button rectangles with exclusive right and bottom edges. A titlebar too small for complete controls returns an error.

The placement policy proposes floating, maximized or left/right Snap bounds within the caller's shell workspace. It checks coordinate limits and minimum window sizes. Snap shares no pixels between halves, assigning the extra pixel to the right when the workspace width is odd. A proposal preserves the original floating bounds throughout Snap and maximize, then fits those bounds to the available workspace on restore. The session should adopt a proposal after its corresponding negotiated resize succeeds. This is geometry and action identification only. It supplies neither widget drawing nor actual window event handling.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 51 host tests. Four new cases cover mirrored button order and edge hits, shell panel and Dock insets, odd workspace division, minimum-size and overflow errors, and floating restore across workspace changes. Formatting, strict host and bare-metal Clippy and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d522/validation.log`. Native settings, input, and QEMU desktop acceptance were outside this check.

## D-523 bounded integer-time shell motion

The renderer's portable animation module interpolates position, size and opacity through integer smoothstep over a caller-provided millisecond clock. Durations are limited to 1–1,000 ms. A backward clock sample cannot rewind the visible state. Retargeting starts from the latest sample and invalid options leave the active transition intact. Reduced Motion applies the target in one sample and requires no follow-up tick. The sampler reports a conservative clipped union of the previous and new visible bounds, so a move or fade-out repaints any exposed pixels.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 55 tests. Four new cases cover exact endpoints and intermediate samples, backward time, damage and Reduced Motion, uninterrupted retargeting, extreme geometry and duration bounds. Formatting, strict Clippy for host and bare metal, and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d523/validation.log`. The software sampler does not schedule frames or delay action semantics. Session-level motion settings, compositor scheduling and QEMU presentation remain separate.

## D-524 pinned Fluent System Icons subset

`assets/icons/fluent/` contains 18 unmodified Microsoft Fluent System Icons from tag `1.1.348`, commit `b9d852d0c2b4d4a8e3c23873b83afae8964d74e1`. The selected Regular groups are Search, Settings, Dismiss, Subtract, Square, and Square Multiple at 16, 20 and 24 pixels. The original filenames, MIT LICENSE, upstream NOTICE and per-file SHA-256 values are preserved. [Microsoft source](https://github.com/microsoft/fluentui-system-icons/tree/b9d852d0c2b4d4a8e3c23873b83afae8964d74e1)

The offline `python3 assets/icons/fluent/verify.py` check passed for all 18 assets and both notice files, including exact dimensions and a path-only, no-external-resources SVG profile. Negative checks rejected mismatched view boxes, linked images, external paint URLs, and XML declarations. This slice does not change the central third-party notice or integrate icons into native views. No QEMU asset rendering was performed.

## D-524 follow-up on Bibata cursor provenance

The official [Bibata Cursor v2.0.7 release](https://github.com/ful1e5/Bibata_Cursor/releases/tag/v2.0.7) pins to `35ccfe209a808e40d6c2ca60a46cbe4faf68b690`. It publishes separate Modern Ice and Modern Classic Xcursor archives. The pinned repository contains [Modern SVG sources](https://github.com/ful1e5/Bibata_Cursor/tree/35ccfe209a808e40d6c2ca60a46cbe4faf68b690/svg/groups/modern) and an [Xcursor build configuration](https://github.com/ful1e5/Bibata_Cursor/blob/35ccfe209a808e40d6c2ca60a46cbe4faf68b690/configs/normal/x.build.toml). The inspected Git tree has a single root LICENSE and no separate asset license. Its project notice specifies GPL version 3 or later. [Pinned Bibata Cursor license](https://github.com/ful1e5/Bibata_Cursor/blob/35ccfe209a808e40d6c2ca60a46cbe4faf68b690/LICENSE)

No Bibata artwork or archive was imported. Under the M5 spec's licensing decision, proceed with original cursor artwork unless separately licensed source is cleared for the exact assets. The existing D-515 cursor composition can consume independently authored bitmaps with explicit hotspots; native asset verification remains pending.

The D-524 Fluent subset also passed offline verification from the exact Git archive at `2e4acd8abea6e43b16c8dba45a293fe70cb9ad3a`. Logs for the asset and negative fixtures, archived snapshot and lock checks are under `target/desktop-d524/`.

## D-525 bounded workspace selection and overview

The renderer's workspace model tracks up to eight local, non-recycled workspace identities and the live window stack's bounded window membership. It creates and removes empty workspaces, selects and wraps between them, and moves existing windows without changing their identity, owner, or painter order. Overview enumerates live members in actual back-to-front stack order, including the visibility flag. Closed or disconnected windows disappear from that view immediately and can be pruned to release membership entries. A workspace remembers its eligible focus and falls back to its frontmost visible live member when that choice is unavailable.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 59 host tests. Four new cases verify cycling and adjacent removal, real ownership and painter ordering across workspace moves, visible focus fallback, closed-window pruning and bounded identity behavior. Formatting, strict host and target Clippy, and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d525/validation.log`. The trusted compositor still owns authenticated session selection, presentation filtering, real overview thumbnails, and applying focus or visibility changes. No native input or QEMU graphics gate was exercised.

## D-526 bounded application launcher and stable search selection

`bnix_render::launcher` accepts up to 64 caller-supplied catalog entries in shell-provided order. Entries use nonzero, stable application IDs and optional categories. Duplicate IDs, blank or control-bearing names, and excessive input fail explicitly. Search uses locale-independent Unicode lowercasing, with bounded UTF-8 names and queries, without canonical normalization or language-specific collation. The active category and query constrain results. Keyboard navigation wraps while selection follows its application ID across filtering and catalog updates whenever that ID remains visible. An empty catalog or result set stays empty. A rejected replacement leaves the old view intact.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 63 host tests. Four new cases cover Cyrillic matching, stable selection after reordering and filter changes, normal wrap, zero and duplicate IDs, invalid-input recovery and exact capacity boundaries. Formatting, strict host and target Clippy and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d526/validation.log`. The model yields a selected ID rather than launching an app, listing installed applications or inventing entries. Native launcher actions, rendering and QEMU integration remain separate.

## D-527 original Liquid Silver wallpapers

`assets/wallpapers/` adds the first-party Liquid Silver source with distinct light and dark palettes and an offline Python standard-library exporter. Fixed-point cubic profiles, palette folding and ordered dithering generate opaque RGB PNGs at 3840×2160, 1920×1080, and 960×540. Artwork is abstract and contains no logos or text. Sources and reference hashes are tracked. Generated PNGs remain in ignored output.

On WSL2 with Python 3.12.3 and zlib 1.3, the independent decoder verified all six outputs, exact decoded RGB and compressed PNG hashes, expected upper-area light/dark ranges, and PNG integrity. Three negative fixtures rejected a bad chunk checksum, trailing data, and an oversized file. A separate 4K regeneration matched the original PNG and RGB hashes for both themes. The 4K light and dark PNGs are 1,602,363 and 1,313,300 bytes respectively. Both 960×540 previews were inspected visually. See `target/desktop-d527/validation.log`, `target/desktop-d527/repro.log`, and the tracked reference metadata. Native packaging and QEMU presentation were not exercised.

## D-528 portable Hybrid boot and Welcome contour

`bnix_render::boot_contour` models the approved Hybrid presentation without embedding artwork. Unknown work sweeps one short normalized segment on a 2.4-second cycle, splitting into at most two intervals at the closed-path seam. A genuine measurement of monotonically completed units from a fixed nonzero total draws a corresponding contour prefix. Invalid units, changed totals, regressing progress and backward clock input fail without mutating state. Neither elapsed time nor full measured completion establishes readiness.

An explicit session readiness signal permits reveal immediately. Full Motion briefly fades a frozen contour overlay while the ready surface is already available. Reduced Motion keeps unknown work static and reveals without an animation. Cancellation stops the animation and leaves diagnostics to the caller. The approved leaf source and existing exports remain unchanged. Mapping normalized distances onto the exact approved perimeter and wiring real readiness to a guest session remain separate.

On WSL2 with pinned Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 68 tests. Five new fixtures cover seam wrapping, monotonic measured units, explicit readiness and fade, immediate Reduced Motion, cancellation and clock limits. Formatting, strict host and target Clippy, and the locked `x86_64-unknown-none` build all exited 0. See `target/desktop-d528/validation.log`. No logo rasterization, kernel display or native QEMU presentation was exercised.

## D-529 original Sculpted icons and pointer artwork

This isolated slice starts at `3103282`. `bnix_render::desktop_art` supplies editable Rust shape definitions for four original freestanding B-nix Sculpted objects: Files, Terminal, Settings and Store. It also defines one original arrow with contrasting light and dark treatments. The pointer shapes use independently authored coordinates. No Bibata, Microsoft or Apple asset was used.

The public `paint_icon` and `paint_cursor` functions composite into checked premultiplied RGBA/BGRA slices at signed origins, using a deterministic 4×4 integer sample grid. Supported bitmap edges are 16–128 pixels. Cursor metadata reports its square size and scaled hotspot separately from clipping. Callers may cache transparent painted surfaces or compose directly. The Store artwork does not imply a working Store feature, and further cursor shapes and native selection are separate work.

On WSL2 with Rust 1.88.0, the locked offline renderer suite passed 72 host tests. Four new cases check deterministic distinct icons at 16/24/32/48, transparent corners and premultiplied edge coverage, the cursor hotspot and contrasting face/outline, channel conversion, clipping and odd-pitch canaries, and invalid bounds. Formatting, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build all exited 0. The Rust painter also generated a host contact sheet on both light and dark backgrounds for visual inspection. Logs and the untracked preview are under `target/desktop-d529/`. No native painting or M5 gate was exercised.


## D-530 Calculator, Editor and Task Monitor artwork

The original B-nix Sculpted set now includes `Icon::Calculator`, `Icon::Editor` and `Icon::Monitor`. The Calculator has a sage display and tactile key grid. The Editor pairs a folded silver page with a green stylus. The Task Monitor pairs a dark display and bright activity trace with a silver stand. All three reuse the existing integer sample grid, compositor, size limits and premultiplied pixel format.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 74 tests. This includes distinct, deterministic output at 16, 24, 32 and 48 pixels, reference transparency and material contrast, and existing clipping and pitch checks. Formatting, locked offline host and freestanding Clippy with `-D warnings`, and the `x86_64-unknown-none` build exited 0. The 16 and 48 pixel contact sheet was visually inspected on Silver White and Midnight Graphite backgrounds. See `target/desktop-d530/validation.log` and `target/desktop-d530/preview.png`. The host Dock and Launcher can map the three app IDs to these variants. Transparent asset export and native QEMU presentation remain separate.


## D-531 exact opaque occlusion in software scene repaint

A visible window can initialize a dirty rectangle when the window covers it completely and every corresponding source alpha byte is 255. The scene directly copies that rectangle, converting channel order as needed, and composes only the layers above it before shell and cursor composition. If the frontmost covering candidate fails the opacity check, the scene may seed the rectangle from an opaque backdrop and blend every window in normal order. A translucent backdrop retains background fill and source-over compositing. The scene validates the complete frame set before repainting. Opacity is checked against the current frame for each dirty rectangle without caching caller claims.

On WSL2 with Rust 1.88.0, the locked offline renderer suite passed 76 tests. Reference tests cover clipped offscreen sources, partial overlap, one translucent pixel, odd pitches, channel conversion, and exact dirty output. Formatting, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d531/validation.log`.

A local scalar `rustc -O` microbenchmark compared the pre-change `178a5bd` against the new renderer at 1280 by 720, after five warmup frames with three 40-frame runs per case. Median times were 5.152 to 1.859 ms per frame for opaque backdrop only, 17.660 to 1.890 ms for three fully overlapping opaque windows, and 18.179 to 14.691 ms with one translucent pixel in the final window and an opaque backdrop. These numbers describe full invalidation on this host. A late opacity rejection performs a read pass before blending. See `target/desktop-d531/bench.rs` and `target/desktop-d531/benchmark.log`. Native display and QEMU were outside this checkpoint.


## D-532 workspace-local keyboard window navigation

`Workspaces::next_window` chooses the next or previous visible live member of the active workspace using stable membership slots. Raising the selected window through `WindowStack::focus` does not change subsequent navigation order. Navigation wraps and starts from the requested end when the current focus is ineligible. Pruned slots may be reused by newly tracked window identities. The caller owns focus authorization and the keyboard binding.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 78 tests. New fixtures raise every selected window through repeated forward and reverse cycles and cover hidden, closed, untracked and other-workspace windows, replacement identities and empty or single-member workspaces. Formatting, strict locked offline host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d532/validation.log`. Host preview bindings and QEMU presentation remained outside this checkpoint.


## D-533 GUI fixed-header length preflight

`bnix_gui_protocol::frame_length` checks exactly the 16-byte fixed header before a receiver reserves payload space or copies payload bytes. It accepts declared total lengths from 16 through 4096 bytes and checks the magic, framing version and reserved header bits. The common parser also serves complete-frame decoders, preserving the priority of actual frame limits, truncation, magic, framing version, declared limit, exact extent, reserved bits, opcode and typed payload validation. The receiver still has to decode the complete frame and apply endpoint identity, negotiation and resource policy.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol` passed 32 tests. Targeted fixtures exercise every partial header, trailing bytes, inclusive limits and combined malformed fields. Formatting, strict locked offline host and freestanding Clippy, and the `x86_64-unknown-none` build exited 0. See `target/desktop-d533/validation.log`. Native endpoint wiring and QEMU acceptance remain separate.


## D-534 window-local damage routing

`WindowStack::invalidate_regions` validates up to 32 window-local rectangles against the current frame extent and live window ID before touching output damage. It translates valid visible regions at the window's current origin using wide arithmetic, then clips them through the existing output tracker and its full-output fallback. Valid damage to a hidden or fully off-screen window leaves the output unchanged. The trusted caller still checks window ownership and the current attachment generation, including same-size replacement, before submitting the batch.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 82 tests. New fixtures cover partially off-screen windows, extreme coordinates, atomic rejection, old dimensions after resize, a removed identity, hidden windows, tracker fallback and exact single-pixel repaint under a translucent window. Formatting, strict locked offline host and freestanding Clippy, and the `x86_64-unknown-none` build exited 0. See `target/desktop-d534/validation.log`. Native frame delivery and QEMU presentation remain separate.

## D-535 authenticated session buffer pool shutdown

The compositor's per-session GUI buffer pool now has an idempotent, terminal shutdown request. It rejects further attachments, submissions and read starts while allowing the owner to discard queued commits and complete active readers using the original exact tokens. Busy buffers cannot be detached. Shutdown completes only after every slot is detached. The owning compositor still selects the authenticated pool, cancels its own pending jobs, retires snapshots or mappings, and suppresses notifications to disconnected endpoints.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-gui-protocol` passed 34 tests. The teardown fixtures check queued and running work, replayed completions, late starts, idempotency and unaffected sibling pools. Formatting, strict locked offline host and freestanding Clippy and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d535/validation.log`. Native IPC disconnect delivery and QEMU acceptance remain separate.

## D-536 transactional software scene output replacement

`Scene::reconfigure_output` validates a replacement extent and, when supplied, matching shell chrome before selecting the new output and cursor. Success marks the complete replacement output dirty. Existing windows, ownership, stack and focus order, geometry, and pending resize offers survive the switch. Window positions are clipped against the new output immediately. Policy for moving and resizing applications after a mode change belongs to the caller.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 84 tests. New fixtures compare shrink and grow repaint against reference pixels, verify odd stride and retained resize offers, reject stale output buffers, and verify rollback for invalid shell or extent. Formatting, strict locked offline host and freestanding Clippy, and the `x86_64-unknown-none` build exited 0. See `target/desktop-d536/validation.log`. Hardware mode setting, native shell reflow and QEMU presentation remain separate.


## D-537 output reflow with negotiated window dimensions

`Placement::propose_with_limits` uses the same inclusive `ResizeLimits` as the managed window resize offer. The caller can reflow its current mode into a changed work area. Snap and maximize proposals require the entire assigned rectangle to fit the negotiated dimensions, so an impossible proposal leaves the previous placement available. Floating restore may shrink to the work area and maximum client size while retaining the original rectangle for a later restore. The existing minimum-only proposal API remains supported.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 86 tests. New fixtures cover offset and odd-width work areas, exact managed resize offer dimensions, minimum and maximum failures, and recovery of floating bounds as constraints relax. Formatting, strict locked offline host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d537/validation.log`. Native geometry selection, resize commit and QEMU remain separate.

## D-538 bounded session notification inbox

`bnix_render::notifications::Inbox` owns up to 16 notices, with at most three per source identity. It retains bounded UTF-8 title and body text, supplies stable non-recycled IDs and displays history newest first. Quota or capacity errors preserve existing notices. The trusted shell may dismiss one notice or clear history.

A new inbox starts hidden. A locked session may present anonymous placeholders under explicit policy. Placeholders contain no source identity, notice ID or text. Do Not Disturb suppresses toasts while keeping unlocked history. UI code should recheck presentation policy before drawing a pending toast and remove rendered or cached content at lock transitions. The trusted adapter still assigns authentic source identities, supplies current lock state and schedules or rate-limits delivery.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 87 tests. New tests cover source and total quotas, stable IDs through dismissal and exhaustion, UTF-8 limits, control rejection, anonymous redaction and live toast suppression. Formatting, strict locked offline host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d538/validation.log`. Native providers, shell integration and QEMU acceptance remain separate.


## D-539 bounded per-source notification admission

`notifications::admission` supplies a separate shell policy for untrusted notification admission. Each authenticated source can admit a configurable burst of one through eight notices during a sliding interval of nondecreasing caller-supplied ticks. Counters track accepted posts separately from inbox history, so dismissing or clearing notices does not release a source's allowance. The 32-slot identity table reuses expired entries and refuses new sources while every slot has live counters. A rejected inbox post consumes no allowance. The trusted adapter must retain the limiter for its session, supply stable source identities and feed it a monotonic clock.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 90 tests. New fixtures cover exact expiry, denial of rollover bursts, sibling origins, source table exhaustion and reuse, failed posts, backward observations and ticks near the integer limit. Formatting, strict locked offline host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d539/validation.log`. Native producer integration and QEMU verification remain separate.


## D-540 Rust notification center integration

The live host session now uses the renderer inbox and sliding-window admission. It queues actual local shell changes from one trusted Desktop source, with no external app or service adapter. The panel supports Do Not Disturb, individual dismissal and clearing history. The event-driven Rust viewer draws a toast for an admitted notice while unlocked. The three-second deadline applies at the next redraw, since the viewer has no independent refresh timer. The preview hides notification history while locked and does not replay notices submitted under Do Not Disturb or lock. Captures remain deterministic.

Command-driven overlay transitions clear the prior pointer targets immediately. A click before the new view is drawn cannot invoke controls from the previous view. The rendered preview Resume button still returns to the same host session.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p xtask` passed 48 tests. The host tests exercise painted toast opening, dismissal, Do Not Disturb, lock and Resume, and the pre-paint stale-control case. Strict locked offline Clippy and formatting exited 0. Incremental and profile debug output were disabled to conserve disk space. See `target/desktop-d540/validation.log`. No new browser captures, native notification service or graphical QEMU run were used.


## D-542 compositor-owned modal routing

The window stack can create one live modal child per visible parent under the same authenticated client. New modal identities inherit an existing parent, bounding nesting by the window capacity and preventing cycles. Foreground focus requests resolve to the deepest modal. Background modal creation preserves unrelated window order and focus. A blocked parent hit consumes the geometric target without delivering input to the parent or another layer, and a new modal cancels capture held by its direct parent.

Focused modal closure restores the parent, and an open chain must be unwound from its leaf before hiding or closing the parent. Disconnect removes the complete same-client chain and capture while preserving other clients. Toolkit widget focus, workspace integration and authenticated native IPC remain caller concerns.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 94 tests. New fixtures cover nested focus restoration, parent and unrelated pointer routing, an overlapping foreground sibling, capture cancellation, foreign and stale ownership, atomic rejection and disconnect recovery. Formatting, strict locked offline host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d542/validation.log`. No desktop preview or QEMU paths were changed or exercised for this slice.


## D-543 modal-aware workspace focus and membership

The compositor exposes both the top-level focus identity and the actual keyboard target. A workspace tracks each top-level window once and its overview includes the live modal chain in painter order. A modal cannot be tracked or moved independently of its root. Keyboard cycling visits each root once, continues from the root of a focused modal, and resolves the selected root to its current live leaf. Remembered focus stores the root so dismissing or replacing a dialog does not lose the selection. The caller still applies visibility and focus when changing workspaces.

On WSL2 with Rust 1.88.0, `cargo test --locked --offline -p bnix-render` passed 96 tests. New fixtures exercise forward and reverse traversal with nested dialogs, rejection of independent modal membership, workspace moves, restoration after modal replacement, and fallback after disconnect. Formatting, strict locked offline host and freestanding Clippy, and the locked `x86_64-unknown-none` build exited 0. See `target/desktop-d543/validation.log`. The host and native workspace controllers and QEMU were outside this checkpoint.
