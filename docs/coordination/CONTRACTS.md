# Cross-team contracts

| Boundary | Accepted contract | Next dependency |
| --- | --- | --- |
| Native process entry and syscalls | [ABI v1](../ABI.md) and [ADRs 008–011](../DECISIONS.md). Independent lower-half mappings, checked user copies and explicit cleanup. | K-301 defines extended-state ownership. Scheduled context and syscall changes need explicit ABI review. |
| Native shared memory and IPC | No wire contract has shipped. The master specification requires bounded, capability-checked queues and buffers with enforceable ownership. | Scheduled processes, waits and handle lifetimes. The lead assigns syscall IDs after their contract is reviewed. |
| Block, device and VFS | P-401 consumes a bounded immutable header/table with declared geometry. No device IO or on-disk write policy is implied by parsing. | Agree on sector units, rights, completion and teardown before attaching a parser to a real device. |
| Display, input and services | The boot framebuffer remains diagnostic. D-501 operates on a bounded byte buffer and stays independent of devices, IPC and libraries with a host OS dependency. | The [M5 desktop specification](../M5_DESKTOP_SPEC.md) defines the Ring 3 compositor, authorized presentation, input routing, authenticated sessions and service gates. |

Each worker proposes cross-boundary changes to the lead. The lead owns shared manifests, ABI numbers, CI and integration.

The VirtIO queue model validates relationships within one request. Before real transport integration the DMA owner must keep all active buffers and ring structures disjoint until acquire-ordered completion or a confirmed device reset. The damage parser accepts validated surface dimensions. The eventual compositor must bind each decoded message to the same surface generation before applying it after resize or replacement.
