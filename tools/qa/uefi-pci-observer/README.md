# UEFI PCI resource observer

This standalone EFI application reads the firmware resource descriptions for the explicitly selected modern VirtIO block function at segment 0, bus 1, device 0, function 0. It accepts only QEMU TCG, the Q35 host bridge and the dedicated root port at 00:06.0. It queries `EFI_PCI_IO_PROTOCOL.GetBarAttributes` only on the selected function. Before reporting memory BARs, it validates the reported size, cross-checks the BAR slot, width and base against the selected PCI config header, and compares the unchanged header and route after observation. It returns to firmware while Boot Services remain available.

The output records firmware observations. BAR extents and a stable PCI configuration header alone cannot establish exclusive ownership or DMA quiescence. OVMF left Command at `0007` on the synthetic cold device. The observer reports a binding refusal. A future trusted handoff must establish a quiescent and exclusively owned endpoint, capture all resource descriptors and CPU address translation, preserve that ownership through `ExitBootServices`, and permit live revalidation before any kernel mapping. The normal Limine path does not invoke this application. [UEFI PCI I/O protocol](https://uefi.org/specs/UEFI/2.11/14_Protocols_PCI_Bus_Support.html) · [UEFI Boot Services lifetime](https://uefi.org/specs/UEFI/2.11/04_EFI_System_Table.html)

The selected endpoint's UEFI ownership is sampled before and after the BAR queries with `OpenProtocolInformation`. The application keeps bounded copies of the agent, controller, attributes and open count entries for PCI I/O, edk2 VirtIO Device and Block I/O, and frees each returned pool. The cold fixture has one same-controller `BY_DRIVER` open on each interface. A future release experiment must resolve every consumer, starting with the Block I/O consumer, before proving acknowledged reset and retiring DMA. The upstream edk2 VirtIO block stop path issues reset and proceeds to release its queue without separately waiting for acknowledgement. [UEFI Boot Services](https://uefi.org/specs/UEFI/2.11/07_Services_Boot_Services.html#efi-boot-services-openprotocolinformation) · [edk2 VirtIO block stop](https://github.com/tianocore/edk2/blob/master/OvmfPkg/VirtioBlkDxe/VirtioBlk.c)

## Reproduce with pinned Rust and OVMF

Run from the repository root on Linux or WSL2 with Rust 1.88.0, `curl`, `xz`, `mtools`, `xorriso`, Python 3, `qemu-system-x86_64` and the distribution's 4 MiB OVMF firmware files. `replay.py` launches both the cold fixture and an absent-target control. It checks QMP resources, the PCI trace and the complete disposable read-only image.

```sh
set -eu
observer=tools/qa/uefi-pci-observer
evidence="$(pwd)/target/bnix/platform/p442"
mkdir -p "$evidence"
sdk="$(mktemp -d /tmp/bnix-observer-sdk.XXXXXX)"
component=rust-std-1.88.0-x86_64-unknown-uefi
manifest=https://static.rust-lang.org/dist/2025-06-26

curl -fsSL "$manifest/$component.tar.xz" -o "$sdk/$component.tar.xz"
printf '%s  %s\n' \
  f0f834382a5a3cea194a562428d518a2e52ac689bbc58cfa668f747ffb7f7520 \
  "$sdk/$component.tar.xz" | sha256sum -c -
tar -xJf "$sdk/$component.tar.xz" -C "$sdk"
mkdir -p "$sdk/sysroot/lib/rustlib"
host_sysroot="$(rustc +1.88.0 --print sysroot)"
ln -s "$host_sysroot/lib/rustlib/x86_64-unknown-linux-gnu" \
  "$sdk/sysroot/lib/rustlib/x86_64-unknown-linux-gnu"
ln -s "$sdk/$component/rust-std-x86_64-unknown-uefi/lib/rustlib/x86_64-unknown-uefi" \
  "$sdk/sysroot/lib/rustlib/x86_64-unknown-uefi"

rustfmt +1.88.0 --edition 2024 --check "$observer/main.rs"
rustc +1.88.0 --edition 2024 --test -D warnings "$observer/descriptor.rs" \
  -o "$evidence/p442-host-tests"
"$evidence/p442-host-tests"
rustc +1.88.0 --edition 2024 --target x86_64-unknown-uefi \
  --sysroot "$sdk/sysroot" -D warnings -C opt-level=s -C panic=abort \
  "$observer/main.rs" -o "$evidence/p442-observer.efi"

rustup run 1.88.0 clippy-driver --edition 2024 --target x86_64-unknown-uefi \
  --sysroot "$sdk/sysroot" -D warnings -C panic=abort --emit=metadata \
  "$observer/main.rs" -o "$evidence/p443-observer.rmeta"

media="$(mktemp -d /tmp/bnix-observer-media.XXXXXX)"
truncate -s 16M "$media/efi.img"
mformat -i "$media/efi.img" ::
mmd -i "$media/efi.img" ::/EFI ::/EFI/BOOT
mcopy -i "$media/efi.img" "$evidence/p442-observer.efi" ::/EFI/BOOT/BOOTX64.EFI
mkdir -p "$media/EFI/BOOT"
cp "$evidence/p442-observer.efi" "$media/EFI/BOOT/BOOTX64.EFI"
xorriso -as mkisofs -R -J -e efi.img -no-emul-boot \
  -o "$evidence/p442-observer.iso" "$media"
python3 "$observer/replay.py" "$evidence"
```

The Rust component is extracted into a scratch sysroot. The replay creates private OVMF variable images and a synthetic 2 MiB regular file, then stops each virtual machine through QMP after the observer reports its verdict. The application never calls `ExitBootServices` or changes endpoint registers. [Rust UEFI target support](https://doc.rust-lang.org/rustc/platform-support/unknown-uefi.html)
