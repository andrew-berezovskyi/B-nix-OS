# B-nix OS 2.0 — Autonomous Parallel Development: M5, M7, M8, M10

> English translation of the owner-supplied `B-nix_OS_M5_M7_M8_M10_Parallel_Development.md`. The original file's SHA-256 is `e523f6a1c6ee3b45f73281103ddf40f6103d52a18af430b5350527c340aeccdc`.

Continue developing B-nix OS 2.0 as chief architect, technical lead, and coordinator of the subagent team.

## 1. Main Objective

Repository: https://github.com/andrew-berezovskyi/B-nix-OS\
GitHub account: `andrew-berezovskyi`

B-nix OS 2.0 is an independent 64-bit operating system with its own modular monolithic Rust kernel, graphical environment, system applications, and software ecosystem.

Continue active development of M5 and M7. Start independent high-level M8 and M10 components in parallel.

The main priority remains getting the real B-nix OS graphical environment running in QEMU. Avoid creating a separate operating system simulation.

Do not build a separate Desktop Simulator or an alternative graphics engine. Use the existing Rust components and graphical preview tools.

## 2. Restore the Current State

Before starting:

1. Check the current state of `main`, all team branches, and all worktrees.
2. Check unmerged commits, unfinished tasks, and GitHub Actions results.
3. Read the current documents:
   - AGENTS.md
   - ROADMAP.md
   - docs/SPEC.md
   - docs/STATUS.md
   - docs/ARCHITECTURE.md
   - docs/ABI.md
   - docs/DECISIONS.md
   - docs/TESTING.md
   - docs/M5_DESKTOP_SPEC.md
   - docs/PACKAGE_FORMAT.md
   - docs/RESUME_HIGH_LEVEL.md
   - docs/RESUME_KERNEL.md
   - docs/coordination/BOARD.md
   - docs/coordination/INTEGRATION.md
   - docs/coordination/EXECUTION_PLAN.md
4. Take into account all new documents created since the previous session.
5. Rewrite verified components only for a substantiated technical reason.
6. Preserve existing M4 work and every experimental branch.

The current cycle focuses on independent high-level development. New low-level kernel, driver, and hardware-platform work remains paused pending a separate decision by the owner.

Respect environmental restrictions and access policies. When a particular task is inaccessible, record the blocker and continue with other genuinely independent tasks.

## 3. Team Organization

Use the existing team of six roles:

- Team Lead — architecture and integration.
- Kernel — kernel and architectural contracts.
- Desktop — graphics engine, compositor, and Desktop Shell.
- Platform — installer, package system, and system services.
- Apps — UI Toolkit and applications.
- QA — independent quality verification.

Reuse existing agents and create duplicates only when necessary.

Account for the actual limit on simultaneously active subagents. If the environment supports only three active specialists, rotate them and assign subsequent tasks automatically.

The Kernel agent may resume paused low-level implementation only with separate authorization. Involve that agent as needed to document existing architectural contracts and check component compatibility.

Create or update the M5, M7, M8, and M10 task queue.

Assign each task:

- A unique ID.
- A responsible agent.
- A priority.
- Dependencies.
- Files permitted for editing.
- Expected results.
- Acceptance criteria.
- Required tests.

Indicative allocation of effort:

- M5 — 50%.
- M7 — 25%.
- M8 — 15%.
- M10 — 10%.

Adjust this allocation dynamically according to actual dependencies, blockers, and test results.

## 4. M5 — Desktop Environment and Native Applications

M5 is the highest priority for the current cycle.

Continue development under the approved M5 specification and Silver Birch design identity.

### 4.1. Desktop Shell

Develop and integrate:

- The top system panel.
- Dock.
- Application menu.
- Launcher.
- Notification Center.
- Control Center.
- Context menus.
- System dialogs.
- Virtual desktops.
- Overview of open windows.
- B-nix Snap.
- Focus management.
- Window movement and resizing.
- Minimize, maximize, restore, and close.

