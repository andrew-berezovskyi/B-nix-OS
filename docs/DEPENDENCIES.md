# Dependencies

| Component | Verified version | Purpose |
|---|---|---|
| Rust and Cargo | 1.88.0 | Host tools and `x86_64-unknown-none` kernel |
| Limine | v10.6.6, binary commit `e0e61c9` | UEFI assets with pinned SHA-256 |
| QEMU | 8.2.2, Ubuntu `1:8.2.2+ds-0ubuntu1.13` | q35 and TCG emulation |
| OVMF | Ubuntu Noble, 4 MiB CODE/VARS | QEMU UEFI firmware |
| Xorriso | 1.5.6 | UEFI ISO creation |
| binutils | 2.42 | ELF inspection |
| curl and coreutils | Ubuntu Noble, coreutils 9.4 | HTTPS download and SHA-256 |

The workspace has no third-party Cargo packages. `Cargo.lock` is tracked. See [third-party notices](../THIRD_PARTY_NOTICES.md) and [test hardware](HARDWARE.md).
