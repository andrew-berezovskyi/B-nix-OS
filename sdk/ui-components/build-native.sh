#!/usr/bin/env bash
# Build the freestanding Silver Birch sample with stable source diagnostics.
set -euo pipefail

if (( $# > 1 )); then
    printf 'Usage: bash sdk/ui-components/build-native.sh [CARGO_TARGET_DIRECTORY]\n' >&2
    exit 2
fi

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd -P)
target=$(realpath -m -- "${1:-$repo/target/sdk-ui-cargo}")
flags=$(printf '%s\037%s\037%s' '-C' 'relocation-model=static' "--remap-path-prefix=$repo=/bnix")
cd -- "$repo"
CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    RUSTC_WRAPPER="$repo/sdk/ui-components/native-rustc-wrapper.sh" RUSTC_WORKSPACE_WRAPPER= \
    CARGO_ENCODED_RUSTFLAGS="$flags" cargo build --locked --offline --release \
    --target x86_64-unknown-none --manifest-path sdk/ui-components/Cargo.toml \
    --features native --bin bnix-sdk-ui-native --target-dir "$target"
printf '%s/x86_64-unknown-none/release/bnix-sdk-ui-native\n' "$target"
