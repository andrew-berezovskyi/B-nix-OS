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
files=(EFI/BOOT/BOOTX64.EFI boot/limine/limine.conf boot/bnix-kernel boot/initramfs.bnix)
[[ -f "$xtask" && -x "$xtask" ]]
for file in "${files[@]}"; do
    [[ -f "$boot_tree/$file" && -r "$boot_tree/$file" ]]
done

mkdir -- "$output"
scratch=$(mktemp -d)
trap 'rm -f -- "$scratch/boot.raw" "$scratch/esp.raw"; rmdir -- "$scratch"' EXIT
disk="$scratch/boot.raw"
esp="$scratch/esp.raw"
esp_start=2048
sector_size=512

{
    "$xtask" installer-gpt-fixture "$disk" boot
    # The guided boot fixture's ESP starts at LBA 2048 and is 64 MiB.
    truncate -s 64M -- "$esp"
    mformat -i "$esp" -t 64 -h 32 -n 64 -F ::
    mmd -i "$esp" ::/EFI ::/EFI/BOOT ::/boot ::/boot/limine
    for file in "${files[@]}"; do
        mcopy -i "$esp" "$boot_tree/$file" "::/$file"
    done
    [[ -f "$disk" && ! -L "$disk" && -f "$esp" && ! -L "$esp" ]]
    dd if="$esp" of="$disk" bs="$sector_size" seek="$esp_start" conv=notrunc,sparse
    embedded="$disk@@$((esp_start * sector_size))"
    for file in "${files[@]}"; do
        mtype -i "$embedded" "::/$file" | cmp -- "$boot_tree/$file" -
        printf 'Verified ESP bytes for %s\n' "$file"
    done
} > "$output/prepare.log" 2>&1

sha256sum -- "$disk" > "$output/image.sha256"
"$xtask" uefi-disk-smoke "$disk" "$output/guests"
sha256sum --check --strict "$output/image.sha256" | tee "$output/read-only.log"
