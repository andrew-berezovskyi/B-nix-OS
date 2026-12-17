#!/usr/bin/env bash
set -euo pipefail
# Cargo's generated metadata for path dependencies depends on the checkout.
# Fix the disambiguators of the six first-party SDK target crates only.
# Cargo still owns output filenames, dependency selection, and cache keys.
compiler=$1
shift
crate=
target=
previous=
for argument in "$@"; do
    if [[ $previous == --crate-name ]]; then crate=$argument; fi
    if [[ $previous == --target ]]; then target=$argument; fi
    previous=$argument
done
if [[ $target != x86_64-unknown-none ]]; then
    exec "$compiler" "$@"
fi
case "$crate" in
    bnix_abi|bnix_render|bnix_runtime|bnix_ui_theme|bnix_sdk_ui_components|bnix_sdk_ui_native) ;;
    *) exec "$compiler" "$@" ;;
esac
forward=()
metadata_seen=false
while (( $# > 0 )); do
    if [[ $1 == -C && ${2:-} == metadata=* ]]; then
        forward+=(-C "metadata=bnix-sdk-ui-v1-$crate")
        metadata_seen=true
        shift 2
    else
        forward+=("$1")
        shift
    fi
done
if [[ $metadata_seen == false ]]; then
    printf 'Expected Cargo crate metadata for %s\n' "$crate" >&2
    exit 1
fi
exec "$compiler" "${forward[@]}"
