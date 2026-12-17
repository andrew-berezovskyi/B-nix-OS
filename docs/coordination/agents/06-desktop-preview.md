# Host desktop preview verification

Q-655 adds a standard-library Python verifier for the five profiles emitted by `cargo xtask desktop-preview`. It checks that two independently generated directories contain the same exact expected PNG inventory and that each corresponding file agrees byte for byte. It verifies the fixed RGB8 format, image dimensions, PNG chunk CRCs, DEFLATE framing, unfiltered rows and background/elevated palette samples. SHA-256 values in the output are for identifying the accepted artifacts.

Generate both sets from the same source revision and pinned toolchain in separate empty directories.

```sh
cargo xtask desktop-preview target/bnix/desktop-preview
cargo xtask desktop-preview target/bnix/desktop-preview-replay
python3 tools/qa/desktop-preview.py target/bnix/desktop-preview target/bnix/desktop-preview-replay
```

On WSL2 the independently generated lead artifacts passed with three 1280×720 and two 1920×1080 profiles. The decoded samples matched the light, dark and high-contrast palettes. The positive verifier exited 0. Eight negative cases in temporary copies exited 1 with their specific diagnostics. They exercised reusing the same directory, a missing profile, different replay bytes, a corrupt CRC shared by both copies, an extra profile, an oversized decompressed row stream, wrong dimensions and a wrong theme pixel even with recomputed PNG CRCs. See `target/bnix/qa/q655-positive.log` and `target/bnix/qa/q655-negative.log` in the isolated QA worktree.

These are deterministic host-rendering checks. The verifier does not assess text placement or translation quality, graphics input and scanout, or native QEMU desktop acceptance. Generator changes to the profile names, output format or theme samples may require corresponding verifier updates.
