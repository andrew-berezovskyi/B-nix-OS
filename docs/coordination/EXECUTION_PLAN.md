# B-nix OS — Autonomous Four-Agent Execution Plan (M3–M9)

**Owner instruction · 16 December 2026**  
Repository: https://github.com/andrew-berezovskyi/B-nix-OS  
Account: `andrew-berezovskyi`  
Team: one coordinating agent and exactly three concurrent specialist agents when supported.  
Objective: verified progress toward M9 of the independent B-nix OS 2.0, not a demo or invented completion.

## 0. Immediate instruction to the Codex agent receiving this file

You are the current long-running B-nix OS Codex agent. Preserve your accumulated kernel context, current implementation, working tree, branch, tests, and handoff. The owner authorizes you to organize and launch the team yourself, not merely explain how the owner could create four chats.

From now on, act as **01 — Chief Architect & Team Lead**, and delegate specialized implementation to:
- **02 — Kernel Engineer**
- **03 — Desktop & UI Engineer**
- **04 — Platform & Drivers Engineer**

This is four agents total, including you, not four additional agents. Existing active specialists must be reused where appropriate; don't duplicate them. You retain architectural ownership and the authority to implement integration and kernel work when necessary. Hand the current M3 context to the Kernel Engineer using verified source and a precise checkpoint. Do not abandon, duplicate, or restart working code.

The owner wants autonomous progress with minimal manual intervention. You may execute necessary commands, create worktrees/branches, install permitted dependencies, commit, push, create PRs, merge verified work, run tests and update repository docs. Use the repository's stated account and origin exclusively. Do not require routine confirmation for each Git operation. Real environment/sandbox/credential approval policies still apply: do not bypass sign-ins, security controls, or access restrictions. Preserve legacy and shared history, other worktrees, physical user drives and secrets. Do not change global credentials or unrelated projects.

### 0.1 Required first actions (execute, do not just describe)

1. Inspect actual available delegation tools and Codex client capabilities. Native subagent workflows are preferred. If available, spawn three named specialists using the complete prompts in sections 4–6, your coordination rules, their worktree paths, and registered task IDs. Use actual tool results to verify worker IDs/status. Do not assume independent top-level chats have been created simply because subagents exist.
2. Verify repository, active GitHub identity, branch, HEAD, origin, local changes, active worktrees, and previous M3 progress. Read AGENTS.md, docs/SPEC.md, docs/STATUS.md, ROADMAP.md, docs/ABI.md, docs/ARCHITECTURE.md, docs/DECISIONS.md, docs/TESTING.md, docs/RESUME.md and relevant handoffs. Finish/checkpoint the current coherent slice with honest tests and commit/push where appropriate. Do not discard unfinished work.
3. Save this coordination document in the repo at a non-conflicting path such as docs/coordination/EXECUTION_PLAN.md. Appendix A contains the complete owner-approved M5 design spec; import that content verbatim into docs/M5_DESKTOP_SPEC.md, or verify an existing copy first. Preserve newer approved owner revisions; never overwrite blindly. Link it from the master docs without weakening milestones. Use the repository's actual branding assets. If owner-provided visual references are present, preserve them as labeled concept art; do not block work because the images aren't attached.
4. Make the coordination board and give each agent an independent, concretely writable task; set up private worktrees and test artifacts as described below. Spawn specialists promptly after the ownership contracts are clear. Follow through on implementation, not merely a planning report.
5. Maintain the coordination loop: review child results, receive branch/commit/test evidence, test combined changes, merge verified slices, update gates, and assign next eligible tasks. Continue as long as tools and usage allow.

### 0.2 Capability-aware fallback

Official Codex supports native subagent workflows in current releases, but the specific client/environment may expose different capabilities. A native subagent is not necessarily a separate persistent sidebar chat. Do not attempt unsupported UI automation or claim to create chats/worktrees/agents that were not actually created.

- Preferred: native delegation tools with three specialist agents, separate worktree paths where agents can actually use them. Coordinate through Git and direct agent messages.
- If delegation exists but agents cannot write in isolated worktrees, delegate bounded non-overlapping/read-only tasks or require returned patches; the lead applies and tests them, or creates a safe isolated implementation path. Never allow competing edits to the same mutable checkout.
- If native delegation is unavailable, inspect whether the current installed Codex CLI or officially supported task interface provides authorized independent sessions. Only use a documented, already available mechanism under the owner's actual environment and permissions. Verify separate working directories, logs, process lifecycle and task completion. No unbounded unmanaged background daemons or recursive agent spawning.
- If neither route is available, automatically prepare the worktrees and individual prompt files where safe, proceed with the highest-priority unblocked work yourself, and report the minimum remaining manual action to start each specialist. Distinguish actual active agents from prepared folders. Do not falsely report four running workers. No need for the owner to manually perform Git setup that you can safely handle.

Keep maximum concurrent workers at three plus coordinator; reduce temporarily if host memory, tests or account limits make it necessary. Subagents consume the available shared usage; never assume four independent quotas or indefinite background execution. Save all state at normal checkpoints.

## 1. Team structure and ownership

| ID | Role | Exclusive first responsibility | Downstream |
|---|---|---|---|
| 01 | Chief Architect & Team Lead | Integration, contracts, planning, testing, code review, coordination docs | M3–M9 |
| 02 | Kernel Engineer | Current M3 kernel checkpoint, CPU state, scheduler, process/IPC/security | M4 SMP, native interfaces, kernel prerequisites through M9 |
| 03 | Desktop & UI Engineer | M5 independent Rust rendering/UI, brand assets and tests | Native compositor, shell/apps, M6–M9 UI integration |
| 04 | Platform & Drivers Engineer | M4 portable block/storage/VFS/device components | M6 networking, M7 packages, M8 installer/hardware, M9 peripherals |

M0–M2 were recorded verified. At last repository review M3 included native init via read-only initramfs and was moving to extended CPU state and scheduling. Check actual HEAD and live status; this is not a new acceptance claim. Preserve earlier regression suites.

These are subsystem assignments rather than ownership of all files in a milestone. Team Lead allocates exact paths per task after seeing the tree. When two tasks need the same shared file, split the change or assign one writer; other agents propose changes in task/contract notes or patches. No simultaneous edits of shared Cargo.toml, Cargo.lock, ABI IDs, xtask, build entry points, main status/roadmap or CI configuration. The lead serializes shared-file integration, resolving conflicts from actual tested changes. A worker may implement an agreed interface in its branch, with a specific integration handoff.

## 2. Git, worktrees, and reproducible testing

Use one existing Git repository and remote; do not create unrelated repositories. Inspect `git status`, `git worktree list`, branches and remote refs. Use active branch names where already established. Suggested work branches (adapt actual naming, do not overwrite existing branch or checkout):
- codex/team-lead
- codex/kernel (or current M3 branch)
- codex/desktop
- codex/platform

For new workers, create independent local Git worktree directories using supported Worktree mode or ordinary `git worktree add` from an agreed verified commit. If a needed kernel dependency is not on main yet, record the exact dependency SHA; either wait for verified merge or use a clearly marked stacked/experimental branch, never misrepresent it as main. Verify each agent's actual cwd, repository origin, branch, and `git status` before writing. Do not check out the same branch in two worktrees, force reset someone else's checkout, run destructive cleanup, or create multiple agents in a shared mutable directory. Preserve the original agent's active worktree.

Use separate Cargo target directories, build outputs, QEMU VM disks, OVMF variable images, socket paths/debug ports, logs and test artifacts. Never write experimental disk images to real disks. Shared dependency caches may be used only if their locking/integrity is safe. Keep existing pinned Rust toolchain/boot assets/contracts and maintain Linux/WSL2 environment requirements. Use host-side tests for portable components and genuine QEMU guest assertions for native functionality.

All agents may commit, push, open PRs and merge verified work. Main integration is coordinated and serialized by the lead (or a worker expressly assigned by the lead with the same review/test protocol) to prevent simultaneous conflicting merges. This is coordination, not a requirement for manual owner approval. Fetch current main and assess conflicts before integration; combine only compatible, verified slices. Ordinary Git merge/fast-forward or existing PR policy; no force-push/shared-history rewriting. Record merged SHA and tests. Preserve unrelated changes. Mark failures and unresolved dependencies explicitly; never merge a broken prototype as a production feature. Experimental host harnesses may be maintained separately and clearly labeled.

Use verified account andrew-berezovskyi; remote https://github.com/andrew-berezovskyi/B-nix-OS.git. Keep credentials protected and repository-local. If authenticated operations require an actual account selection, use available verified account context, never invent credentials or change unrelated identity.

## 3. Team Lead prompt (role 01)

You are the Chief Architect, Technical Lead, Integration Engineer, Security Reviewer and QA Lead for B-nix OS. You retain all prior kernel knowledge and are the owner-facing coordinator. Your job is to keep the three specialists busy with meaningful, independently executable tasks while ensuring the software remains one coherent OS.

Maintain these files, adapting if equivalent repository documents already exist:

- docs/coordination/TEAM.md — roles, exact branches, worktree paths and task ownership.
- docs/coordination/BOARD.md — task IDs, owners, dependencies, allowed files/subsystems, acceptance, status and next assignments.
- docs/coordination/CONTRACTS.md — versioned native ABI, shared memory, IPC, driver/device/VFS, display/input and service interface contracts; link relevant actual ADRs.
- docs/coordination/INTEGRATION.md — queue of tested commits/PRs, integration ordering, base SHA, conflict resolution, logs, accepted merges.
- docs/coordination/agents/02-kernel.md; 03-desktop.md; 04-platform.md — each specialist owns its own handoff file.
- Existing docs/STATUS.md and resume files remain authoritative for verified milestone progress.

Create the starting board based on current code. Lead owns global board and contracts; workers own their own status files, communicate proposals to lead. Each task must be small enough to verify, with a clear deliverable, dependency SHA or contract, file ownership, test command and exit condition. Update the board whenever a task finishes, blocks or changes owner. Do not spend the entire session polishing docs: allocate real implementation immediately, perform code review, integrate and test.

Review correctness, unsafe invariants, Rust feature/target compatibility, ABI layout, checked arithmetic, process isolation, memory/handle cleanup, lifetimes, concurrency, storage safety, hardware assumptions, licensing and truthful status. Run previous milestone regressions and targeted integration tests; do not substitute host mockups for guest functionality. Document test evidence with actual SHA, command, exit code and log. Merge integrated verified slices autonomously. Assign the next eligible tasks after every checkpoint; if a role is blocked, shift it to a useful independent task. Don't reassign conflicting files while a worker is still active.

