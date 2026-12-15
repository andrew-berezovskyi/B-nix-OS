# B-nix OS 2.0

B-nix OS is an experimental operating system with its own 64-bit Rust kernel. The current development image boots through UEFI in QEMU, validates the Limine memory map, initializes a physical frame allocator and its own page tables, and reports boot and exception diagnostics over COM1.

```bash
cargo xtask fetch
cargo xtask doctor
cargo xtask image
cargo xtask run --memory 1024 --cpus 2
cargo xtask test
cargo xtask test --suite memory-high
```

[Linux and WSL setup](docs/TESTING.md) · [Development status](docs/STATUS.md) · [Architecture](docs/ARCHITECTURE.md) · [Specification](docs/SPEC.md) · [Roadmap](ROADMAP.md)

The [legacy audit](docs/LEGACY_AUDIT.md) documents the original 32-bit prototype and how to reproduce its build. The project [license](docs/LICENSING.md) is pending the owner's decision.
