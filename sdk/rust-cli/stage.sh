#!/usr/bin/env bash
set -euo pipefail

if (( $# > 1 )); then
    printf 'Usage: bash sdk/rust-cli/stage.sh [TARGET_DIRECTORY]\n' >&2
    exit 2
fi

sdk=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$sdk/../.." && pwd)
target=$(realpath -m -- "${1:-$repo/target/sdk-rust-cli}")
cd -- "$repo"
manifest="$sdk/Cargo.toml"
cargo build --locked --offline --manifest-path "$manifest" --release \
    --target x86_64-unknown-none --target-dir "$target" --bin hello-bnix

stage=$(mktemp -d -- "$target/staged.XXXXXXXX")
mkdir -- "$stage/bin"
entry=bin/hello-bnix
install -m 755 -- "$target/x86_64-unknown-none/release/hello-bnix" "$stage/$entry"
bytes=$(stat -c '%s' -- "$stage/$entry")
digest=$(sha256sum < "$stage/$entry")
cat -- "$sdk/package-header.tsv" > "$stage/manifest.tsv"
printf 'file\t%s\texec\t%s\t%s\n' "$entry" "$bytes" "${digest%% *}" >> "$stage/manifest.tsv"

cargo run --locked --offline --manifest-path "$manifest" --target-dir "$target" \
    --example verify-stage -- "$stage"
printf '%s\n' "$stage"