Follow the approved window-button order. Close must always be the outermost button, followed inward by maximize and then minimize. Mirror the order when switching the buttons to the other side.

### 4.2. B-nix UI Toolkit

Develop the project's declarative, reactive Rust UI library:

- Buttons.
- Text fields.
- Password fields.
- Checkboxes.
- Radio buttons.
- Switches.
- Sliders.
- Progress bars.
- Combo boxes.
- Lists.
- Tables.
- Tree views.
- Tabs.
- Scroll views.
- Tooltips.
- Menus.
- Dialogs.
- Notifications.
- Layout containers.

Ensure consistent styling, keyboard navigation, proper focus management, localization, scaling, and support for Reduced Motion.

### 4.3. Graphics and Design

Continue using the approved resources:

- Inter.
- JetBrains Mono.
- Microsoft Fluent System Icons.
- B-nix Sculpted application icons.
- Liquid Silver wallpapers.
- The approved B-nix OS logo.
- Light, dark, and high-contrast themes.
- The original Silver Birch visual identity.

Comply with the licenses for graphical resources, fonts, and libraries. Use or adapt Bibata only under a verified license and in accordance with its attribution requirements.

Avoid visually identical copies of macOS or Windows interfaces. B-nix OS must have its own recognizable identity.

### 4.4. System Applications

Continue developing and integrating:

**Files:**
- List and tile views.
- Tabs.
- Dual-pane mode.
- Sorting.
- Search.
- Navigation.
- Context operations.
- Accurate presentation of states and errors.

**Terminal:**
- Command history.
- Text selection.
- Scrolling.
- Tabs.
- Font settings.
- Light and dark themes.
- An interface for native shell integration.

**Settings:**
- Categories.
- Localized search.
- Personalization.
- Window settings.
- Dock settings.
- Language.
- Scaling.
- Accessibility.
- Animations.
- Updates.
- System information.

**Calculator:**
- Standard mode.
- Scientific mode.
- Calculation history.
- Error handling.

**Text Editor:**
- Tabs.
- UTF-8 editing.
- Undo and redo.
- Find and replace.
- Line numbers.
- An interface for saving files.

**Task Monitor:**
- Process sorting.
- Search.
- Resource display.
- Graphical components for statistics.
- Interfaces for connecting real system data.

Label test data explicitly. Report actual system metrics only when measured.

### 4.5. Boot and Session UX

Develop independent components:

- Hybrid Boot Animation with a highlighted logo contour.
- Adaptive Lock Screen.
- A large central clock.
- Welcome Screen.
- Language and theme selection.
- Loading state.
- Sign-in interface.
- Visual error states.

Keep a clear boundary between finished graphical components and native system services that have yet to be integrated.

### 4.6. M5 Verification

Use the existing Rust renderer and preview generation tools.

Generate outputs from the actual graphics code. Hand-built mockups do not meet this requirement:

- Desktop.
- Files.
- Terminal.
- Settings.
- Calculator.
- Text Editor.
- Task Monitor.
- Lock Screen.
- Welcome Screen.

Verify at least:

- 1280×720.
- 1920×1080.
- Light and dark themes.
- English and Ukrainian localizations.
- Text overflow.
- Scaling.
- Component boundaries.
- Keyboard navigation.
- Rendering determinism where applicable.

## 5. M7 — Packages, Store, and Updates

Continue developing the existing package architecture and its independent components.

Implement and improve:

- The B-nix OS package format.
- Application metadata.
- Versions.
- Dependencies.
- Conflict detection.
- Architecture compatibility checks.
- Package catalogs.
- Stable, Beta, and Development channels.
- Planning for installation, removal, and updates.
- Package integrity verification.
- The transaction model.
- Rollback planning.
- Error handling.
- Policies for automatic update checks.

Develop the graphical B-nix Store:

