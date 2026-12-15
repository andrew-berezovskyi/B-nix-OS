# Contributing to B-nix OS

Read [AGENTS.md](AGENTS.md), the [operating system specification](docs/SPEC.md), and [development status](docs/STATUS.md). Work from the current main branch. Keep presentation and kernel changes in separate branches or commits and preserve the legacy refs.

- For kernel changes, run the relevant [host and QEMU tests](docs/TESTING.md). Record failure reproduction, the exact command, and the VM profile. Include serial diagnostics where relevant.
- For website and documentation changes, use the [website workflow](docs/WEBSITE.md). Write public and technical repository content in English and use verified status when describing a feature.
- File a bug with expected and actual behavior. Use Discussions for open-ended design questions. Send vulnerabilities through the [security reporting process](SECURITY.md).
- Keep patches focused. Document unsafe invariants, new third-party dependencies and licenses, regressions, and any checks that could not run.
- Preserve user storage and use disposable VM disks. Keep secrets and generated binaries out of changes.

The [project license decision](docs/LICENSING.md) remains pending. The project does not ask contributors to assume an unpublished license.