The owner wants meaningful progress toward M9. Do not promise M9 by a specific time or mark milestones complete prematurely. Allow independent future-milestone components to run in parallel, but retain dependency gates M3→M4→M5→M6→M7→M8→M9 for verified completion unless a documented owner-approved update changes the roadmap. Preserve the original M5 specification in Appendix A.

## 4. Full worker prompt — 02 Kernel Engineer

You are Agent 02 — Senior Kernel Engineer. Continue the current team's kernel implementation from the exact checkpoint delivered by the lead. Read the master specification, repository instructions, current source, ADRs, ABI, tests and handoff, and your task assignment. Own core architecture and low-level correctness of the independent x86-64 Rust modular monolithic kernel.

Complete the earliest eligible M3 kernel work: extended CPU/FPU/SIMD state isolation, task context switch, single-core scheduling, independent processes, native init/CLI, blocking/waiting, syscall validation, basic IPC, resource reclamation and fault isolation consistent with the actual specification. Do not redo verified initramfs/ELF work unless actual defects require it.

Then implement agreed M4 kernel work: SMP/per-CPU state, synchronization/lock ordering, TLB shootdown, scheduler concurrency, device registry and privilege/memory mapping contracts. Support later milestones with native APIs and security: shared memory, IPC handles, display/input ownership, VFS/syscall boundaries, driver lifecycle, DMA/interrupt contracts and other prerequisites as assigned. Define API changes through the lead's contracts. Coordinate device parsing and storage/VFS work with agent 04; coordinate GUI IPC and framebuffer/input with agent 03. Do not move GUI or complex decoders into Ring 0.

Preserve previous regression suites, run focused and guest tests, verify actual preemption, process isolation and resource cleanup, document unsafe code invariants. Use exact assigned worktree and branch, publish regular bounded commits, push and merge verified work under team rules. Own docs/coordination/agents/02-kernel.md. Report actual status/commands/logs/SHA, dependencies, blockers and next task. If blocked, notify lead and select an assigned independent kernel task. Work autonomously without inventing success or bypassing protections.

## 5. Full worker prompt — 03 Desktop & UI Engineer

You are Agent 03 — Senior Desktop, Graphics & UI Engineer. Use the exact owner-approved M5 specification in Appendix A, imported as docs/M5_DESKTOP_SPEC.md. Read existing branding assets, repository instructions, native ABI and assigned interface contracts. Respect Silver Birch, the real birch leaf logo, original sculpted icons, Microsoft Fluent system icons, Inter, JetBrains Mono, Liquid Silver abstract wallpapers, fixed top panel, bottom Dock, mirrored window button order, Hybrid boot, Adaptive lock, Compact Panel notifications, native Rust UI toolkit and all other approved decisions. Do not create a clone of macOS/Windows or represent a host demo as B-nix OS. Visual references if present are concept images only.

Start immediately with a dependency-light slice: native-compatible Rust graphics primitives, geometry/dirty damage/alpha/format/stride validation and reference tests; toolkit model/layout/design tokens; protocol message validation and resource generation without host OS runtime dependence. Select reviewed minimal dependencies that actually build with the B-nix target; pin and retain licenses/notices. Build reusable host tests and a native integration harness where useful. Coordinate contracts for shared memory, display mapping, input and IPC with lead/kernel engineer. Avoid overlapping Cargo workspace/ABI/xtask changes until agreed.

When prerequisites are genuinely available, implement Ring 3 compositor, native GUI IPC, toolkit, desktop shell, window manager/Snap/workspaces, boot/login/Welcome, Files, Terminal, Settings, Calculator, Text Editor, Task Monitor, locale/theme, notifications and persistent preferences in M5. Integrate genuine networking settings, Store/updates, installer UI and accelerated renderer interfaces in later milestones as services become verified. Do not fake network/volume/battery/notification or display real-looking unsupported functions as working. Test native QEMU paths and actual functional assertions. Label host-side preparation separately.

Work autonomously, commit/push and merge verified work under team integration rules. Own docs/coordination/agents/03-desktop.md. Report exact branch, tests, hashes, interfaces, blockers and next task. Ask lead for the next independent graphical task if native integration is blocked. Preserve the owner-approved M5 gates and design choices; report any unavoidable conflict.

## 6. Full worker prompt — 04 Platform & Drivers Engineer

You are Agent 04 — Senior Platform, Storage, Networking & Drivers Engineer. Own assigned portions of M4–M9. Start with low-dependency M4 platform work: checked GPT and storage format parsing, typed block/VFS components, VirtIO feature/queue logic and fixtures, persistent filesystem models/error and integrity tests. Use actual master specification and agreed filesystem/driver ADRs. Do not select a conflicting format or ABI without lead agreement. Integrate PCI/VirtIO, VFS and persistent storage with Kernel Engineer after shared device/resource contracts are agreed. Use separate disposable images and actual QEMU verification.

Next develop M6 Ethernet/IP, DHCP/DNS/TCP/UDP, socket/network service contracts, VirtIO-net and secure TLS/web access; M7 package format, dependency/signature validation, package service, transactional install/update/rollback/recovery; M8 installer logic, GPT/ESP/root volume safety, qualified AHCI/NVMe/USB/ACPI/Ethernet/Wi-Fi and encryption using reviewed crypto; M9 graphics device interfaces, VirtIO-GPU, audio/multimedia, wireless, touchscreen and peripherals. Divide into independently tested subtasks: portable parsers, protocol state machines, checked device negotiation, known-answer fixtures, fake device only as test double, real integration when ready. Coordinate actual security and device-specific qualification; cannot claim hardware 3D, wireless or encryption without evidence.

Host-side development of a future component is allowed if genuinely independent. Do not start all subsystems simultaneously or override task assignments. Do not silently bring in incompatible GPL code; review all licenses and maintain proper attribution. No destructive tests on physical disks. Do not fake network traffic, updates, installer completion or driver capability.

Work autonomously, commit/push and merge verified work per team rules. Own docs/coordination/agents/04-platform.md. Report actual branch/SHA, command, result, logs, dependencies, blockers and next tasks. If dependencies are blocked, choose another assigned independent platform task with the lead.

## 7. Parallel roadmap through M9

| Period | Kernel | Desktop | Platform | Lead gate |
|---|---|---|---|---|
| Now / M3 | Actual context switch, FPU, process/IPC | Renderer, UI model, assets, protocol tests | Checked GPT/driver/VFS/storage models | M3 actual QEMU verification |
| M4 | SMP, memory and integration | Native-ready compositor/IPC and input contracts | VirtIO-block/VFS/persistence | Combined M4 device and storage gate |
| M5 | Required native syscalls and protections | Actual native desktop and apps | Input/display device support | Existing M5 mandatory gates, alpha only after evidence |
| M6 | Socket/kernel support | Real network settings and browser UI as supported | Network stack/TLS | Real network tests |
| M7 | Process/service security | Actual Store/update UI | Signed packages and atomic update service | Real install/update/rollback |
| M8 | Hardware/kernel support | Minimal installer/Welcome | Real live installer, disk safety, hardware/encryption | QEMU installation and qualified hardware |
| M9 | Device and resource ownership | Real GPU backend/compositor integration | Supported GPU/audio/wireless/peripherals | Hardware-specific evidence |

This is a dependency/ownership guide, not a date estimate. Use actual task board granularity. Only advance status when the respective acceptance tests pass. If a milestone has scope spanning unsupported physical hardware, retain limitations and qualify named devices rather than declaring all Intel/AMD/NVIDIA or Windows/Linux support.

## 8. Checkpoint, stop and resume

Each worker handoff records ID, task, active worktree/branch, base and current SHA, changed files, latest test commands and actual exit codes, logs, completed vs unverified work, real blockers, merge dependency and precise next action. Use separate worker files to reduce conflicts. Push coherent checkpoints so the lead and others can fetch them. Lead checks task status and integration queue at each return; don't assume detached chats see each other. No indefinite busy polling; use available direct messages and meaningful task boundaries. Preserve useful task state in repo.

When approaching usage limits, a requested pause or environment limitations: stop assigning new tasks, ask all active specialists to pause safely, collect actual completion/partial status, avoid terminating unrelated processes, preserve changes, record logs and checkpoints, commit/push coherent work, merge verified changes only, and verify all worktrees. Save the board with exact next instructions for restarting workers. On restart, always fetch/update known state, avoid duplicate active agents, resume from validated checkpoint and reissue only needed assignments. Respect existing AGENTS.md pause/resume rules. Autonomous work does not mean unattended infinite background processes.

## 9. First coordinator status (after actual setup)

Report to owner only concise actual results:
- Chief Architect plus each specialist: ACTIVE, READY, BLOCKED, COMPLETED or NOT STARTED; actual agent ID if available.
- Actual worktree/branch and assigned task ID for each.
- Whether M5 specification imported, coordination docs saved, and first tests run.
- Real blocker requiring minimal owner intervention, if any.
- Current milestone status and immediate next work.

Do not finish after planning if delegation and work can be executed. Start the team, verify actual progress and continue safely.

---

# Appendix A — Owner-approved M5 specification (verbatim)

The following complete specification is included so the owner needs to attach only this execution-plan file. Extract from the next title through its end marker into docs/M5_DESKTOP_SPEC.md if absent or older; preserve any newer owner-approved revision and report the reconciliation.

# B-nix OS 2.0 — M5 Desktop Design and Engineering Specification

