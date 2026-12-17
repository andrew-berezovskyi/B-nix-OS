# Native integration gates for high-level components

The [parallel plan](coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) allows independent host preparation while low-level implementation is paused. Normal-image acceptance follows [the master specification](SPEC.md).

| Track | Verified host boundary | Required native providers and acceptance |
| --- | --- | --- |
| M5 desktop | The preview adapter sends browser input to the in-tree compositor, window stack and Toolkit rasterizer. Both dark and light captures use real software frames. Welcome, notifications and lock are session-local. | A normal-image Ring 3 compositor with safe framebuffer handoff, authorized input, versioned shared-surface transport, and app process ownership. A trusted session service must own login, locking and credential input. Verify both themes and locales and application lifecycle in the guest. |
| M5 applications | Files and Store use explicit fixtures. Terminal uses bounded preview commands. Settings applies appearance to the current in-memory session. | Authenticated VFS and clipboard providers, real terminal process and I/O or PTY, preference persistence, service capability discovery, per-app termination and resource recovery. Test actual file changes and preference recovery on restart. |
| M7 Store and packages | Package metadata, selected candidate, dependency plan, and final qualified graph can be bound to an immutable supplied catalog and installed snapshot. Offline Store details show installation as unavailable. | Authenticate catalog and release payloads, verify bytes and archive metadata, apply a reversible transaction on durable storage, launch installed packages through process policy, and recover after interrupted updates. A checksum alone supplies integrity evidence. |
| M8 Setup | The host renderer shows typed setup stages, one disposable fixture descriptor, plan review, Live Mode, cancellation and the missing-executor state. | Trusted storage discovery and identity, actual ownership and capacity verification, approved plan-to-service authorization, writes with recovery on disposable media, and local user provisioning. Test under QEMU before any physical-media acceptance. |
| M10 SDK | A static Rust CLI payload and staged manifest are validated by the same ELF and package parsers as the project. | Expose supported versioned APIs, independent graphical app service providers, and a native package launch path. Verify the SDK payload as a separate guest process when the runtime admits it. |

## M5 integration sequence

1. Complete the deferred framebuffer ownership and scoped user mapping checkpoints under the [kernel handoff](RESUME_KERNEL.md).
2. Connect the existing compositor contracts to native transport, input and buffer ownership. Bring up normal-image readiness and headless fallback in QEMU.
3. Connect app adapters to actual services. Preserve focus, input and display isolation across app failure, lock and logout.
4. Use native QEMU screenshots with functional assertions for window interaction, both locales and themes, restart and cleanup. Keep local PNG replay as separate evidence for painting and interaction logic.

The [installer execution coordinator](coordination/agents/04-m8-execution.md) binds acknowledgements to an approved fixture, an exclusive service lease and a specific operation. The native executor must authenticate those acknowledgements, perform the installation and verify the reboot. The separate Live request carries the selected locale and keyboard to a future session service and clears any installation draft.
