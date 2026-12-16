#!/usr/bin/env bash
set -euo pipefail

if (( $# != 2 )); then
    printf 'Usage: bash %s VIRTIO_SOURCE_ROOT GUI_SOURCE_ROOT\n' "${0##*/}" >&2
    exit 2
fi

tests=$(cd -- "$(dirname -- "$0")" && pwd)/portable-boundaries.rs
build=$(mktemp -d)
trap 'rm -rf -- "$build"' EXIT

rustc --edition 2024 --crate-type rlib --crate-name bnix_virtio_block -D warnings \
    "$1/crates/bnix-virtio-block/src/lib.rs" --out-dir "$build"
rustc --edition 2024 --crate-type rlib --crate-name bnix_gui_protocol -D warnings \
    "$2/crates/bnix-gui-protocol/src/lib.rs" --out-dir "$build"
rustc --edition 2024 --test -D warnings "$tests" \
    --extern bnix_virtio_block="$build/libbnix_virtio_block.rlib" \
    --extern bnix_gui_protocol="$build/libbnix_gui_protocol.rlib" -o "$build/tests"
"$build/tests"