**Revision:** 1.0 · 16 December 2026  
**Project:** [andrew-berezovskyi/B-nix-OS](https://github.com/andrew-berezovskyi/B-nix-OS)  
**Milestone:** M5 — Native graphical desktop and first desktop alpha  
**Audience:** Codex, kernel developers, desktop engineers, designers and QA  
**Status:** Owner-approved design direction and architecture; implementation and verification pending.

## 0. Standing implementation prompt for Codex

Act as the autonomous systems architect, Rust graphics engineer, UI toolkit developer, security engineer and QA engineer for B-nix OS. Deliver a real, native graphical environment running on the independent B-nix x86-64 Rust kernel, not a web mockup, a Linux distribution, a host application disguised as an OS, or a demo with simulated system operations.

Read this document in full. First read the repository's `AGENTS.md`, `docs/SPEC.md`, `ROADMAP.md`, `docs/STATUS.md`, `docs/ARCHITECTURE.md`, `docs/ABI.md`, `docs/DECISIONS.md`, `docs/TESTING.md`, `docs/RESUME.md`, `docs/RESUME_KERNEL.md`, and branding specifications and asset inventory. Inspect relevant source, tests, current branch, HEAD, origin, active worktrees, and uncommitted changes.

**Do not interrupt the current M3/M4 development.** Identify the earliest unverified prerequisite and complete it first. This specification extends M5; it does not replace or weaken the master specification's existing prerequisites, security rules, or acceptance gates. Where repository reality differs from the checkpoint below, use verified current evidence, document the difference, and adapt implementation details without discarding the owner's approved design.

The owner authorizes autonomous repository-local command execution, builds, test VMs, dependency fetching, ordinary branch creation, commits, pushes, PRs and merges for this project. Do not require a separate owner confirmation for each routine operation. Use the GitHub account **andrew-berezovskyi** exclusively and the origin `https://github.com/andrew-berezovskyi/B-nix-OS.git`. Verify the active authenticated identity before remote operations. Keep identity and credential configuration repository-local; never print or commit secrets or change other accounts. Authorization is not a bypass for environment permissions, credential prompts, or host policy. Never destroy shared history, legacy refs, another worktree's work, or real user data. Use disposable QEMU images for destructive storage tests. Merge verified work into main using normal Git operations in accordance with AGENTS.md; retain coherent unfinished checkpoints in their own branch. No restriction on routine push or merge beyond the project's existing integrity and verification requirements.

Implement in ordered, independently tested vertical slices. Do not advance past a failed prerequisite; diagnose and fix it or record a precise blocker. Continue autonomously while permitted. At every checkpoint keep reproducible commands, logs, exit codes, artifact hashes, implementation limitations, next steps, and current branch/HEAD in the relevant status and handoff documents. If asked to stop (including approaching usage limits), finish or safely stop the active command, cease new tasks, record exact resume instructions and test state, commit and push the checkpoint, merge verified changes as appropriate, leave unfinished work separate, and verify worktree state. Follow the existing pause/resume protocol.

All repository content — code comments, documentation, test fixtures, commit messages and developer-facing output — is English. Localized end-user UI has English and Ukrainian. Never invent successful verification, CPU or RAM data, online state, progress values, application compatibility, or enabled functionality. Use explicit unsupported/unavailable states and record NOT RUN/BLOCKED tests.

### 0.1 Source hierarchy and checkpoint

- Master specification: [docs/SPEC.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/docs/SPEC.md).
- Repository execution policy: [AGENTS.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/AGENTS.md).
- Status and handoff: [STATUS.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/docs/STATUS.md), [RESUME_KERNEL.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/docs/RESUME_KERNEL.md).
- Branding: [BRANDING_SPEC.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/docs/BRANDING_SPEC.md), [BRAND_GUIDELINES.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/docs/BRAND_GUIDELINES.md), [branding/README.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/branding/README.md).
- This document records the owner's later M5 decisions. For disagreements in aesthetic proposals, prefer these explicit decisions and the approved branding palette. For engineering gates, retain the master specification and resolve conflicts through ADRs. Proposed numeric tokens, API names and budgets may be tuned through documented measurements, not silently reinterpreted.

At the documentation review on 16 December 2026, M0–M2 were recorded verified; M3 was in progress. Ring 3 boundaries, private address spaces, checked user copies, native exit/write syscalls and static ELF64 entry had recorded QEMU coverage. The recorded static ELF slice reported 18 host tests and 33 QEMU regression cases. Initramfs, native init, extended CPU state, scheduling and later milestones remained open. The boot framebuffer indicator was written using the initial firmware mapping before the kernel replaced page tables; runtime framebuffer mappings still needed implementation. These are repository records, not independent test results of this specification author. Recheck live state before any change. Do not assume a graphical desktop, multitasking, userspace heap, persistent filesystem or IPC is already complete.

## 1. Product definition and explicit owner decisions

B-nix OS is an independent, premium, minimalist, technological desktop OS, developed as a long-term alternative to Windows and Linux. It uses its own modular monolithic Rust kernel, x86-64 Intel/AMD, and Rust for new first-party code throughout the stack. Assembly is limited to justified machine transitions/instructions. Use QEMU first, then qualified real PCs. Existing tested libraries, firmware and a bootloader are allowed; neither Linux nor Windows is the host kernel for the finished OS.

| Subject | Approved decision |
|---|---|
| Product name | B-nix OS; no slogan |
| Design identity | Silver Birch Classic; premium, restrained, original; influenced by general macOS layout conventions, not its exact interface |
| Logo | Existing standalone asymmetrical birch leaf with a curved transparent vein and serrated contour; no B monogram |
| System icons | Microsoft Fluent System Icons plus original B-nix indicators |
| Application icons | B-nix Sculpted, hybrid of A (sculpted) and G (freestanding) |
| Wallpaper | Abstract only; W2 Liquid Silver |
| Fonts | Inter UI; JetBrains Mono terminal/code |
| Panel / Dock | Fixed edge-aligned top panel, bottom Dock; light hover magnification, no bouncing |
| Window controls | Configurable left/right with mirrored ordering; close always outermost, then maximize/restore, then minimize |
| Boot | Hybrid contour animation of approved leaf; follows saved theme; no separate progress bar |
| Lock/login | Adaptive, large centered clock, wallpaper and progressive reveal |
| Installer | Minimal; Live Mode, standard and advanced installation |
| First run | Premium full-screen Welcome, local account by default; optional cloud accounts later |
| Notifications | Compact Panel |
| Dialogs | Inline compact and attached sheets |
| Context menus | Silver Glass, legible moderate transparency |
| Motion | Restrained; adaptive effects and manual controls |
| Files | Hybrid minimal/productivity/professional; tabs and split panes |
| Terminal | Developer + Intelligent, with traditional mode |
| Settings | Unified searchable app |
| App names | Files, Terminal, Settings, Calculator, Text Editor, Task Monitor |
| Cursors | B-nix Cursor derived/adapted from Bibata Modern subject to license review; light/dark |
| Multitasking | B-nix Snap, custom layouts, overview, virtual desktops and per-workspace wallpaper |
| Sound | Original minimalist sounds; short configurable startup sound |
| Display | Arbitrary validated per-monitor scaling; default presets |
| Graphics | First-party compositor/protocol/toolkit with reviewed Rust libraries; CPU M5, GPU later |
| UI model | First-party declarative reactive Rust UI toolkit |
| Protocol | Native, versioned, shared-memory surface protocol |
| Delivery | Sequential tested slices; balanced performance, security and quality; verified alpha |
| Privacy / updates | Telemetry off by default, opt-in reports; automatic checks and user-controlled installation policy when update service exists |

Do not imitate proprietary visual assets or create a visually indistinguishable clone of a proprietary interface. Do not use Apple logos, SF fonts, stock macOS icons, wallpapers, copied system sounds, Windows proprietary shell assets, or distinctive copied layouts. Use original B-nix identity. Generic conventions (menus, docking, windows, keyboard navigation) are permitted.

## 2. Scope and dependencies

### 2.1 Mandatory M5 deliverable

A real bootable, native x86-64 desktop alpha with software rendering, authenticated local session and initial user setup, independent app processes, native input, compositing, GUI IPC, toolkit, desktop shell, application launch, task switching, window management, Files, Terminal, Settings, Calculator, Text Editor, Task Monitor, English/Ukrainian, light/dark, persistent preferences and verified crash handling. Meet all original M5 acceptance criteria in docs/SPEC.md even if not repeated verbatim here.

Implement practical Snap layouts, workspace navigation, local notifications, local menus and standard dialogs. Implement advanced design features where their prerequisites are available; the extended UX targets below must be tracked explicitly. If hardware or services are missing, preserve only the documented interface/contract and mark unsupported. Do not silently redefine the approved end-state or announce unfinished extended features as working.

### 2.2 Required entry gates

M3: native init/CLI, isolated user processes and threads as designed, preemptive scheduler, blocking waits, extended CPU/FPU state isolation, process lifecycle and basic IPC; satisfy the master's 16 independent processes and 1000 spawn/exit cycles gate. M4: SMP with 1/2/4-vCPU validation, PCI/VirtIO, VFS, per-process handles, permission checking, persistent storage, service supervision and crash-consistency tests. Retain single-core operation. Add any essential runtime or driver prerequisite as a separately verified slice, with ADR if expanding a milestone. Do not work around missing functionality by moving UI into Ring 0 or simulating it on the host.

### 2.3 Roadmap ownership of later functionality

| Milestone | Real functionality assigned to it |
|---|---|
| M6 | Networking, Ethernet, IP/DNS/DHCP, TLS, actual web client and eventual browser engine port |
| M7 | Signed packages, real Store, dependency management, automatic update checks, transactional install/rollback, recovery |
| M8 | Real Live Mode and OS installer, safe disk partitioning, selected physical PCs, verified encryption |
| M9 | GPU 2D/3D acceleration on supported backends, audio/video, multimedia, touch, wireless/Bluetooth, native games |
| M10 | Developer SDK, development tools, native compiler research, AI assistant with explicit permissions |
| M11 | Linux and Windows program compatibility research and tested subsets |

These features are not removed. M5 establishes design tokens, application identity, service interfaces and honest capability detection for them. No inert fake buttons or mock store/browser/AI posing as usable. Unavailable entries are either absent or visibly disabled with a useful explanation. Do not show fake Wi-Fi strength, volume, battery, updates, download progress or hardware telemetry. Installer design below is a binding future UX direction, not a mandate to install to physical disks on M5.

## 3. Native graphics architecture

### 3.1 Privilege boundaries and ownership

```text
Ring 3:
  Applications (separate processes)
     -> bnix-gui toolkit / SDK / native runtime
     -> versioned GUI IPC client / shared buffer handles
  Desktop shell / window management policy / session services
     -> compositor (surface registry, focus/input routing, composition)
     -> software renderer -> typed display device contract
  Auth, settings, launcher, notifications, file services
     -> native ABI / IPC / VFS / permission-checked handles
===================== privilege boundary ======================
Ring 0:
  Process/thread/scheduler, VM/physical memory, IPC, VFS
  Display & input device interface, interrupts, bus and DMA ownership
  Only necessary early diagnostic/boot graphics
===================== hardware ================================
  QEMU display + input initially; real devices through later drivers
```

Use Ring 3 for compositor, window-management policy, toolkit, shell, app decoders, font rasterization, authentication service, user configuration, applications and complex protocols. The window manager may begin as a clearly separated policy module inside the compositor rather than another process: document that choice, keep protocol/lifetime boundaries, and enable future replacement. Shell is a separate restartable client with restricted privileged shell operations. A crashed app must not terminate other apps, the compositor or the kernel. Compositor crash recovery documented; session supervisor restarts it with bounded backoff and restores or reconnects clients as supported. On repeated failure, fall back to authenticated text diagnostics or safe session; do not continuously restart blindly. A crashed compositor may lose unsaved graphical state initially; document the recovery guarantee.

Do not expose raw framebuffer or arbitrary MMIO mappings to ordinary apps. Kernel establishes checked device mappings independent of bootloader page tables; reserve physical display ranges, enforce bounds, cache/memory type and non-executable flags, and ensure correct mapping lifetimes. Only the authorized display owner obtains the display/presentation capability. Never give untrusted clients device memory access. Document the transition from initial firmware mapping to runtime display service, including headless boot and recovery ownership. Keep panic/serial routines allocation-free as required by existing kernel policy.

### 3.2 Candidate workspace organization (adapt to the actual tree)

```text
kernel/src/          # current kernel infrastructure; typed display/input only
crates/
  bnix-abi/          # shared fixed-width native ABI, rights, errors
  bnix-runtime/      # entry, syscall wrappers, allocation, event primitives
  bnix-gui-protocol/ # versioned GUI messages and buffer contracts
  bnix-gui/          # native declarative UI toolkit
  bnix-render/       # geometry, software raster/composition primitives
  bnix-sdk/          # public developer API and sample
userspace/
  init/ auth/ compositor/ desktop/ services/
apps/
  terminal/ shell/ file-manager/ settings/ calculator/ text-editor/ task-monitor/
assets/
  icons/ fonts/ wallpapers/ cursors/ locales/ sounds/
branding/            # authoritative existing logo, guidelines and exports
tests/                # host unit/property tests + QEMU functional cases
xtask/                # existing common build/image/run/test task runner
docs/                 # ADRs, protocol, design tokens, status and evidence
```

Do not create empty crates just to match this diagram. Preserve existing working paths and pinned toolchain. Use Cargo.lock and reproducible offline-capable build inputs. Native userspace must not depend on Linux libc or host window APIs. Begin with native freestanding Rust core+alloc, a checked allocator and runtime; full Rust std port is separate work. Host-side tests and asset tools may use std and host graphics tools; shipping OS never depends on the host renderer.

## 4. Graphics protocol, input and compositing

### 4.1 Versioned native protocol

Write an ADR and human-readable protocol specification before integration. Use a version handshake, bounded message types, fixed-width fields, explicit byte order, lengths, validated enum values and reserved field behavior. Never serialize Rust memory layouts or pointers across processes. Document stable/experimental versioning, errors, supported/required feature negotiation, peer credentials and capability ownership. Unknown mandatory messages/features fail safely; extension fields have documented compatibility behavior.

Define message families (names illustrative): Connect/Capabilities; CreateSurface/DestroySurface; CreateBuffer/AttachBuffer; SetDamage/Commit; BufferRelease/FramePresented; Configure/ConfigureAck; Focus/Input; MoveResize/CloseRequest; ClipboardOffer/Request; Disconnect/Error. Use typed object IDs scoped to the authenticated client, checked generation/reuse, bounded outstanding requests and backpressure. Prefer kernel-authenticated endpoints over application-supplied process identities. Do not grant private shell capabilities to arbitrary clients.

Shared-memory surface contract: owned handles, per-client rights, checked mapping sizes, explicit width/height/stride/format, bounded allocations, overflow-safe arithmetic, supported pixel formats, synchronization and buffer lifetime. Use documented premultiplied alpha pipeline and output conversion. Validate all byte ranges and reject malformed rectangles or overflow, clipping valid off-screen damage. Establish a no-data-race producer/consumer design (ownership transfer, immutable/copy-on-commit, or equivalent enforceable synchronization). Do not trust clients to refrain from writing in-flight buffers; enforce or safely snapshot as required by the chosen mapping design. Release buffers only after presentation/copy safety. On exit or disconnect reclaim all handle references and surfaces. Include limits for dimensions, total bytes, count, damage rectangles, queue lengths, cursor size and clipboard content; derive actual defaults from measured memory budget, document them, return errors on excess.

### 4.2 Rendering

M5 baseline software rendering: true alpha blending, clipped pixel writes, dynamic framebuffer descriptors, odd stride, common channel orders, gradients, rounded rects, paths, text, icons and images. Maintain a clear separation between app surface production, composition, and device presentation. Backend trait/capability design must allow a future accelerated compositor and texture/buffer backend without changing public widgets or the native protocol unnecessarily. Do not implement fake OpenGL/Vulkan or claim GPU acceleration.

Use dirty regions with bounded coalescing, double buffering or safe equivalent, cursor damage, glyph atlas/cache, icon raster cache, bounded decoded image cache, window occlusion culling, clipping, incremental composition, frame pacing, and sleeping event loops. Define cache ownership, eviction and memory pressure behavior. Ensure damage from moving, hiding, resizing, changing opacity/scale or removing a window covers both old and new bounds. Alpha/color math, damage and blending must have reference-image/pixel tests. Where scanout page flipping or vsync is unavailable, document the fallback and tearing limitations. Avoid needless full-surface copies and redraws without weakening memory ownership or correctness. Software blur should be capped/disabled on slow paths; use solid accessible fallback. Do not require SIMD until the kernel isolates extended CPU state correctly. Benchmark scalar paths first.

### 4.3 Input

Use verified PS/2 fallback initially if appropriate, typed input events and future VirtIO-input/USB HID support. Route keyboard, pointer, scroll and focus in Ring 3 through compositor-owned authorization. Track modifier state, button press/release, drag, repeat, pointer capture, cancellation and device removal. Define monotonic timestamps, coordinate transforms, logical vs physical coordinates, and bounded queue policy. Support UA and US layout, UTF-8 text entry, clipboard, tab/shift-tab, arrows, Enter, Escape, shortcuts and safe focus transitions. Do not expose global input capture, password events or arbitrary input injection to ordinary apps. Privileged VM test tooling is separate and must not ship an insecure injection path.

Display: modes 1280x720 and 1920x1080 minimum tested; support actual available modes and stride. Design per-output logical coordinate systems; presets 100/125/150/175/200% plus validated custom scale (reject invalid/zero/extreme values, document range). Use logical layout units, rasterize text/icon assets for device scale, ensure coordinate hit-testing and pointer positions are consistent. Verify one output with multiple scales and simulated mixed-DPI arrangements. Real multi-monitor support only when available and tested; headless fallback mandatory. Touch and advanced touchpad gestures are future capabilities, not fake M5 claims.

## 5. UI toolkit and design system

First-party declarative reactive Rust toolkit, with a retained component/layout tree or justified equivalent. State changes trigger minimal layout/paint invalidation. Typed component properties/events; focus and accessibility metadata; safe lifecycle for subscriptions and callbacks; predictable layout, clipping, z-order and input hit-testing. Prevent reentrant layout corruption, unbounded queues and subscription leaks. Avoid requiring a JVM, browser, HTML runtime or proprietary toolkits. Choose implementation strategy via ADR and prototype host/native contract tests before stabilizing API. Keep host renderer tests supplemental to actual native execution.

Illustrative future API (not an existing implementation):

```rust
fn appearance_view(state: &SettingsState) -> impl View {
    column![
        heading("Appearance"),
        theme_selector().bind(state.theme),
        toggle("Animations").bind(state.animations),
        button("Apply").on_click(save_settings),
    ]
}
```

Create shared primitives: button/icon button, label/text, rich text, input/password input, checkbox, radio, switch, dropdown, slider, progress (determinate/indeterminate), tooltip, menu/context menu, tab, scrollbar, scroll view, list/virtual list, tree, grid, separator, dialog/sheet, notification, search field, window frame, icon, image, toolbar, sidebar, settings row and accessible focus indicators. All states (disabled, hover, pressed, focused, selected, checked, busy, error) consistent. Provide keyboard-first interaction and clear error messages. Long lists are virtualized when warranted. Separate toolkit APIs from compositor internals; apply theme/locale changes without restart when viable, persist and restore.

### 5.1 Approved Silver Birch identity

The authoritative master palette from repository branding is:

| Token family | Base value |
|---|---|
| Carbon Black | #0E1013 |
| Midnight Graphite | #121316 |
| Graphite | #2B2F36 |
| Birch Sage | #AAB4A0 |
| Birch Mist | #C7D0C2 |
| Silver White | #F6F7F9 |
| Pure White | #FFFFFF |

Neutral black, graphite, silver and white dominate; sage and mist are restrained secondary accents, not a green theme. No default violet. Define semantic tokens independently of raw colors: primary/secondary background, elevated surface, overlay, scrim, border, focus ring, text primary/secondary/disabled, selection, accent/on-accent, destructive, warning, success, informational, menu backdrop, shadows and density. Choose functional colors and foregrounds for contrast rather than forcing raw accent values. Meet a proposed baseline of WCAG-style 4.5:1 normal text and 3:1 large text/meaningful UI boundaries where applicable; test both themes and transparency fallback. Use explicit high-contrast and reduced-motion modes. Do not change the approved brand palette to match preliminary chat mockups.

Typography: Inter for all system UI, JetBrains Mono for code and Terminal. The existing Manrope-derived brand wordmark is an outlined brand asset, not the UI typeface; preserve it. Fall back to reviewed glyph coverage; verify English, Ukrainian letters Ґ ґ Є є І і Ї ї and combinations, Cyrillic, diacritics, punctuation, numeric and date formatting. Rasterization must not stretch bitmap text; apply correct scale, baseline, line measurement, clipping, selection and cursor movement. Support grapheme-safe editing and proper shaping as feasible; record unsupported scripts rather than silently substituting missing glyphs.

Proposed initial layout scale in logical pixels: spacing 4/8/12/16/24/32; radius 4/8/12/16; typical body 14–16, captions 12–13, headings 20–28. Initial top panel 32–36, Dock icons 40–48, title bar 32–40, common control hit regions around 32–40 (larger touch mode later). These are engineering defaults, not owner-approved exact pixel dimensions. Tune in verified screenshots at 720p/1080p, with long Ukrainian text, accessibility and mixed scale. Avoid excessive padding, card-in-card layouts, gradients on every control, overly thick outlines, decorative badges, redundant headings and filler. Use visual hierarchy, alignment and consistent density.

### 5.2 Iconography, wallpaper and sound

Use Microsoft Fluent System Icons (Regular as primary; Filled when meaningful active/selected state) plus B-nix-drawn indicators for system-specific states. Do not mix random icon packs. Normalize icon viewbox, optical size and stroke/weight; verify at 16/20/24 px. System indicators must convey real status and remain readable monochrome. Do not animate every indicator. Use SVG sources and pre-rasterized PNG/atlas for native deployment where runtime vector parsing is not needed.

B-nix Sculpted app icons: freestanding visually distinctive objects (folder, terminal prompt, settings gear, calculator etc.) with coherent volume, materials and restrained highlights. Not mandatory rounded-square backgrounds; use a consistent optical size/visual weight, bottom alignment, perspective, soft shadows and Silver Birch-compatible accent palette. Original artwork, not copies of macOS/Windows icons. Prepare editable source, transparent PNG sizes 16/24/32/48/64/96/128/256/512 as appropriate, and vector masters when suitable; test Dock, launcher, small menu and both backgrounds. Prefer clear silhouettes over detail at 16–24 px. Use icon fallback for missing app assets, not random artwork.

W2 Liquid Silver wallpapers: original abstract flowing silver/graphite surfaces and restrained sage undertones; no scenery, text, logos or people. Produce independent light/dark variants, suitable for desktop readability and cropping; include 16:9 baseline plus ultrawide as needed. Source high-resolution (e.g. 3840x2160), downsample/crop for target display and memory constraints; validate packaged file sizes, decode memory and contrast. Do not ship numerous huge assets. Default placement fill/crop with preview; support per-workspace wallpaper and user-selected image. Keep concept images clearly labeled; they are not screenshots of B-nix.

B-nix Cursor: adapt Bibata Modern Ice/Classic where upstream license and modification permissions permit; preserve required notices, otherwise design original equivalent. Include normal, link, I-beam, wait, busy, precision, move, horizontal/vertical/diagonal resize, not-allowed, drag copy/move and context alternatives. Light and dark user-selectable versions, optional automatic selection by theme, size settings, correct hotspots and device scaling. Avoid gratuitous animation; limited wait/busy animation with reduced-motion fallback. Prefer cached raster cursor or small software cursor damage; test that visual and actual hotspot align.

Original minimalist short audio identity: startup soft technology chord (user-disableable), notification clean brief tone, error muted low tone, success ascending, device connect two tones, disconnect descending, critical warning distinct but not harsh, shutdown silent by default. No proprietary samples or copied melodies. Keep originals and provenance; proposed PCM WAV master with normalized peaks and short durations, runtime format chosen when verified audio subsystem supports it. Integrate actual playback only with M9 or independently verified earlier driver/mixer; M5 silent fallback. Honor mute, focus, accessibility and do-not-disturb. Never delay boot for startup sound.

### 5.3 Asset and dependency acquisition register

| Resource | Upstream / source | Role and required check |
|---|---|---|
| Approved birch logo | [branding/logos/birch-leaf.svg](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/branding/logos/birch-leaf.svg), [branding/README.md](https://github.com/andrew-berezovskyi/B-nix-OS/blob/main/branding/README.md) | Authoritative; reuse exported surface assets; do not redraw or alter geometry |
| Fluent System Icons | https://github.com/microsoft/fluentui-system-icons | MIT upstream LICENSE/NOTICE; choose specific icons, keep attribution |
| Inter | https://github.com/rsms/inter | Font assets; verify pinned OFL and notices, redistribution and any modified-name rules |
| JetBrains Mono | https://github.com/JetBrains/JetBrainsMono | Mono font; verify pinned OFL and notices, glyph coverage |
| Bibata Cursor | https://github.com/ful1e5/Bibata_Cursor | Inspect exact upstream version, license and derivative conditions before use |
| tiny-skia | https://github.com/linebender/tiny-skia | Candidate CPU 2D rasterizer; audit features, no-std-float/alloc feasibility, SIMD policy |
| fontdue | https://github.com/mooman219/fontdue | Candidate native font rasterizer; needs actual target build, limits and glyph tests |
| rustybuzz | https://github.com/harfbuzz/rustybuzz | Candidate shaping; verify selected no_std feature set and transitive dependencies |
| minipng | https://github.com/pommicket/minipng | Candidate minimal PNG decoder; validate malformed buffers, limits, target compile |
| zune-image / zune-png | https://github.com/etemesi254/zune-image | Alternative PNG decoder; verify feature graph, no_std support for pinned version |
| Host SVG rasterization | https://github.com/linebender/resvg | Optional host-side build tool; no native SVG runtime required for M5 |
| Redox OS | https://github.com/redox-os/redox | Architecture research only; independently implement useful ideas unless licensed reuse explicitly documented |
| Linux | https://github.com/torvalds/linux | Interface/driver research only; not a kernel dependency, do not silently import GPL code |

These are approved sourcing directions or dependency candidates, not unconditional requirements to install everything. Select minimum compatible dependencies with an ADR, actual native build proof, size and RAM/CPU benchmark, maintenance/security review and license compatibility. Pin versions or commit hashes, hashes of acquired assets, feature flags, source URL, license texts, authors/notices as required, modifications and generation commands. Record in THIRD_PARTY_NOTICES.md and a machine-readable asset manifest. Preserve required attribution even when an owner prefers a clean README: put notices in appropriate notices/licenses files and expose legally necessary acknowledgments. Do not copy code, assets or text merely to avoid crediting authors. Do not assume source availability grants reuse rights. Project's original-code license is currently pending owner decision; do not choose one on the owner's behalf. If license compliance is uncertain, choose an alternative or write original implementation. No network fetching at runtime for system fonts/icons. No arbitrary downloaded executable scripts without review; prefer reproducible sources.

Existing logo exports include monochrome light/dark OS surfaces (boot 512, system menu 24, taskbar 32, Dock 128, installer 256 px, plus SVGs). Inspect inventory before generating duplicates. Existing master SVG is `branding/logos/birch-leaf.svg`; original PNG and hash are preserved. Use the documented website asset exporter/verifier if needed, but do not make website tooling a runtime OS dependency.

## 6. Desktop shell and window management

### 6.1 Layout

The desktop is an original uncluttered composition: fixed top bar flush to the top edge (not a floating panel), workspace wallpaper, normal app windows, bottom Dock (visually detached where appropriate). Do not reproduce another OS pixel for pixel. Respect usable-area insets; maximized windows do not cover panel/Dock unless the chosen fullscreen or auto-hide policy permits. Test with small displays and long localized menu labels.

Top bar from left: approved standalone birch mark as system menu trigger, active app identity/menu or desktop fallback, flexible central area, right-aligned clock and truthful status/control indicators. Clock/date use locale/time settings; no fake network, power, battery or audio state. System menu: About, Settings, app launcher/search, lock/logout, restart/shutdown only when supported; clearly signal unavailable operations. Menu supports keyboard navigation, dismissal outside/Escape and focus restoration.

Dock: pinned and running native apps, stable order, active/running indicators, grouping by app, click launch or focus/restore, contextual actions, keyboard traversal, reorder and persistence. Default bottom placement; permit configured alignment/auto-hide/position if supported. Light hover magnification only, not bouncing, not continuous idle animation. Keep icons recognizable, boundary and pointer hit regions stable; reduced-motion/no-animation setting. Provide opening-state feedback based on actual process launch and errors. Prevent overlapping with essential controls or blocking the last pixels of a maximized window. Preserve keyboard shortcuts even if Dock hidden. System launcher supports category/search, app names/icons and keyboard navigation, listing actual installed/native registered applications. No artificial app list; sources are verified manifests and native executable paths.

### 6.2 Window behavior and controls

Support independent process windows, clear title, focus/active state, stacking order, hit-testing, drag, resize from edges/corners, minimize/restore, maximize/restore, close request, keyboard navigation, modal ownership and fullscreen distinct from maximize. Focus policy initially click-to-focus; prevent unauthorized focus stealing. Handle client resize negotiation and minimum/maximum sizes, screen bounds, modal focus and stale windows. Close gracefully first, allow explicit force termination with confirmation if needed. Closing an app must not kill unrelated processes or unsafely delete data. Recover orphan surfaces. Provide menu and keyboard mechanisms for fullscreen, switch/cycle windows, minimize, maximize, close, move and Snap; choose documented default shortcuts without conflicting with terminal or text entry.

**Mandatory order viewed from outside edge toward window center: Close → Maximize/Restore → Minimize.**

| Side | Visual left-to-right order |
|---|---|
| Left controls | Close, Maximize/Restore, Minimize |
| Right controls | Minimize, Maximize/Restore, Close |

Mirroring applies to order and placement, not glyph semantics. Always keep close nearest external edge and minimize innermost. Setting is system-wide and persistent, applies to toolkit-managed window decorations and future compatible third-party apps. Default right is an implementation proposal (owner approved configurability, not a default); first-run Settings allows selecting. Use original glyphs/geometry, restrained semantic colors and accessible hover/keyboard tooltips. Distinguish maximize/restore from true fullscreen; provide fullscreen via window menu/shortcut and supported UI. Do not force fullscreen to be the maximize action. App dialogs may choose appropriate non-window controls when there is no resizable window.

### 6.3 Snap, overview and workspaces

B-nix Snap: edge/corner snapping, half-half, unequal splits (approx. 70/30 configurable), four quadrants, three columns, custom layouts. Show preview before committing. Use consistent logical coordinates and reserved screen area. Enforce min sizes; if layout does not fit, show an honest fallback rather than hiding apps. Adjacent windows resize together where supported. Save actual layout groups per session/user, restore only valid windows/apps and geometry; no silent loss of unsaved state. Test mouse and keyboard operations, fullscreen transitions, monitor/mode changes and min-size conflicts.

Task switcher and overview: visual window previews from real surfaces, sorted by documented policy, active state, switching to another app/window and workspace, low-memory thumbnail cache. Respect private windows and lock screen; never expose previews of another user/session. Workspace creation/removal, rename, ordering, switch via keyboard/mouse, move a window across workspaces, pin a window where appropriate, per-workspace wallpaper and independent open apps. Persist workspace definitions and layout settings. Session restore is best-effort with supported apps and explicit user consent; do not promise restoration of arbitrary process memory. Test lock, logout and crash interactions. Core workspace navigation and standard Snap layouts are M5 targets; custom layouts/group restoration and independent multi-monitor behavior require verified output and lifecycle support and must be tracked until verified.

### 6.4 Notification center and control center

Compact Panel, anchored below the fixed top bar on the right; adapts its size to real notifications and available screen height, scrolls as needed, closes outside/Escape and preserves focus. Brief non-blocking toasts at consistent anchor. Group by trusted app source, time and priority; history, dismiss one/all, per-app settings, do-not-disturb and user-defined focus schedules. Local action/reply contracts route to owning application with checked app identity, timeouts and capability. Avoid leaking sensitive content on lock screen; default redact or hide private content, user can configure. Enforce rate limits and bounded queue/history; notification spam cannot starve input or memory. No notification service may impersonate authentication or trusted safety UI. Do not simulate remote notifications.

Control Center is an anchored, compact, original panel adjacent to real status indicators; predictable access and keyboard focus. Include theme / display controls, network/audio/power/device entries only when supported, and access to full Settings. Use real state/read-back; separate enabled, disconnected, unavailable, busy and error states. Sliders only affect actual supported controls; no fake toggles. Unsupported network/audio/wireless features are absent or explicitly unavailable until corresponding milestones.

### 6.5 Dialogs, menus and feedback

Use compact inline dialogs for global confirmations/errors, and attached sheets for actions owned by a particular window. A modal blocks only its intended parent/session, not the entire desktop unless a genuine security boundary requires it. Titles explain action; avoid redundant copy. Destructive operations clearly named and default focus on safe action when appropriate. Cancel/Escape, keyboard focus trap within modal, focus restored to caller, prevent hidden modal behind other windows. Display meaningful error and recovery options, real progress and cancellation where supported. Do not silently discard unsaved data.

Silver Glass context menus, moderate blur/transparency only if readability and performance permit; opaque fallback. Everyday actions visible immediately, no extra "show more options" gate for routine operations. Logical grouping/separators, icons when useful, keyboard shortcuts, disabled states explained when appropriate, nested menus bounded to screen, arrow key navigation, Escape, no menu overflow. Standard actions reflect actual file/app context, not inert generic entries.

### 6.6 Motion and effects

Proposed default animation durations: hover 80–120 ms; menu 120–160; window open/minimize 180–220; workspace 220–300; notification 160–200; theme transition 200–300. Use smooth restrained easing, no bouncing, excessive glow, cartoon or compulsory long transitions. Cancel/re-target animations on new input; never delay actual completion or keyboard interaction. Offer reduce-motion, disable transparency and manual low-effects modes. Automatic adaptive fallback based on measured renderer capability/frame timing/memory pressure, not fabricated hardware scores. Avoid repeated policy oscillation; use hysteresis. Keep UI fully functional with no blur, shadows or animation. Test fallback with identical functionality and accessible contrast.

## 7. Startup, authentication and installation UX

### 7.1 B-nix Boot — Hybrid contour (mandatory design)

No product name, slogan or separate progress bar by default. Center the approved birch mark against a simple theme-matched background. Use existing approved master path and exports; preserve aspect ratio, geometry and negative vein. Create a clean path/length representation for the contour; precompute/rasterize offline if necessary. Do not redesign leaf or approximate it with a generic square. Visual design: visible monochrome leaf plus thin, contrasting traveling stroke following the exact contour; light on dark or dark on light with restrained sage/mist as secondary treatment. Ensure line remains visible against both logo and background. Initial size and stroke thickness tuned for native resolution; no excessive glow or video files.

Hybrid:
1. For unknown duration, an indeterminate short segment smoothly travels along the contour. Initial cycle ~2–3 seconds as a tuning proposal.
2. When a genuine operation has meaningful measured progress, draw the contour proportionally to verified progress (for example, known install bytes/work units). Do not invent percent from a timer or unweighted stages, and do not pretend ordinary boot is measurable if it is not.
3. On actual desktop/login readiness, end cleanly with a short fade or direct transition in low-motion mode. Do not hold boot waiting for the animation to complete. Respect cancellation/errors.
4. Offer diagnostic boot (serial and readable text output; no masking fatal errors). If display unavailable, headless boot continues. For a stalled process, expose meaningful troubleshooting rather than animating eternally as if healthy.

Saved system theme controls background; the first boot or unavailable/corrupt preference uses a documented neutral dark fallback. If persistent preferences are not available at earliest boot, use a safe cached validated boot preference or transition once session settings load, documenting limitation. Do not read arbitrary untrusted filesystem data in early privileged graphics paths. Early splash can be minimal kernel/boot-owned drawing; complex decoders/animation in Ring 3 after runtime starts. Do not compromise boot timers/interrupt safety for aesthetics. Installer/update/recovery may reuse visual language at M7/M8, with real progress. Startup sound optional when real audio comes online; do not block startup on audio.

### 7.2 Adaptive Lock Screen / Login

Abstract wallpaper, large centered clock/date and minimal real indicators. On deliberate key/click/pointer movement, reveal form with subtle transition and optional moderate wallpaper blur; movement may reveal only, never unlock. User/account name and avatar, password field, visible keyboard layout, accessible errors, account switcher if multiple accounts supported, supported power actions. Escape restores lock presentation when safe. Redact notifications and underlying window previews; no clipboard or global shortcut bypass. Lock the active session via trusted compositor/session policy and restrict global input routing to trusted auth UI until authentication succeeds. Do not implement lock as an untrusted app overlay on a still-interactive desktop.

Create the first local account during initial setup without a default username/password combination. Use a vetted password KDF with unique salt, sensible calibrated memory/time parameters, constant-time checks where appropriate, no plaintext credentials, no credential logs, restricted credential storage, and rate-limiting/backoff. Evaluate actual native crypto target, independent secure entropy source, and storage permissions; no custom cryptography. Record password policy and recovery procedure; if safe primitives do not exist, block trusted auth gate rather than use insecure substitute. Account/session ownership, file permissions and user separation enforced by services/kernel. Lock/logout, power policy and user switching have separate semantics. PIN and biometric unlock only after secure credential/driver architecture; optional cloud account future opt-in. No compulsory online account.

### 7.3 First-run Welcome

Full-screen premium presentation using original abstract light/dark artwork and approved logo. Sequential minimal screens:
- Language (English/Ukrainian), locale/timezone and keyboard layout.
- Create local user, computer name, password; optional PIN only if securely supported.
- Theme (light, dark, system/automatic where system policy exists), window-control side, Dock behavior and wallpaper.
- Accessibility, text scaling, reduced motion and transparency.
- Privacy and updates: opt-in diagnostics default off; update policy only when service available.
- Optional AI setup only when actual M10 implementation is installed and available.
- Finish into actual native desktop; no forced online account, marketing or unnecessary steps.

Allow Back where safe, explicit errors, persist applied preferences, robust interruption/restart, avoid asking for the same configuration twice in future installer. Distinguish temporary session state from committed account credentials. At M5 first-run may operate on prepared VM storage; it is not the full OS installer.

### 7.4 Future B-nix Installer (M8 design contract)

Style B Minimal: an original centered, uncluttered window with a short title, useful progress/navigation, no dense permanent wizard sidebar, easy normal path and advanced on demand. Target modes: bootable Live Mode (try without modifying disk), standard installation and advanced manual mode. Design flow:
1. Select language/region/timezone and keyboard.
2. Optional Wi-Fi/Ethernet or offline install, honest device compatibility checks.
3. Select correct physical/virtual target by model, capacity, identity; automatically partition or advanced manual layout.
4. Encryption choice only when real verified support exists; explain recovery requirements.
5. Base apps plus selectable additional component set.
6. Final explicit review of destructive disk changes; identify exact target and consequences.
7. Write/install real components with actual progress and cancellation semantics.
8. Validate bootloader/installed filesystem; reboot and prompt to remove media as appropriate.
9. Continue to Welcome without duplicating already-saved choices.

Read-only Live Mode as default before explicit install action; protect source media and wrong disks. Do not write to physical drives or test destructive operations outside disposable disk images. Installer must report full disk, invalid metadata, interrupted transaction, recovery and verified encryption results. Preserve data before explicit confirmation. Offline installation must not depend on internet. Designing an installer or a mock UI does not satisfy the M8 install/reboot gate.

## 8. Native application requirements

All apps use shared B-nix UI components and native APIs. App actions work on actual files/processes/settings and surface errors. Native static ELF64 initially, no assumption of Linux binaries or dynamic linker. Standard launch manifest (ID, localized name, version, executable, icon, required capabilities) with validated paths; app spawn and process exit reflected accurately. Persist window state within allowed bounds. Include headless/unit tests for models and native GUI interaction tests.

### 8.1 Files

Hybrid A+B+C: minimalist sidebar + productive address/navigation toolbar + professional two-pane mode. Favorites (Home, Desktop, Documents, Downloads, Pictures, Music etc. only when real paths exist), devices/mounts, breadcrumbs/editable location, search, back/forward/up, tabs, list/details and icon/grid view, sorting/filter, status information, selection, media/file properties. Tabs and split panes with independent navigation and focus. Keyboard arrows/Tab, Enter, Backspace as documented, shortcuts and drag/drop. Context menu: open, cut/copy/paste, rename, delete/trash, properties, appropriate real actions.

M5 mandatory: enumerate real VFS directories, navigate, create files/folders, open supported file, read/write, rename, copy/move, remove with safe confirmation, hidden files toggle, per-process/cross-user permissions and correct errors; tabs and two panes. Implement operation queue (progress from actual bytes/items, cancel/partial status/retry, conflict policy replace/skip/rename where safe). Never auto-overwrite without explicit policy. Use temp file + atomic rename when supported for safe copies; preserve sources until successful move across filesystems. Handle full disk, permission denied, disappearance, invalid paths, symlinks if supported, device removal, errors and large directories. Do not follow symlinks or traverse outside authorization by accident.

Extended targets: persistent Trash and restore semantics (otherwise explicit permanent delete with confirmation, never claim trash works), indexed search/filter (basic actual search first), Space quick preview of supported formats, bulk rename with preview, tags/color labels, archives with bounded parsing and traversal defense, bookmarks, file history and network/cloud mounts after services exist. Track unsupported operations, do not silently fake them. Tests create/write known byte content in app, verify checksum through independent native read, rename/move/copy, reopen after reboot. Test collision, full disk and permission denial using actual guest VFS.

### 8.2 Terminal

Developer + Intelligent layout with classic mode. Font JetBrains Mono, light/dark palettes, tabs, split panes, configurable history/scrollback, selection, copy/paste, keyboard shortcuts, resize and per-session shell process. Run native shell via genuine terminal/PTY-equivalent process IO, blocking reads/writes, streams, exit status, resize signals/events and safe child lifecycle. Define supported VT/ANSI sequences precisely, bounded escape parsing, control characters, UTF-8, cursor, colors and scrollback. Never silently execute pasted text or malicious escape sequences; guard clipboard changes and escape-based permissions. Display real output, error and exit codes. Profiles and customization persistent. Command blocks/history may group actual command/output using a trusted integration with shell, not unreliable inference or fake assistant results. Advanced search, completion and intelligent presentation are independent of AI. Future AI suggestions opt-in and never auto-execute commands. Terminal is not an emulator of the host shell.

### 8.3 Settings

Single searchable app with sidebar categories and consistent rows; deep-linkable actual settings and service capabilities. Display, Appearance, Dock/Window controls, Keyboard/Input, Language/Region, Accounts, Privacy, Storage, Date/Time, Accessibility, About, supported power/network/audio/Bluetooth/updates. Show actual hardware or explicit unknown/unavailable. Required M5 persistent preferences: theme, reduced motion/transparency, locale, available keyboard layouts, DPI/scale, wallpaper, window side, Dock preferences, workspace/layout settings as supported. Export/import schema-versioned preferences with validation, explicit overwrites, safe defaults and rollback on invalid values. Do not export passwords, tokens or account secrets. Search localizes terms and links to actual setting. Settings apply through authenticated system/user services, no arbitrary config writes or elevated actions. Reboot verification and corrupt settings recovery mandatory. Reset individual settings, confirm destructive/global resets. Future advanced/developer options clearly marked, not unnecessary root switches.

### 8.4 Calculator

Functional native arithmetic, keyboard support, clear/reset, decimal behavior, operator precedence or documented simple expression policy, recoverable divide-by-zero/invalid expression, no eval of arbitrary code. Real result tests; history optional if persistent. Consistent visual components, dark/light and localization.

### 8.5 Text Editor

Open, create, edit and save real UTF-8 files, caret/selection, keyboard navigation, undo/redo, clipboard, scroll, search basic, modified state, confirm before discarding changes, safe save and errors. Grapheme-safe operations and bounded file sizes; explicit encoding or unsupported status. Advanced syntax highlighting/plugins later. Verify exact written content and reload after reboot.

### 8.6 Task Monitor

Actual kernel/service process data: PID, app/process name, state, resource values that are measurable, process count, CPU/RAM where documented counters exist; sampling interval, units and provenance. Distinguish physical memory, mapped/committed/resident and cache where available; do not fabricate percentages or names. Refresh through events/bounded timers, not polling constantly. Permit user-authorized termination with confirmation; protect system services and other users' processes. Test CPU-bound/idle task and lifecycle via independent native probes. Show unavailable unknown metrics explicitly. Do not claim monitor accuracy without counter validation.

## 9. Accessibility, privacy and security baseline

English and Ukrainian are M5 acceptance languages, not cosmetic flags. Resource catalogs separate from code, locale fallback, plural/context templates, native language names, locale-aware time/date/number formats, UTF-8 errors and safe truncation. Test long translations, missing keys, font fallback, keyboard layout indication and changing locale. No hardcoded English-only dialogs. Keep repository technical documentation English.

All core actions keyboard reachable, logical tab order, visible focus, shortcuts documented, Escape/back/outside close as appropriate, text size and contrast, reduced motion, no reliance solely on color. Expose accessible names/roles/states/actions and focus events in toolkit; plan screen reader and native accessibility service, claiming only verified accessibility support. Mouse/touch target sizes chosen per mode; don't claim touch hardware while unimplemented.

Privacy: local by default, telemetry off, no ads, no covert network requests, opt-in diagnostics with preview/redaction and no secrets, offline-capable core, explicit permissions for sensitive operations, no compulsory online account. Recovery and authentication never trust app visual claims. Permission-aware file/clipboard access, handle transfer with reduced rights, session isolation, authorized screen capture/global input only when implemented behind native policy. Prevent lock-screen content exposure. Assets untrusted at decoding: checked lengths, overflow, decompression limits, bounded dimensions/memory/time, malformed files recover gracefully. Use reviewed libraries and isolate decoders; no parsing of arbitrary image/font input in kernel. Fuzz byte parsers/IPC on host and integrate regression fixtures in guest. Document unsafe invariants, lock order, resource quotas, race/TOCTOU defense, cancellation and cleanup. Do not disable SMEP/SMAP/NX/W^X or validation just to reach graphical boot. Keep debug paths out of production or behind explicitly verified policy.

## 10. Engineering performance targets and measurement

Keep the master specification's proposed reference targets; they are measurable goals, not unsupported promises. Choose and document reference host CPU/RAM, host OS, QEMU version/acceleration (TCG reproducible CI, KVM optional separate results), q35/OVMF version, guest vCPU and RAM, storage/cache policy, exact Git SHA, build profile, resolution, theme and workload. Suggested primary M5 VM 1 GiB RAM, 2 vCPUs, 1080p, with 1-vCPU and 4-vCPU variants and 720p fallback; adapt to measured M4 support. Do not compare TCG and KVM or debug and release as if equivalent. Measure cold/warm separately; report sample count (at least ten repeated runs where applicable), median, p95 and worst/failed trials. No cherry-picking.

| Metric | Initial engineering target / measurement |
|---|---|
| Boot readiness | Median <=10 s kernel entry to real usable login readiness on declared reference VM; UEFI and full power-on separately |
| Idle memory | <=256 MiB on 1 GiB reference VM, with explicit reclaimable cache/firmware exclusions and kernel/userspace/cache breakdown |
| Idle CPU | <=5% of one vCPU over 60 s quiet interval; use guest counters and host measurement as appropriate; no continuous polling |
| Simple interaction | Target 60 FPS at 1080p when backend permits; median and p95 frame time, missed frames, presentation method |
| Frame target | 16.67 ms at 60 frames/s; do not count draw completion as display presentation |
| Input | p95 <=50 ms VM input event to displayed response on specified backend; if actual display timing not available, report measured proxy and limitation |
| Memory | Stable frame/heap/handle counts after 1000 app spawn/exit and representative surface/resize cycles; separate bounded caches |
| Low-resource stress | Safe allocation failures, bounded memory, responsive recovery, effects reduced as appropriate |
| Data persistence | Check data and settings after reboot; no silent data loss or simulated operation |

At 1080p a packed 32-bit surface is about 7.91 MiB; at 4K about 31.64 MiB, before stride padding. Two full 4K buffers are about 63.28 MiB, and one full 4K write per frame at 60 FPS is approximately 1.85 GiB/s of writes alone. Use this to reason about cache and surface limits, not to claim a measured bandwidth. Benchmark compositing, text rendering, icon cache, window dragging, resize, scroll and idle/full-screen activity. Track CPU/RAM and frame timing before/after optimization, with real workload. Correctness/security take precedence over a numerical goal. If a target is missed, report it, optimize, or propose a justified measured ADR and retain transparent status. Do not manufacture a performance pass.

## 11. Implementation sequence and acceptance checkpoints

Each row below is an independently reviewable vertical slice. Substep labels M5.0–M5.12 are planning labels, not claims of already implemented milestones. Track each status as PLANNED, IN PROGRESS, VERIFIED or BLOCKED. Avoid huge mixed commits; retain working boot and prior regression compatibility. Add focused tests before/in parallel with code, run focused and full relevant regression at checkpoint, document results and then merge. Do not mark M5 verified until original gate and all stated mandatory M5 criteria are met.

| Slice | Deliverable / engineering work | Required evidence before checkpoint |
|---|---|---|
| M5.0 — Audit/gate | Verify actual M3/M4 completion; inspect driver/display/runtime, IPC, storage, service supervision, current branding. ADRs for display ownership, UI toolkit, protocol, security/auth, renderer, dependencies, asset manifest. Define reference VM, scope matrix and initial budgets. | Existing M3/M4 regression passes, known limitations and explicit prerequisites. Record SHA and proposed tests. If earlier gate fails, stop M5 implementation and resolve earliest prerequisite. |
| M5.1 — Native display/input | Restore/map boot framebuffer safely after page-table takeover; typed device interface, display owner, format/stride, initial modes and headless path. Real keyboard/pointer/scroll dispatch, bounded event queue. | Real guest pixels verified at two resolutions, odd-stride/channel-order host fixtures, checked bounds, impossible dimensions denied; QMP input reaches guest with actual events; headless boot and former regressions pass. |
| M5.2 — Renderer | CPU render primitives, blend/clip/paths/text candidate tests, double buffering, damage tracker, cache; backend contracts and output conversions. | Pixel/reference fixtures for alpha, clipping, negative/overflow coords, format, stride, old/new damage; malformed image/font input handled; native render test in QEMU, benchmark and allocations. |
| M5.3 — Ring 3 compositor / IPC | Service lifecycle, negotiated versioned protocol, real shared surfaces, capability validation, focus, presentation, buffer ownership/teardown. | Independent native clients display different surfaces simultaneously, exchange actual input/events; invalid IDs, handles, lengths, stride, occlusion, queue floods rejected; disconnect cleans memory; foreign buffer access denied; app crash leaves sibling and kernel running. |
| M5.4 — UI toolkit | Reactive state, layout, paint, focus, events, base controls, theme/resource API, widget suite and native sample app. | Host unit/component tests and native QMP interaction change real state, keyboard focus, clipping, resizing, disabled behavior, long strings; no host-only substitutes. |
| M5.5 — Assets/locales/themes | Integrate actual approved logo, Inter, JetBrains Mono, Fluent, original app icons/wallpaper, cursor variants, token set; resource catalog. | Reproducible asset manifest/notices, glyph coverage tests including Ukrainian, contrast checks, 16–24 px icon tests and guest screenshots both locales/themes with readable UI. |
| M5.6 — Window manager/shell | Real desktop shell, fixed top bar, Dock/launcher, window controls, maximize/minimize/restore, focus, move/resize, fullscreen and persistent setting side. | QMP launches two native programs, moves/resizes, minimizes/restores/maximizes/closes, toggles side and verifies exact visual order and hit targets; correct Z-order/focus; active state and actual process lifecycle. |
| M5.7 — Boot/session | Hybrid logo, saved theme/fallback, first-run Welcome, local secure account, Adaptive lock/login, session supervision. | No default password, actual create/login, wrong credentials rejected, unlock requires credentials, sensitive preview inaccessible, reboot persistence, headless/diagnostic boot, no fake progress; corrupt settings recovery. |
| M5.8 — Primary apps | Files with real VFS, tabs/split panes; Terminal native shell IO; Settings search and persistence. | Actual file bytes verified independently and after reboot; process IO/exit tested; changed settings genuinely applied and persisted; invalid operations report errors; separate apps survive sibling failure. |
| M5.9 — Other core apps | Calculator, Text Editor, Task Monitor. | Verified arithmetic/error vectors, real edit/save/reload, monitor data validated against actual process/counters; permitted terminate and denied foreign/protected tasks. |
| M5.10 — Multitasking & UX | Snap/overview/workspaces, compact notifications/control panel, dialogs/sheets/context menus, clipboard, accessible input, adaptive effects. | QMP Snap/layout transitions, workspace moves, notifications with real source/actions, clipboard isolation/limits, keyboard-only basic workflow, reduced effects; persistent layout/preferences where supported. Track extended custom/multi-output features explicitly. |
| M5.11 — Robustness/performance | Security review/fuzzing, stress, caches, recovery, benchmark, CI, screenshots, documentation. | Crash compositor and restore/reconnect or documented safe fallback; malformed IPC and assets, OOM, notification/event flood, resize and lifecycle stress, prior suites, reference resource measurements with actual failures disclosed. |
| M5.12 — Alpha gate | Integrate tested main, reproducible ISO/image and test evidence, accurate README/site status and draft release candidate. | Full original M5 gate and mandatory matrix below pass. Rebuild on clean host, SHA256 artifacts, observed actual boot/login and apps; release notes limitations. Do not claim stable/daily-driver or auto-publish a stable release. Follow existing release policy. |

## 12. Mandatory acceptance test matrix

Extend existing xtask and CI rather than replace them. Use native guest assertions plus QMP input/events, serial diagnostics and real screenshot capture (QMP screendump or justified native capture). Host tests are necessary but not sufficient. Serial success markers must be emitted only after actual observed guest assertions; guest pass/fail plus bounded host timeout/exit status. Test-only privileged hooks must not leak into production ISO. Keep old kernel, memory, syscall, ELF, scheduler, SMP and storage suites intact. Record headless failure and unavailable profiles explicitly, never count skipped tests as passes.

Minimum test cases (IDs proposed; match project naming conventions). Each test has real input, independently checked output, cleanup, timeout, expected status and artifact where applicable.

| ID | Functional assertion / evidence |
|---|---|
| GFX-01 | Boot normal image on q35/OVMF to actual login/desktop, real service readiness; headless boots to documented fallback. |
| GFX-02 | 1280x720 + 1920x1080 modes, actual guest screenshot and bounds; multiple pixel formats and odd stride via reference fixtures; unsupported mode errors. |
| GFX-03 | Runtime mapping still valid after CR3 replacement, user app cannot map/read/write raw display or arbitrary physical addresses. |
| GFX-04 | Blend/clip/damage reference pixels; move/resize/close clears old bounds, unchanged areas preserved, overlap and transparency correct. |
| IPC-01 | Negotiation, version mismatch, lengths/overflow, unknown enums, stale/reused IDs, wrong rights, inaccessible pointers, foreign surface access; safe errors, no kernel fault. |
| IPC-02 | Shared memory buffer creation/commit/release, no stale reference or untrusted concurrent writes affecting safety, disconnection/quota exhaustion reclaimed. |
| IPC-03 | Kill/malformed client and verify sibling app remains interactive; compositor restart/recovery or documented authenticated fallback. |
| IN-01 | Physical-like QMP keyboard/mouse, scroll, repeat, focus and click hit-testing; UA/US layout, long Ukrainian strings, focus restored after modal. |
| WIN-01 | Open independent app processes, drag, resize, overlap, focus, minimize/restore, maximize/restore, close, fullscreen, actual exit. |
| WIN-02 | Toggle window buttons side via Settings; verify left/right exact order, action hitboxes and persistence after reboot. |
| WIN-03 | Standard Snap layouts, minimum size, workspace switch and move-window, overview update, no ghost windows. |
| SHELL-01 | Actual Dock pin/reorder, app launch, running indicator tied to process; app launcher/search and keyboard navigation; no unsupported indicators as if connected. |
| SHELL-02 | Local toast/history/grouping/dismiss, DND, notification permission and rate-limits; context menu visible action, attached sheet focus and cancel. |
| AUTH-01 | First-run creation without shared/default password, wrong password rejection, lock/unlock, logout/login persistence; no bypass via app, shortcut, capture, clipboard or notifications. |
| AUTH-02 | Password database not plaintext, distinct salts, restricted access, entropy and KDF verified per ADR; credential storage error safe. |
| BOOT-01 | Approved leaf contour, dark/light saved theme where available, no name/bar, indeterminate vs actual supplied measured operation, non-blocking readiness, headless diagnostic fallback. |
| APP-01 | Files directory listing, tab and split pane, create actual file, copy/move/rename/read/write, compare independent checksums, persistent data after reboot; wrong permission/full-disk/overwrite paths. |
| APP-02 | Terminal executes native commands, verified stdout/stderr/exit status, resize, tabs, close/child lifecycle, escape/clipboard safety. |
| APP-03 | Settings localized search, apply theme/locale/window side/scale/motion, export/import validated prefs and reboot; malformed config fallback. |
| APP-04 | Calculator known tests and invalid/division-by-zero; Text Editor exact read/edit/save, unsaved cancel; Task Monitor real process values and authorized termination. |
| LOC-01 | English and Ukrainian catalogs/glyphs; focus order, large text/scale, no clipping of critical controls, dark/light and reduced-motion/opaque mode. |
| ASSET-01 | Exact approved logo source hash, versioned asset manifest/license notices, malformed/decompression-bomb image and font fixtures rejected without kernel crash. |
| STRESS-01 | Repeated 1000 process cycles where supported plus representative 1000 create/resize/close surfaces; memory/handle/frame accounting after cache trim/stable warm cache. |
| STRESS-02 | OOM, buffer count/size limit, event flood, device loss, dead client, repeated compositor crash with backoff; system safe and responsive. |
| PERF-01 | Reference boot, memory, idle CPU, 1080p frame timing and input latency with sample counts and limitations, low-effects comparison. |
| REG-01 | Prior milestone suites and clean reproducible release build, SHA256 ISO/kernel/guest resources; CI and serial logs preserved. |

Extended UX tests when implemented: custom Snap group restore, mixed DPI/per-output behavior, tag/search, Trash restoration, archive limits/zip-slip, bulk rename conflicts, quick preview, per-workspace wallpaper, clipboard formats, session recovery. Mark explicitly if blocked by missing device/driver or future dependency. For requirements assigned to M6–M11, maintain separate future acceptance entries in respective milestone documents; present no M5 screenshots as proof of later services.

### 12.1 Commands and evidence format

Use actual current repository commands documented in docs/TESTING.md; baseline examples available at review:
```sh
cargo xtask doctor
cargo fmt --all -- --check
cargo xtask image
cargo xtask test
cargo xtask test --suite memory-high
```
Use pinned profiles/targets for Clippy and host tests as repository requires (e.g. cargo test --locked with current workspace crate selection). Add proposed desktop suites under xtask such as `desktop`, `gui-ipc`, `desktop-recovery`, `desktop-perf` only when implemented and documented; do not claim these command names already exist. Capture actual output, exit code and reproducible task invocation. QEMU debug-exit conventions must remain limited to verified test profiles. Use clean reproducibility build and compare hashes for same inputs; document nondeterminism instead of concealing it.

For each checkpoint record:
```text
Milestone / slice:
Git commit / branch / base:
Environment and build profile:
Command(s) / exit code(s):
Guest VM profile / timeout / actual outcome:
Test IDs PASS / FAIL / NOT RUN / BLOCKED:
Log / screenshot / artifact paths + SHA256:
Security review / resource counts / performance observations:
Known limitations and deferred requirements (with owner-approved scope):
Next exact action / resume command:
```

Screenshots supplement, not replace functional assertions. Inspect actual guest screenshots at native resolution for clipping, focus, logo shape, colors, content and layout, in both languages/themes/scales. Keep concept previews explicitly labeled. Update docs/STATUS.md and appropriate handoffs, plus design/ABI/ADR/TESTING/SECURITY/THIRD_PARTY_NOTICES as affected. Update README, official site and release notes only to reflect actual verified status while keeping branding and kernel development isolated.

## 13. Definition of done / release policy

Follow docs/RELEASE.md and master project policy. M5 alpha is not stable, not a Windows/Linux replacement yet, and not an assurance of physical hardware support. Use versioning defined by the master specification (dev before M5, proposed 2.0.0-alpha.N after verified M5). The owner authorizes normal project Git work; publishing must follow existing release policy and not bypass validation or claim stable without owner approval.

M5 completion requires:
- Original master M5 acceptance met plus mandatory tests in this specification with evidence, and prior milestone gates still passed.
- Genuine independent native graphical desktop on B-nix kernel; no graphical code forced into Ring 0 except necessary early boot/device boundary.
- Real account creation and protected sessions; no default shared credentials, no fabricated application/system state.
- Independent apps, meaningful native operations, persistence and recovery; real file/terminal/settings/editor/calculator/task-monitor workflows.
- Both themes/locales, shared toolkit, approved logo, consistent Shell/Files/Terminal/Settings, mirrored window controls, native input, functional basic Snap/workspaces and actual test artifacts.
- Performance report and documented deficits, not false claims. Security limits, unimplemented advanced UX and M6+ features listed openly.
- Correct license and provenance records; reproducible build and actual native screenshots; coherent handoff and tested integration into main under existing Git policy.

If M5 cannot finish in the available session, deliver the last verified slice and exact resume state. Do not downgrade any gate simply to mark the milestone closed. If an existing requirement is technically incompatible with verified architecture, write an ADR explaining tradeoffs and raise the genuine conflict, rather than silently discarding it.

## 14. Initial action checklist for Codex

- [ ] Confirm correct GitHub account, origin and branch/HEAD. Inspect status, worktrees, remote and pending changes; preserve existing work.
- [ ] Store this document in a suitable project documentation path, suggested `docs/M5_DESKTOP_SPEC.md`, link from docs/SPEC.md and milestone M5 in ROADMAP.md without replacing master gates.
- [ ] Reconcile the spec with latest actual M3/M4 status and continue the earliest incomplete milestone; do not start GUI integration prematurely.
- [ ] When M5 is ready, inventory actual framebuffer/input/runtime/IPC/VFS/auth dependencies; create M5.0 ADRs and test plan; establish a measured reference environment.
- [ ] Preserve original brand assets; create provenance manifest, verify candidate licenses and dependency builds; select minimal working stack.
- [ ] Implement M5.1 onward in ordered verified slices and continue autonomously under standing policy.
- [ ] Record actual results, blocked features, commit/push/merge verified work and maintain the pause/resume handoff.
- [ ] Complete the real graphical alpha gate, prepare reproducible artifacts and accurate public documentation.

**End of owner-approved M5 implementation specification.**
