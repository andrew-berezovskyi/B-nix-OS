# Native integration gates for high-level components

The [parallel plan](coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) allows independent host preparation while low-level implementation is paused. Normal-image acceptance follows [the master specification](SPEC.md).

For exact component revisions, provider contracts, integration conflicts and acceptance tests, use the [native integration master plan](NATIVE_INTEGRATION_MASTER_PLAN.md). Low-level work resumes only after owner authorization under the [M4 integration handoff](M4_RESUME_AND_INTEGRATION.md).

| Track | Verified boundary | Required native providers and acceptance |
| --- | --- | --- |
| M5 desktop | The Rust compositor and Toolkit paint two themes and locales, with exact replacement-frame placement and shared scale input mapping. Dock rendering and hits use stable app identities. Lock and Welcome cover frames omit open applications and workspace state. | A normal-image Ring 3 compositor with safe framebuffer handoff, authorized input, versioned shared-surface transport and app process ownership. A trusted session service owns login and locking. The presenter must provide actual completed frame observations before using automatic effect selection. |
| M5 applications | Files provides separate tabs and panes against an explicit fixture provider. Terminal uses bounded preview commands and scrollback. Settings applies appearance to the in-memory session. | Authenticated VFS and clipboard, real terminal process and I/O or PTY, persisted preferences, service capability discovery and application termination. Verify file changes and preference recovery after restart. |
| M7 Store and packages | The local Linux CLI authenticates the catalogue under the exact durable checkpoint. Verified plan admission binds staged payloads and capacity to the current Stage ticket. The hosted Store uses explicit fixtures. | Provision trusted keys and time, add the authoritative installed database and reserve staging capacity, recover interrupted updates and launch installed packages through native process policy. A checksum alone supplies integrity evidence. |
| M8 Setup | The host renderer exercises fixture plan review and typed Live Mode. OVMF boots the normal shell from a prepared GPT/FAT32 VirtIO disk without optical media. The first-run model checks an installation-bound draft and gives a preference receipt after an exact acknowledged commit. | Trusted storage discovery, target ownership, capacity and plan authorization, installation and recovery on disposable media, and native consumption of first-run drafts and preference receipts. Local account provisioning has separate acceptance. |
| M10 SDK | Separate QEMU images run the staged CLI and recorded freestanding Silver Birch UI ELF as their initial Ring 3 processes using the normal kernel. The UI sample verifies controls and the approved contour in process memory. | Expose supported versioned APIs, GUI IPC with output presentation and a native launch path for an installed application in a running guest. |

## M5 integration sequence

1. Complete the deferred framebuffer ownership and scoped user mapping checkpoints under the [kernel handoff](RESUME_KERNEL.md).
2. Connect the existing compositor contracts to native transport, input and buffer ownership. Bring up normal-image readiness and headless fallback in QEMU.
3. Connect app adapters to actual services. Preserve focus, input and display isolation across app failure, lock and logout.
4. Use native QEMU screenshots with functional assertions for window interaction, both locales and themes, restart and cleanup. Keep local PNG replay as separate evidence for painting and interaction logic.

The [installer execution coordinator](coordination/agents/04-m8-execution.md) binds acknowledgements to an approved fixture, an exclusive service lease and a specific operation. The native executor must authenticate those acknowledgements, perform the installation and verify the reboot. The separate Live request carries the selected locale and keyboard to a future session service and clears any installation draft.
