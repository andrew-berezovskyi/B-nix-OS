#!/usr/bin/env bash
# Build and check the repository's two SDK examples.
set -euo pipefail

if (( $# > 1 )); then
    printf 'Usage: bash sdk/verify.sh [OUTPUT_DIRECTORY]\n' >&2
    exit 2
fi

sdk=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$sdk/.." && pwd)
target=$(realpath -m -- "${1:-$repo/target/sdk-verify}")
mkdir -p -- "$target"
run=$(mktemp -d -- "$target/verified.XXXXXXXX")
trap 'if (( $? != 0 )); then printf "SDK verification failed. See %s\n" "$run" >&2; fi' EXIT
cd -- "$repo"

cli_manifest="$sdk/rust-cli/Cargo.toml"
stage=$(bash "$sdk/rust-cli/stage.sh" "$target/cli-cargo" 2>"$run/cli-build.log") || {
    cat -- "$run/cli-build.log" >&2
    exit 1
}
mv -- "$stage" "$run/cli"
cargo run --locked --offline --manifest-path "$cli_manifest" --target-dir "$target/cli-cargo" \
    --example verify-stage -- "$run/cli" --archive >"$run/hello-bnix.bnpkg" 2>"$run/archive.log"

# Adapt the entry path in a private stage with the same payload bytes.
cp -R -- "$run/cli" "$run/renamed-cli"
mv -- "$run/renamed-cli/bin/hello-bnix" "$run/renamed-cli/bin/renamed-bnix"
sed -i 's|bin/hello-bnix|bin/renamed-bnix|g' "$run/renamed-cli/manifest.tsv"
cargo run --locked --offline --manifest-path "$cli_manifest" --target-dir "$target/cli-cargo" \
    --example verify-stage -- "$run/renamed-cli" >"$run/renamed-stage.log" 2>&1

# Alter one byte of a private copy. The size and original manifest stay intact.
cp -R -- "$run/cli" "$run/tampered-cli"
printf '\000' | dd of="$run/tampered-cli/bin/hello-bnix" bs=1 count=1 conv=notrunc status=none
if cargo run --locked --offline --manifest-path "$cli_manifest" --target-dir "$target/cli-cargo" \
    --example verify-stage -- "$run/tampered-cli" >"$run/tamper.log" 2>&1; then
    printf 'The CLI verifier accepted the tampered payload. See %s\n' "$run/tamper.log" >&2
    exit 1
fi
if ! grep -Fq 'manifest and payload SHA-256 digests differ' "$run/tamper.log"; then
    cat -- "$run/tamper.log" >&2
    exit 1
fi

# Matching package metadata still leaves the native loader contract to check.
cp -R -- "$run/tampered-cli" "$run/malformed-cli"
original_digest=$(sha256sum < "$run/cli/bin/hello-bnix")
malformed_digest=$(sha256sum < "$run/malformed-cli/bin/hello-bnix")
sed -i "s/${original_digest%% *}$/${malformed_digest%% *}/" "$run/malformed-cli/manifest.tsv"
if cargo run --locked --offline --manifest-path "$cli_manifest" --target-dir "$target/cli-cargo" \
    --example verify-stage -- "$run/malformed-cli" >"$run/malformed-elf.log" 2>&1; then
    printf 'The CLI verifier accepted the malformed ELF. See %s\n' "$run/malformed-elf.log" >&2
    exit 1
fi
if ! grep -Fq 'ELF: Header' "$run/malformed-elf.log"; then
    cat -- "$run/malformed-elf.log" >&2
    exit 1
fi

cp -R -- "$run/cli" "$run/extra-cli"
printf 'unlisted file\n' >"$run/extra-cli/bin/unlisted"
if cargo run --locked --offline --manifest-path "$cli_manifest" --target-dir "$target/cli-cargo" \
    --example verify-stage -- "$run/extra-cli" >"$run/extra-entry.log" 2>&1; then
    printf 'The CLI verifier accepted an unlisted entry. See %s\n' "$run/extra-entry.log" >&2
    exit 1
fi
if ! grep -Fq 'unexpected entry in SDK staging directory' "$run/extra-entry.log"; then
    cat -- "$run/extra-entry.log" >&2
    exit 1
fi

ui_manifest="$sdk/ui-components/Cargo.toml"
ui_target="$target/ui-cargo"
{
    cargo test --locked --offline --manifest-path "$ui_manifest" --target-dir "$ui_target"
    for mode in light dark high-contrast; do
        image="$run/$mode.ppm"
        cargo run --locked --offline --manifest-path "$ui_manifest" --target-dir "$ui_target" -- "$mode" "$image"
        # Check the actual output file separately from the renderer's pixel test.
        header=$'P6\n392 128\n255\n'
        printf '%s' "$header" | cmp -n "${#header}" - "$image"
        bytes=$(stat -c '%s' -- "$image")
        if (( bytes != ${#header} + 392 * 128 * 3 )); then
            printf 'Unexpected PPM byte count for %s\n' "$mode" >&2
            exit 1
        fi
    done
} >"$run/ui-build.log" 2>&1

ui_elf=$(bash "$sdk/ui-components/build-native.sh" "$ui_target" 2>"$run/ui-native-build.log") || {
    cat -- "$run/ui-native-build.log" >&2
    exit 1
}
cp -- "$ui_elf" "$run/bnix-sdk-ui-native"

(
    cd -- "$run"
    sha256sum cli/bin/hello-bnix cli/manifest.tsv hello-bnix.bnpkg \
        light.ppm dark.ppm high-contrast.ppm bnix-sdk-ui-native > SHA256SUMS
    {
        printf 'B-nix OS SDK verification\n\n'
        rustc --version
        grep -F 'Validated org.bnix.sdk.hello at ELF entry ' cli-build.log
        printf 'The stage verifier also accepted the validated executable at a renamed manifest entry.\n'
        printf 'Tamper check passed. The existing verifier rejected a same-size payload with an altered byte.\n'
        printf 'ELF header check rejected the malformed executable after package digest verification.\n'
        printf 'Stage inventory rejected an unlisted payload file.\n'
        printf 'The provisional package archive round-tripped the original manifest and validated ELF.\n'
        printf 'Shared-renderer PPM files passed the header and size checks at 392 x 128 for all three themes.\n'
        printf 'Toolkit reference-pixel regression passed.\n'
        printf 'The locked freestanding UI build is included as bnix-sdk-ui-native.\n'
        printf 'Scope: SDK build, local package and CLI ELF validation, and host rendering. Guest execution is a separate check.\n'
        printf '\nVerified artifact digests\n'
        cat SHA256SUMS
        printf '\nGenerated M7 manifest\n'
        cat cli/manifest.tsv
    } > report.txt
)
printf '%s\n' "$run/report.txt"
