#!/usr/bin/env bash
set -euo pipefail

verifier=$(cd -- "$(dirname -- "$0")" && pwd)/compare-images.sh
fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
left="$fixture/first tree"
right="$fixture/second tree"
release=target/bnix/normal
kernel=cargo/x86_64-unknown-none/release/bnix-kernel
mkdir -p -- "$left/$release/${kernel%/*}"
printf 'image\n' > "$left/$release/bnix.iso"
printf 'archive\n' > "$left/$release/initramfs.bnix"
printf 'kernel\n' > "$left/$release/$kernel"
cp -a -- "$left" "$right"

bash "$verifier" "$left" "$right" > "$fixture/manifest"
[[ $(wc -l < "$fixture/manifest") -eq 3 ]]
(cd -- "$right" && sha256sum --strict --check "$fixture/manifest")

printf 'changed image\n' > "$right/$release/bnix.iso"
if bash "$verifier" "$left" "$right" > "$fixture/failure" 2>&1; then
    printf 'A modified artifact was accepted\n' >&2
    exit 1
fi
grep -q '^target/bnix/normal/bnix.iso: FAILED$' "$fixture/failure"
rm -- "$left/$release/initramfs.bnix"
if bash "$verifier" "$left" "$right" > "$fixture/failure" 2>&1; then
    printf 'A missing artifact was accepted\n' >&2
    exit 1
fi

if bash "$verifier" "$left" > "$fixture/failure" 2>&1; then
    printf 'Invalid invocation was accepted\n' >&2
    exit 1
else
    [[ $? -eq 2 ]]
fi

printf 'PASS: matching, changed, missing and invalid invocation cases\n'
