# Six-role parallel development

The owner's six-role assignment supersedes the original four-role roster and concurrency policy. [The original execution plan](EXECUTION_PLAN.md) preserves the approved M3–M9 direction and Appendix A. [The M5 specification](../M5_DESKTOP_SPEC.md) and [master acceptance gates](../SPEC.md) continue to govern delivery.

The [owner-approved M5/M7/M8/M10 plan](M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) pauses Role 02 implementation and low-level platform changes in this cycle. Role 03 owns shell and compositor components, Role 04 owns offline package policy and installer planning, Role 05 owns Toolkit, app views and the SDK scaffold, and Role 06 verifies the integrated artifacts independently. The lead serializes shared workspace, packaging and CI changes. Native milestone gates still apply.

Prioritize native-ready Rust components. Maintain the Desktop Host Preview for visual checks and regression testing using the shared renderer and Toolkit. Budget roughly five percent of team effort for preview-specific maintenance unless testing is blocked. Rotate preview maintenance through the existing roles.

| Role | Exclusive responsibility | Work available before downstream gates |
| --- | --- | --- |
| 01 Lead | Integration, shared ABI/CI/runner, acceptance evidence and milestone ownership | Native runtime, shared runner and serialized review |
| 02 Kernel | Scheduling, process lifecycle, blocking IO, IPC, memory, SMP | PIT preemption and wait membership |
| 03 Graphics | Renderer, compositor, GUI wire protocol, window management, Desktop Shell and acceleration | Checked surface and damage messages, geometry and independent backend contracts |
| 04 Platform | Bus and storage drivers, VFS, network, updates, installer and peripherals | Read-only VirtIO wire checks and split-ring policy |
| 05 Apps | UI toolkit, design system and components, fonts, icons, cursors, localization, Files, Terminal, Settings, Calculator, Text Editor and Task Monitor | Calculator engine, Silver Birch tokens and independent focus model |
| 06 QA | Independent testing and defensive review, QEMU automation, stress, leak checks, performance, regression and build reproducibility | Verify artifacts, rerun QEMU profiles and review proposed kernel transitions |

Graphics hands Silver Birch theme tokens to Apps after D-506. Desktop Shell and compositor policy stay with Graphics. Toolkit components and application logic stay with Apps. QA owns independent tools under `tools/qa/`; the lead owns the shared `xtask` and CI integration. QA sends kernel findings to the responsible worker for fixes, then independently rechecks them.

Run up to three specialists in this environment. When a specialist reaches a verified checkpoint, schedule the next independent assignment from the [board](BOARD.md), reuse the specialist's identity and worktree, and maintain the exact handoffs. Production integration remains gated M3 through M9 in order. Freestanding component tests verify their declared scope.
