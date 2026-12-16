#!/usr/bin/env bash
# Compare the standard B-nix release image artifacts from two source trees.
set -euo pipefail
export LC_ALL=C

if (( $# != 2 )); then
    printf 'Usage: bash %s FIRST_BUILD_ROOT SECOND_BUILD_ROOT\n' "${0##*/}" >&2
    exit 2
fi

artifacts=(
    target/bnix/normal/bnix.iso
    target/bnix/normal/initramfs.bnix
    target/bnix/normal/cargo/x86_64-unknown-none/release/bnix-kernel
)

manifest=$(cd -- "$1" && sha256sum -- "${artifacts[@]}")
(cd -- "$2" && sha256sum --strict --check <<< "$manifest") >&2
printf '%s\n' "$manifest"
