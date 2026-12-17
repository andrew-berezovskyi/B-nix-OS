# B-nix OS SDK

The [native Rust CLI template](rust-cli/) builds a static x86-64 ELF for the current B-nix loader. It pins the same Rust toolchain as the repository, uses the in-tree runtime and linker layout, and stages package metadata in the [M7 manifest format](../docs/PACKAGE_FORMAT.md).

## Verify both examples

From the repository root, run the following on Linux or WSL2 after installing the pinned toolchain. The command uses Bash, GNU Coreutils, GNU sed and locked offline Cargo builds.

```bash
report=$(bash sdk/verify.sh)
cat "$report"
(cd "$(dirname "$report")" && sha256sum -c SHA256SUMS)
```

The command prints the path to a report after every check passes. It stages and validates the sample ELF and M7 manifest, then packs both into a provisional `hello-bnix.bnpkg` archive and checks the decoded bytes against staging. The package check rejects same-size tampering and the ELF check rejects a malformed executable with matching package metadata. The command runs the toolkit reference-pixel test and renders and inspects the 392 × 128 PPM output in light, dark, and high contrast. It also builds the freestanding UI example and copies `bnix-sdk-ui-native` into the report directory. The report includes the actual manifest and digests for all seven artifacts. Build logs and rejection evidence are kept beside it. The output defaults to `target/sdk-verify` and can be overridden with one directory argument. Each run has its own report directory and can reuse Cargo build output in the selected directory.

GitHub Actions runs this command with two fresh output directories, verifies every artifact against its recorded SHA-256, and compares the two checksum files. Both reports are retained under `target/bnix/sdk-verification` in the workflow evidence. The native UI smoke test rechecks the reported checksum of the staged ELF before running that exact file in QEMU. A separate clean source checkout also rebuilds and byte-compares the ELF. Run the two verification builds locally with distinct output directories. Native window behavior, desktop resolution checks, and guest installation have separate milestone criteria.

The workflow validates the staged CLI package under a disposable Ed25519-signed catalogue using the exact dependency plan. The test compares the verified archive bytes with the staged CLI and hands the identical ELF to the isolated guest run. A deliberately altered payload must fail the same plan before the test writes the executable. See the `signed-cli.result.txt` workflow evidence.

## Build and validate

On Linux or WSL2, install Rustup and the pinned toolchain. The staging script uses Bash and GNU Coreutils. Install GNU binutils if you want to inspect the executable with `readelf`.

```bash
rustup toolchain install 1.88.0 --profile minimal --component clippy,rustfmt --target x86_64-unknown-none
stage=$(bash sdk/rust-cli/stage.sh)
readelf -h -l -W "$stage/bin/hello-bnix"
cat "$stage/manifest.tsv"
```

Run these commands from the repository root. Each staging run creates a new directory under `target/sdk-rust-cli` by default. An optional target directory argument keeps Cargo output and staging files elsewhere. The staged directory contains `bin/hello-bnix` and a manifest with the actual file length and SHA-256. The script verifies the staged manifest with `bnix-package` and checks the ELF with `bnix-elf`, the parser used by the kernel loader. The SDK verifier also exports a provisional package archive. Signing and installation remain separate integration tasks.

## Adapt the template

Start with `rust-cli/src/main.rs` for application code and `rust-cli/package-header.tsv` for metadata. The standalone Cargo workspace uses relative paths to the checkout's B-nix crates. To rename the executable, update the binary name in the Cargo manifest, linker directives and staging script, then update the package entry path. The verifier uses the launch entry from the parsed M7 manifest. Keep the staging tree under your control during verification. It accepts only the manifest, the single declared regular ELF file and its containing directories.

The template uses only `write_console` and `exit` from the current [native ABI](../docs/ABI.md). It writes a short message to the bootstrap console, exits with 0 on success, and returns 1 for a console error or 2 on panic. Those are application exit codes. The current loader supplies a native entry stack and expects a fixed x86-64 executable without dynamic linking or TLS. Treat repository revision changes as potential ABI and runtime compatibility changes.

## Run the CLI sample in an isolated guest

Use the staged ELF as the initial process of a separate test image. The command
uses the normal kernel and a private initramfs containing the unmodified sample
at `/sbin/init`. Both QEMU CPU profiles must report the sample's console line,
exit 0, and full frame recovery before the test succeeds.

```bash
cargo xtask fetch
cargo xtask image
stage=$(bash sdk/rust-cli/stage.sh)
evidence=$(mktemp -d)
cargo xtask sdk-cli-smoke "$stage/bin/hello-bnix" "$evidence/results"
```

The normal image and its built-in shell remain unchanged. This exercises the
real loader and syscall ABI under QEMU. Installing an SDK package and launching
it from a running desktop require the native package and process integration.

## Explore UI components

The host Rust example renders three Silver Birch control states into a binary PPM. It uses the same software surface and control paint recipes as the desktop code. Read the image left to right for a primary button at rest, the same button with keyboard focus, and a selected menu row. The example draws control chrome. Labels and input events belong to the caller.

```bash
cargo run --locked --offline --manifest-path sdk/ui-components/Cargo.toml \
    --target-dir target/sdk-ui-components -- light target/sdk-ui-components/light.ppm
cargo run --locked --offline --manifest-path sdk/ui-components/Cargo.toml \
    --target-dir target/sdk-ui-components -- dark target/sdk-ui-components/dark.ppm
cargo test --locked --offline --manifest-path sdk/ui-components/Cargo.toml \
    --target-dir target/sdk-ui-components
```

The renderer also accepts `high-contrast`. All three modes produce 392 × 128 images. A PPM viewer can open the files directly. The regression test checks their encoding, size, and reference colors for each theme.

For the wider desktop, run `cargo xtask desktop-preview target/sdk-desktop-preview` from the repository root to inspect generated output from the in-tree renderer and toolkit components. The [M5 desktop specification](../docs/M5_DESKTOP_SPEC.md) describes the native UI target. Native GUI application templates depend on the window and compositor integration.

The [freestanding Silver Birch example](ui-components/README.md) executes the same control rendering recipe in Ring 3 under QEMU. It checks actual RGBA reference pixels in private process memory for light, dark and high contrast and reports the result over the console.

## Verification record

S-1001 passed formatting, native and host Clippy with warnings denied, and two locked offline build-and-stage runs in distinct Cargo target directories under WSL2 with Rust 1.88.0. Both executables and manifests matched byte-for-byte. GNU readelf confirmed little-endian x86-64 ELF64 EXEC, entry at `0x410000`, separate RX code and R data segments, and an NX stack. The verifier rejected an incorrect digest, an unsupported package manifest header, and a corrupted ELF even when the manifest supplied its matching digest. See `target/sdk-verification/checks.log`.
