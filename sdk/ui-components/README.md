# Native Silver Birch pixel sample

The host PPM example and freestanding executable share the same Silver Birch control recipe. The host command still accepts the three original theme arguments and writes the same 392 × 128 P6 image.

From the repository root, using the pinned toolchain on Linux or WSL2, build the native sample with:

```bash
sample=$(bash sdk/ui-components/build-native.sh)
```

The resulting static ELF is `target/sdk-ui-cargo/x86_64-unknown-none/release/bnix-sdk-ui-native`. The build command maps checkout paths to `/bnix` in compiler diagnostics and fixes the native release profile to one codegen unit with fat link-time optimization. It also uses a scoped Rust compiler wrapper to make the six first-party target crate disambiguators independent of the checkout path. Cargo still selects the locked dependencies and owns output filenames and cache keys. These settings let the separate-source check compare the ELF byte-for-byte. The sample uses the same userspace linker layout and console runtime as the SDK CLI sample. Its single entry thread owns a private 200,704-byte canvas in the writable data segment. Before rendering, it checks that the canvas begins zeroed. It paints the light, dark and high-contrast frames and checks literal RGBA reference pixels for the background, primary button, focus outline and selected state.

The native sample then clears the same canvas and paints one quarter of the approved Silver Birch contour using a fixed measurement fixture. It checks the exact stroke color at the path seam and transparency at an unpainted part of the stem and outside the mark. The fixture supplies neither real startup progress nor a readiness signal. The host PPM controls remain the same.

The sample also paints a bounded thumbnail from a known immutable frame associated with a local window and workspace fixture. It verifies two exact scaled and blended pixels. After switching the fixture to locked policy, it checks that the frame provider was never called and both old pixels were replaced by the opaque placeholder. A pixel outside the tile remains transparent. The fixture uses the shared renderer and no external window service.

After successful checks the program writes `SDK_UI_COMPONENTS: pixels verified` followed by a newline and exits 0. Exit 1 indicates console failure, 2 indicates a panic, and 3 indicates a canvas or pixel verification failure.

To exercise the sample in QEMU, build the normal boot tree and then create a private test image with a fresh evidence directory.

```bash
cargo xtask fetch
cargo xtask image
evidence=$(mktemp -d)
cargo xtask sdk-ui-smoke "$sample" "$evidence/results"
```

The two guests run the sample as the initial Ring 3 process on the ordinary kernel. The harness requires the pixel marker, exit 0 and frame recovery. This exercise renders into process memory. Screen presentation and GUI IPC have separate integration gates.
