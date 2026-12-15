# Migration from v1

`legacy/v1-x86` and `legacy-v1-baseline` preserve the original `main` SHA. Rebuild it from a source archive in a disposable directory using the [legacy audit](LEGACY_AUDIT.md). The existing `c_drive.img` remains in Git history and the migration checkout preserves the local file as ignored data. v2 never attaches it to QEMU. User data has not been migrated.

v2 uses a new Rust workspace, ELF64, UEFI, Limine, and `xtask`. The C code, Makefile, historical build products, ISO, and assets are available through the legacy refs. The stabilization branch and its Linux prototype remain available separately.

Verified development changes are integrated into `main` without rewriting shared history.
