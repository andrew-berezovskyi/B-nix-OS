#!/usr/bin/env bash
# Prepare a new disposable GPT/FAT32 regular file from the normal boot tree.
set -euo pipefail
umask 077
unset CDPATH

if (( $# != 3 )); then
    echo 'usage: bash tools/installer/prepare-boot-fixture.sh XTASK NORMAL_BOOT_TREE NEW_RAW' >&2
    exit 2
fi

xtask=$(realpath -e -- "$1")
boot_tree=$(realpath -e -- "$2")
files=(EFI/BOOT/BOOTX64.EFI boot/limine/limine.conf boot/bnix-kernel boot/initramfs.bnix)
[[ -f "$xtask" && -x "$xtask" ]]
for file in "${files[@]}"; do
    if [[ ! -f "$boot_tree/$file" || ! -r "$boot_tree/$file" ]]; then
        printf 'Missing or unreadable boot file: %s\n' "$file" >&2
        exit 1
    fi
done

parent=.
name=${3##*/}
if [[ $3 == */* ]]; then
    parent=${3%/*}
    parent=${parent:-/}
fi
if [[ -z "$name" || "$name" == . || "$name" == .. ]]; then
    echo 'Boot fixture output requires a regular file name' >&2
    exit 2
fi

# Keep the working directory anchored while staging and publishing its child.
cd -- "$parent"
output="./$name"
if [[ -e "$output" || -L "$output" ]]; then
    echo 'Boot fixture output already exists' >&2
    exit 1
fi
scratch=$(mktemp -d -- .bnix-boot.XXXXXXXX)
trap 'rm -f -- "$scratch/boot.raw" "$scratch/esp.raw"; rmdir -- "$scratch"' EXIT

verify_regular_size() {
    if [[ ! -f "$1" || -L "$1" ]] || [[ $(stat -c '%s' -- "$1") != "$2" ]]; then
        printf 'Unexpected boot fixture type or size: %s\n' "$1" >&2
        exit 1
    fi
}

(
    cd -- "$scratch"
    esp_start=2048
    sector_size=512
    disk_size=$((128 * 1024 * 1024))
    esp_size=$((64 * 1024 * 1024))

    "$xtask" installer-gpt-fixture boot.raw boot
    verify_regular_size boot.raw "$disk_size"
    # Use simple relative image names so mtools never interprets the caller's
    # directory name as image-offset syntax.
    truncate -s "$esp_size" -- esp.raw
    mformat -i esp.raw -t 64 -h 32 -n 64 -F ::
    mmd -i esp.raw ::/EFI ::/EFI/BOOT ::/boot ::/boot/limine
    for file in "${files[@]}"; do
        mcopy -i esp.raw "$boot_tree/$file" "::/$file"
    done
    verify_regular_size esp.raw "$esp_size"
    verify_regular_size boot.raw "$disk_size"
    dd if=esp.raw of=boot.raw bs="$sector_size" seek="$esp_start" conv=notrunc,sparse
    verify_regular_size boot.raw "$disk_size"
    embedded="boot.raw@@$((esp_start * sector_size))"
    for file in "${files[@]}"; do
        mtype -i "$embedded" "::/$file" | cmp -- "$boot_tree/$file" -
        printf 'Verified ESP bytes for %s\n' "$file"
    done
)

# Refuse a competing publication even if it arrived after the early check.
ln -T -- "$scratch/boot.raw" "$output"