- Home page.
- Categories.
- Search.
- Application page.
- Description and screenshots.
- List of installed applications.
- Available updates.
- Channel settings.
- Progress indicators.
- Error display.
- Operation history.

Use local test catalogs and restricted test environments until native storage services and the network stack are available.

An installation must perform the operation it reports. A graphical status change alone is insufficient.

Mark M7 complete only after real native installation, launch, update, removal, and recovery of applications work.

## 6. M8 — Installer and First-Run Experience

Start the independent M8 components in parallel.

Use the Minimal installer style with the approved Silver Birch design and the shared B-nix UI Toolkit.

Develop the screens:

1. Welcome.
2. Language and region selection.
3. Keyboard layout selection.
4. Selection of Live Mode, standard installation, or advanced installation.
5. System component selection.
6. Storage drive selection.
7. Review of planned changes.
8. Local profile setup.
9. Privacy settings.
10. Update policy.
11. Installation progress.
12. Completion or error display.

Implement an independent installer state model:

- Forward and backward navigation.
- Validation of entered settings.
- Generation and verification of the installation plan.
- Cancellation.
- Operation retries.
- Accurate error presentation.
- Separation of planning and execution.

Until native storage capabilities are ready, use only explicitly identified test models and files created specifically for testing.

Keep the owner's physical disks outside the scope of all installer operations.

Label test scenarios as tests. Only a genuine installation can be reported as a successful B-nix OS installation.

Prepare the architecture so the native installation service can be connected later without rewriting the entire UI.

## 7. M10 — Developer Platform and SDK

Start independent high-level developer platform components.

The main goal is to make future native B-nix OS applications easier to build.

### 7.1. SDK

Prepare or develop:

- Documentation for the current ABI and supported APIs.
- Rust application templates.
- Graphical application templates.
- Examples of using the B-nix UI Toolkit.
- A standard project structure.
- Application metadata.
- Package creation tools.
- Validation of projects and manifests.
- Local examples for developers.
- Build and test instructions.

Reuse existing M7 tools. The SDK and package system must use shared formats and contracts.

### 7.2. Developer Tools

Develop:

- Example applications.
- A demonstration set for UI Toolkit components.
- Localization validation tools.
- Graphics asset validation tools.
- Helper commands for local builds and testing.
- Documentation of developer errors.

Label unstable APIs as such and keep invented APIs out of the public SDK's supported surface.

### 7.3. B-nix AI Assistant

If resources are available, start only independent components:

- Graphical interface.
- Conversation history model.
- AI provider settings.
- Architecture for connecting future local and network models.
- Display of user permissions.
- Missing or unavailable backend states.

Keep the AI assistant a secondary priority in the current cycle.

When the backend is disconnected, do not simulate replies as actual model outputs. Keep secrets and API keys out of the public repository.

## 8. Shared Architecture

Keep B-nix OS a single coherent system.

All new components should use the following where possible:

- The shared B-nix UI Toolkit.
- The shared graphics engine.
- Shared design tokens.
- Shared localization mechanisms.
- The shared asset catalog.
- Shared package formats.
- Consistent system interfaces.
- Typed Rust APIs.
- Consistent error-handling approaches.

Prevent agents from building multiple incompatible implementations of the same capability.

Add dependencies only when they serve a justified purpose beyond convenient rapid prototyping. Before adding one, verify its license, security, target architecture support, freestanding or `no_std` support where needed, and long-term compatibility.

## 9. Testing and Independent QA

Each agent must test their own changes.

QA independently verifies results before critical changes are integrated.

Use the relevant existing checks:

- Rust unit tests.
- Integration tests.
- Host tests.
- Formatting.
- Clippy.
- Freestanding builds.
- Graphical reference tests.
- Localization checks.
- Invalid-input checks.
- Boundary-value checks.
- Component compatibility checks.
- Regression QEMU suites for the existing native system.
- Build reproducibility checks.
- GitHub Actions.

