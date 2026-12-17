# Native Silver Birch pixel sample

The host PPM example and freestanding executable share the same Silver Birch control recipe. The host command still accepts the three original theme arguments and writes the same 392 × 128 P6 image.

From the repository root, using the pinned toolchain on Linux or WSL2, build the native sample with:

```bash
CARGO_INCREMENTAL=0 cargo build --locked --offline --release \
    --target x86_64-unknown-none --manifest-path sdk/ui-components/Cargo.toml \
    --features native --bin bnix-sdk-ui-native --target-dir target/sdk-ui-cargo
```

The resulting static ELF is `target/sdk-ui-cargo/x86_64-unknown-none/release/bnix-sdk-ui-native`. It uses the same userspace linker layout and console runtime as the SDK CLI sample. Its single entry thread owns a private 200,704-byte canvas in the writable data segment. Before rendering, it checks that the canvas begins zeroed. It paints the light, dark and high-contrast frames and checks literal RGBA reference pixels for the background, primary button, focus outline and selected state.

After successful checks the program writes `SDK_UI_COMPONENTS: pixels verified` followed by a newline and exits 0. Exit 1 indicates console failure, 2 indicates a panic, and 3 indicates a canvas or pixel verification failure.

To exercise the sample in QEMU, build the normal boot tree and then create a private test image with a fresh evidence directory.

```bash
cargo xtask fetch
cargo xtask image
evidence=$(mktemp -d)
cargo xtask sdk-ui-smoke \
    target/sdk-ui-cargo/x86_64-unknown-none/release/bnix-sdk-ui-native "$evidence/results"
```

The two guests run the sample as the initial Ring 3 process on the ordinary kernel. The harness requires the pixel marker, exit 0 and frame recovery. This exercise renders into process memory. Screen presentation and GUI IPC have separate integration gates.
