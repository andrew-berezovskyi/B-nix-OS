#!/usr/bin/env bash
# Boot the normal image contents from a disposable GPT/FAT32 disk, without an ISO.
set -euo pipefail

if (( $# != 3 )); then
    echo 'usage: bash tools/qa/uefi-disk-boot.sh XTASK NORMAL_BOOT_TREE NEW_EVIDENCE_DIR' >&2
    exit 2
fi

xtask=$(realpath -e -- "$1")
boot_tree=$(realpath -e -- "$2")
output=$3
tool_dir=$(dirname -- "${BASH_SOURCE[0]}")

mkdir -- "$output"
scratch=$(mktemp -d)
trap 'rm -f -- "$scratch/boot.raw"; rmdir -- "$scratch"' EXIT
disk="$scratch/boot.raw"

bash "$tool_dir/../installer/prepare-boot-fixture.sh" "$xtask" "$boot_tree" "$disk" \
    > "$output/prepare.log" 2>&1
sha256sum -- "$disk" > "$output/image.sha256"
"$xtask" uefi-disk-smoke "$disk" "$output/guests"
sha256sum --check --strict "$output/image.sha256" | tee "$output/read-only.log"
