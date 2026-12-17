# B-nix OS

- Write all repository content in English, including README files, documentation, source comments, test fixtures, and developer-facing messages.
- Use only the GitHub account `andrew-berezovskyi` for B-nix OS. Explicitly select it when several accounts are available, verify the active account before authenticated operations, and use `https://github.com/andrew-berezovskyi/B-nix-OS.git` as `origin`.
- Keep identity and credential selection repository-local. Use protected credentials, never commit secrets, and leave other repositories and GitHub accounts alone.
- Before making changes, read `docs/SPEC.md`, `docs/STATUS.md`, the current ADRs, and the relevant source and tests. Check the branch, HEAD, and local changes.
- Start with the earliest unverified milestone. Update status after running the build and tests. Record commands, exit codes, VM profiles, and log paths.
- Preserve legacy refs and user data. Use disposable VMs and disk images. Integrate verified development changes into `main` using ordinary Git merges or fast-forwards. Preserve shared history.
- Run disk tests only against regular-file virtual images freshly created for the test. Preserve the same disposable image for paired restart cases when needed. Treat host disks, partitions, and host operating-system configuration as outside test scope.
- Build an independent x86-64 Rust kernel. Limit assembly to machine instructions and HAL transitions. Document each unsafe invariant. Install interrupt handlers before enabling IRQs.
- Use the pinned toolchain, `Cargo.lock`, and verified boot asset hashes. Retain third-party notices. The project license is pending the owner's decision.
- Commit dependency changes together with the owning workspace's `Cargo.lock` on the originating branch. Run `bash tools/qa/check-lock.sh --ref HEAD` on the exact commit before publishing. The check covers the root and both independent SDK workspaces present in that revision. Install the repository-local pre-push check with `bash tools/qa/install-lock-hook.sh`. CI verifies the lockfiles before linting and retains `--locked` for Cargo checks.
- Work on Linux or WSL2. Follow `docs/TESTING.md`. Verify VM outcomes using diagnostics emitted by the kernel.
- For repository presentation and the official website, read [the branding specification](docs/BRANDING_SPEC.md) and [branding status](docs/BRANDING_STATUS.md). Keep site changes isolated from kernel work.
- To resume work, read [the handoff index](docs/RESUME.md) and the relevant [kernel](docs/RESUME_KERNEL.md) and [branding](docs/RESUME_BRANDING.md) handoffs. Inspect the current branch and remote state before resuming.
- For parallel development, read [the team board](docs/coordination/BOARD.md) and [integration record](docs/coordination/INTEGRATION.md) before assigning work. Keep subsystem branches and test output isolated and serialize changes to shared interfaces and main.
- Follow the [owner-approved M5, M7, M8 and M10 parallel plan](docs/coordination/M5_M7_M8_M10_PARALLEL_DEVELOPMENT.md) for the current high-level cycle. Keep the native acceptance gates and the low-level pause in effect.
- On request to pause, stop starting new tasks. Record the stopping point, test evidence, known issues, decisions, and ordered next steps in the relevant handoffs and status documents. Commit and push the checkpoint, merge verified changes into `main`, keep unfinished work on its own branch, and verify active worktrees are clean.
- For an end-of-day checkpoint, review all worktrees, branches and stashes. Record exact tested and retained refs under `docs/checkpoints/`, preserve unpublished work without rewriting remotes, and close agent processes that can still change source. Follow [the handoff index](docs/RESUME.md) before assigning new work.