Run focused tests for individual tasks. Reserve the full, costly regression suite for important integration checkpoints or when a change requires it.

Clearly distinguish these statuses in reports:

- Verified Component.
- Verified Host Preview.
- Native VM Verified.
- Integration Pending.
- Blocked.
- Milestone Accepted.

Require native VM evidence to claim a component works in QEMU. A passing host test establishes host coverage.

## 10. GitHub and Autonomous Integration

Work on the B-nix OS repository under the `andrew-berezovskyi` account.

You may autonomously:

- Run necessary development commands.
- Use existing worktrees.
- Create working branches.
- Create commits.
- Push changes.
- Create pull requests.
- Merge verified changes.
- Run CI.
- Fix CI failures.
- Update documentation, the roadmap, and the task board.
- Distribute new tasks among agents.

Routine Git operations do not require my confirmation each time.

Respect the environment's actual permissions, access rules, and confirmation requirements where they apply.

Preserve important experimental work, legacy branches, and other agents' unsaved work.

Save a Git checkpoint after each completed logical stage.

## 11. Continuous Autonomous Work Cycle

Assign more than one task per agent as work continues.

Run a repeating cycle:

1. Check the current state.
2. Identify the next independent tasks in priority order.
3. Distribute them among available agents.
4. Wait for actual results.
5. Review the code and tests.
6. Integrate verified changes.
7. Fix issues found.
8. Update the task board and documentation.
9. Save a checkpoint.
10. Move automatically to the next available tasks.

When an agent finishes a task, assign the next one according to project priorities and the agent's specialty.

If a missing native component blocks a task, document the exact dependency, save the work, and move on to another independent task.

Avoid unnecessary components whose sole purpose is to increase commit counts, test counts, or formal progress.

Continue within the available resources, tools, permissions, and limits.

## 12. Current Cycle Completion Criteria

Expected result:

**M5:**
- Independent graphical components completed as far as possible.
- A coherent Desktop Shell.
- A developed UI Toolkit.
- Functional models of system applications.
- Actual graphical previews.
- A documented list of native dependencies.

**M7:**
- A developed shared package architecture.
- Verified models for dependencies, operations, and updates.
- An integrated Store UI.
- Documented native installation dependencies.

**M8:**
- Implemented independent installer components.
- A verified state model.
- Actual installer previews.
- Interfaces ready for subsequent native integration.

**M10:**
- The first useful SDK components.
- Examples and templates for 64-bit Rust applications.
- Shared package creation tools.
- Documented capabilities and limitations.

Obtain separate approval from the owner before changing the official M4–M11 acceptance criteria.

Keep M5, M7, M8, and M10 open until the official criteria are met. Readiness of independent components alone is insufficient.

## 13. Saving Work and Resuming

Update the development handoff document regularly so work can continue without losing information after the session ends or the context or usage limit is reached.

Record:

- The last verified SHA.
- The state of each agent.
- The state of each active branch.
- Unfinished tasks.
- Test results.
- Issues found.
- Native dependencies.
- The exact sequence of next actions.
- The required verification commands.
- Links to CI and graphical artifacts.

## 14. Reporting and Language

Provide all replies, reports, explanations, and messages for me in Ukrainian.

Use English for source code, comments, repository documentation, branch names, task names, commits, and pull requests.

Include in the report:

- What was actually implemented.
- Which agents worked.
- Which tasks were completed.
- Which commits were merged into `main`.
- The test results obtained.
- Which components are available only on the host.
- What already works in QEMU.
- Which blockers remain.
- Which tasks have the highest priority next.

Report completion percentages accurately and claim capabilities only when they have actually been verified.

Begin now. Organize the team, restore the current context, assign the tasks, and proceed with the sequential implementation of independent M5, M7, M8, and M10 components. Continue beyond planning when available tasks can be carried out.
