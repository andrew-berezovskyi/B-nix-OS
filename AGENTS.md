# B-nix OS

- Write all repository content in English, including README files, documentation, source comments, test fixtures, and developer-facing messages.
- Use only the GitHub account `andrew-berezovskyi` for B-nix OS. Explicitly select it when several accounts are available, verify the active account before authenticated operations, and use `https://github.com/andrew-berezovskyi/B-nix-OS.git` as `origin`.
- Keep identity and credential selection repository-local. Use protected credentials, never commit secrets, and leave other repositories and GitHub accounts alone.
- Before making changes, read `docs/SPEC.md`, `docs/STATUS.md`, the current ADRs, and the relevant source and tests. Check the branch, HEAD, and local changes.
- Start with the earliest unverified milestone. Update status after running the build and tests. Record commands, exit codes, VM profiles, and log paths.
- Preserve legacy refs and user data. Use disposable VMs and disk images. Integrate verified development changes into `main` using ordinary Git merges or fast-forwards. Preserve shared history.
- Build an independent x86-64 Rust kernel. Limit assembly to machine instructions and HAL transitions. Document each unsafe invariant. Install interrupt handlers before enabling IRQs.
- Use the pinned toolchain, `Cargo.lock`, and verified boot asset hashes. Retain third-party notices. The project license is pending the owner's decision.
- Work on Linux or WSL2. Follow `docs/TESTING.md`. Verify VM outcomes using diagnostics emitted by the kernel.
