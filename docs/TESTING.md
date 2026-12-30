# Build and test

For [retirement and split directories](checkpoints/2026-12-29.md#slot-retirement-and-split-root), bind the exact export directory and the manifest digest before checking individual logs. Run the service matrix below plus storage-combined-guard, storage-native-nested-rename-service, storage-nested-fixed-range-service, storage-nested-large-fixed-range-service, storage-native-nested-dir-service and storage-nested-create-service serially. Keep the split_root_nested host cases separate from the guest single-page write profiles.

For [service ownership](checkpoints/2026-12-29.md#reducer-and-service-ownership), retain the host checks for stale PIDs and partial tables. Run production, apic-refusal, supervision, native-sleep-cancel, spawn, spawn-args, vfs, lifecycle, wait, ipc and storage-lifecycle on a fresh export. Compare actual heap requests with the existing 16 KiB class. Check the terminal serial after the guest stops. A cancellation panic must match its explicit negative profile and have one owner report. Keep ordinary success, expected cancellation and isolated VM exits separate.

Count guest executions separately from whole-image and digest verdicts. For generation six, watchdog_eoi_observed=1 proves a validated fallback interrupt and EOI, never a repeat wake. Zero is a snapshot and cannot exclude later delivery. See the [combined checks](checkpoints/2026-12-29.md#completion-delivery-and-barriers).

For the [repeat wake regression](checkpoints/2026-12-29.md#repeat-wake-handoff), run `bash tools/qa/host-checks.sh` then `cargo xtask test --suite production` on the exact export. Preserve serial, QEMU log and ISO digest per failure. Distinguish a missed offer, failed preparation, READY expiry and unconfirmed delivery after a send claim. A timeout waiting for a phase is inconclusive about the receiver's timer. Follow with `cargo xtask test --suite apic-refusal` and the scheduler suites. Never substitute isolated AP context tests for normal boots.

## CPU population at ordinary scheduler registration

The expected population comes from the joined boot TLB cohort, including the BSP. The descriptor registry supplies the observed set. A retired row without a seal, stale root or different bootstrap identity cannot attest the cohort. Run the AP control harness in `bash tools/qa/host-checks.sh` and the exact binary with `cargo xtask test --suite production` and `cargo xtask test --suite apic-refusal`. Check the single registered user owner and the exact parked mask on qemu64 and max for each topology. An unavailable timer leaves all secondary queues absent even after the boot barrier. Treat this snapshot as boot evidence only. A future receiver must establish its own live epoch and retirement protocol.

## Host timing for native restart writers

With `BNIX_STORAGE_QEMU_TRACE=1`, only the eight single-step native restart writers per CPU request QEMU log timestamps. Analysis reads the same open trace twice and checks its raw SHA-256. An unambiguous status-only window may report host wall-clock microseconds between queue notification, pool submission, logged callback, device completion and used-ring trace. If the exact UART deadline is present, a positive callback-minus-UART sample means the callback was logged later. The pool interval includes scheduling, backend and dispatch time. It cannot measure fsync alone. Host time can jump and cannot be subtracted from the guest TSC. Mixed prefixes, backward selected samples, a busy pool or missing timestamps prevent attribution. Keep the original test verdict regardless of analysis.

## Checkpoint READ faults around publication

After `BNIX_STORAGE_QEMU_TRACE=1 cargo xtask test --suite storage-native-service`, keep the initial regular image and the native-multi commit ISO. Use a fresh private Linux directory with a short socket path for each pair.

```sh
scratch=$(mktemp -d)
d=target/bnix/storage-native-multi
python3 -B tools/qa/native_checkpoint_reads.py "$d"
python3 -B tools/qa/native_precommit_failure.py --iso "$d/commit/bnix.iso" --initial-dir "$d" --run-dir "$scratch/before"
python3 -B tools/qa/native_precommit_failure.py --postcommit --iso "$d/commit/bnix.iso" --initial-dir "$d" --run-dir "$scratch/after"
```

The first mode fails the slot-zero read following RootFlush. Require exactly one `BNIX_STORAGE_NATIVE_READBACK_FAILURE` with `phase=precommit`, `error=Request(Io)` and completed writes/flushes/commits of 5/1/0. The post-publication read fault requires `phase=checkpoint`, the same transport cause and 6/1/0. Require the diagnostic before the shell result, retirement and release. A FLUSH failure, a duplicate receipt or any receipt on a healthy reopen invalidates the case. The second requires the full publication prefix, including the new slot and a second successful fsync and FLUSH reply, before rejecting its first slot-zero read. Both must fail the guest write, refuse stale descriptor access and retire resources before the expected recovery-required panic. Check the QEMU and NBD sequences, refusal of post-stop drains, the complete disk hash and the next guest. Expect generation 12 and the original report before publication, generation 13 and the patched report after publication. A readback failure cannot roll back a durable checkpoint. Keep both directories in the evidence archive.

## Second publication and restart evidence

On Linux in a fresh export run these suites serially with the pinned toolchain.

```sh
export BNIX_STORAGE_QEMU_TRACE=1
cargo xtask test --suite storage-second-recovery
cargo xtask test --suite storage-seventh-recovery
cargo xtask test --suite storage-native-restarts
```

The second-step check creates four fresh disposable regular files. For each of qemu64 and max, mount the staged and published images read-only. The first has only sectors 66–69 staged and opens generation 13 with the empty work file and 600-byte report. The second also publishes at sector 65, opening generation 14 with HELLO and the retained report. Verify the root, previous generation, full disk digest before and after each boot, descriptor retirement, device teardown and final boot verdict. Count four boots, not eight PASS lines. Compare [the preserved incident](checkpoints/2026-12-30.md#restart-incident-at-the-second-commit). This is a recovery test on known bytes, not fault injection.

For a failed native restart writer keep its matching `.failed.raw` next to the serial, result and trace. The runner refuses an existing failure image at that prefix. Use a fresh directory rather than deleting evidence. A copy error must leave the original test failure visible. Run the following only for the matching step, phase and CPU with all files available.

```sh
p=target/bnix/storage-native-restarts/native-restart-2-commit-max
python3 -B tools/qa/stream_trace.py --fixture native-restart --step 2 --phase commit \
  --serial "$p.serial.log" --result "$p.result.txt" --trace "$p.qemu.trace.log" --raw "$p.failed.raw"
```

## Seventh publication and missing acknowledgments

Run `cargo xtask test --suite storage-seventh-recovery` on Linux. Four fresh 2 MiB regular images are attached read-only under qemu64 and max. Before publication only absolute sectors 88 through 90 differ from generation 18. After publication sector 64 changes as well. Require the pinned whole-image hashes before and after each boot, the exact generation pair and root, descriptor teardown, the 600-byte report and the ordinary shell verdict. The published image is byte-identical to the failed native-multi-max archive 18142182213. This checks recovery from both complete records. It neither injects a lost completion nor tests a torn record.

For a new failure retain the original result and run the offline analyzer on the matching writer only:

```sh
p=target/bnix/storage-native-multi/native-multi-max
python3 -B tools/qa/stream_trace.py --fixture native-multi --serial "$p.serial.log" \
  --result "$p.result.txt" --trace "$p.qemu.trace.log"
```

Use `--raw` only with an explicitly identified regular fixture. The job does not guess the disk by modification time. Set `BNIX_STORAGE_QEMU_TRACE=1` before running `storage-native-service` or `storage-rename-service` to include UART and queue events in writer traces. The parser checks the operation, outstanding barrier and counters. Its success reports analysis only. Never convert a missing guest completion to success from later queue activity.

The offline report's `post_timeout` field compares a single adjacent guest sample to the fixed terminal verdict. Missing older samples remain absent. Reject duplicate, out-of-order or malformed samples and impossible counter jumps. An advance by one, including 65535 to zero, only describes the later observation. The QEMU queue trace is not a guest index readback.

## Binding a pre-scanned volume

Run `cargo test --locked -p bnix-rootfs mounted_admission_binds` with and without `--features alloc`. A fresh open by volume alone accepts either valid slot layout. When the kernel already validated both trees, `mount_snapshot` must additionally match the selected slot, full selected checkpoint and full retained checkpoint before rescanning. The swapped-slot, new peer and new selected generation cases must stop after recovery without touching the output root. The ordinary read-only device must still be held exclusively. This check cannot authenticate media or replace the second recovery after inventory.

For writable owners run `cargo test --locked -p bnix-rootfs pre_scanned_writable`. Exercise the explicit and planner-loan paths with the exact pair, swapped records, either changed checksum, and an independent wrong volume. Check both bank addresses and loan return, no write or flush events, unchanged media, and no process or descriptor on admission. Run the ordinary read and write profiles including scoped create, unlink, rename, range and rmdir, native ownership, nested storage and both fixed-range sizes. A scoped single publication must retain the exact old selected checkpoint. A refusal without publication must preserve the entire pair. Keep teardown and paired fresh boots mandatory.

For native guarded writes the driver also re-reads both physical slots and roots **after** the root barrier and candidate scan, immediately before checkpoint reservation. Run the existing inventory shape host gates with and without the heap feature, then storage-native-service, storage-native-full-service, storage-native-restarts and nested service variants. The two precommit tests distinguish a changed valid record, lost peer, reordered pair and actual failed transfer. The latter must stop further physical reads. The guard and volume must be poisoned on rejection, with no checkpoint submission. This adds four physical reads per successful guarded commit and leaves write counts, barriers, order and deadlines unchanged.

The [post-barrier EIO gate](checkpoints/2026-12-30.md#recovery-after-post-barrier-read-failure) requires an uninterrupted shared export across each guest and its QEMU shutdown. Do not pass a host block device. The second guest uses a new private export initialized only from the proven durable bytes. Keep the successful root fsync distinct from two rejected backend drains after host stop. Compare each NBD operation with the QEMU trace. The initial LBA 0 format probe and the terminal drains have no guest completion.

## Combined read-only volume

Run `cargo xtask test --suite storage-combined-service` on Linux with pinned dependencies. The runner creates new regular files and checks their complete SHA-256 before and after each guest. Never pass a host device. The private shell uses the ordinary scheduler and descriptor path with an explicit Q35 read-only profile. For both qemu64 and max require:

- Reject a mismatched GPT identity and a writable attachment without serving the volume.
- Reject a correctly re-encoded alternate name on the retained generation 9 leaf (partition LBA 54), even though generation 10 references leaf 1110. Require the specific combined-wire refusal with full teardown, two valid checkpoint/root bindings and no media changes. This exact fixture policy does not authenticate arbitrary volumes.
- On the 9/8 pair, independently damage a retained source byte hidden under the edit (partition sector 102767, byte 510) and an active replacement byte (1106, byte 2). Both roots and checkpoint CRCs remain valid. Refuse the former with combined-report-source and the latter with combined-wire before serving userspace. For 10/9, check the replacement pages without relying on the two old sectors no longer referenced by either generation.
- Admit only generation pairs 8/7, 9/8 and 10/9 under the tag 0x43 policy. Check both roots and the exact metadata layout. Read and verify the full 32 MiB file in 131072 calls with eight ordered progress records, EOF, owner retirement and device release.
- Boot the stock image separately and reject all private commands. Do not count the shell probe as an ordinary stock mount.

Inspect `target/bnix/storage-combined-service/` and the corresponding `target/bnix/normal/stock-storage-probe-refusal-combined-ro-*` logs. Host-generated later generations test reads only. Native publication, interruption and recovery on this large layout require separate evidence.

### Durability export regression

Run `python3 -m unittest discover -s tools/qa -p test_durability_nbd.py` before the range matrix. Use a new short Linux path for each run. Keep both initial fixtures, the per-cut images and the timing sidecars.

```bash
set -euo pipefail
scratch=$(mktemp -d)
python3 tools/qa/virtio_write_at_crash.py --prepare-dir "$scratch/media"
python3 tools/qa/virtio_write_at_crash.py --fixture-dir "$scratch/media" --run-dir "$scratch/matrix" --timing | tee "$scratch/result.log"
```

The export syncs a full regular-file copy before negotiation. Only accepted writes contribute dirty byte ranges. Adjacent and overlapping ranges share a write from the final staged bytes. Every writable FLUSH still calls fsync before the acknowledgment, even if the epoch is empty. Check all 34 interruption/restart pairs and full-media comparisons. An early timeout before the requested cut remains a failure. See the [range barrier incident](checkpoints/2026-12-29.md#range-barrier-incident).

### Combined publication preflight

Run `cargo xtask test --suite storage-combined-guard` separately. Its private kernel selects `storage-read-guard` with `BNIX_STORAGE_SERVICE_PROFILE=q35-rootfs-combined-readonly-v1`. Keep the original service suite mandatory. The guard has no write authority. On each CPU model require the following eight disposable media cases under `target/bnix/storage-combined-guard/`.

- Generation 8 must admit the exact 8/7 pair. Between device claim and init, require exactly one PREFLIGHT_RO, GUARD_RO and MOUNT_RO receipt in that order. The owner reservation adds 8192 bytes and one allocation. While mounted, four protection maps (65536 bytes) and both preview buffers (20480 bytes) must coexist with that reservation. The aggregate increase is 94208 bytes and seven allocations relative to the pre-owner sample. After releasing the six temporary allocations, the remaining counters must equal the GUARD_RO baseline. Refuse the next 1026-claim requirement with the current 1023-claim banks. Require a complete 32 MiB user read, EOF and owner retirement.
- Refuse a wrong tag, writable attachment, summary-equivalent leaf substitution at absolute sector 118, and generations 9 and 10. Require no guard success on these paths. The regular reader still accepts the two later intact generations.
- Refuse MaskedLeft and MaskedRight independently. Validate both original sectors before projecting RANGE. A damaged byte must still fail when the prospective edit would overwrite it.
- Match the entire image to the pinned SHA-256 before and after every boot. A heap sample is neither a high-water mark nor proof that a future writer can keep all its buffers resident.

## Streaming failure evidence

For the smaller direct unlink fixture use `python3 -B tools/qa/stream_trace.py --unlink-dir target/bnix/virtio-unlink`. In a failed create job, inspect `unlink.analysis.json` alongside the original runner result. This report does not change the verdict. Unavailable events remain unknown. A single raw image can only describe the last attempted phase. Multiple disk directories are ambiguous. Do not infer backend timing from guest ticks.

Use `BNIX_STORAGE_QEMU_TRACE=1 cargo xtask test --suite virtio-streaming-write` on a Linux filesystem. The streaming CI job preserves each phase's event selection, QEMU trace, serial output and the disposable raw disk under `target/bnix/virtio-streaming-write/`. A separate always-run step hashes the media even when the guest fails. A hash alone does not establish successful publication.

Retain the first failure before another experiment. Distinguish a 120-second host stop from a guest FLUSH deadline using the serial output. Trace recording itself generates heavy I/O. Windows-mounted paths under WSL can distort timing. Compare matched runs with identical binaries, device options and budgets. A queue flush event publishes used descriptors and does not prove storage durability. A truncated trace can omit a completion even when bytes are present on disk. Require the original commit and fresh reopen checks.

The failure-only CI step writes a phase-specific `*.analysis.json`. For offline analysis of a retained job, use the phase-specific prefix and the corresponding regular file. Omit missing optional inputs. Never choose a disk by timestamp when multiple disks exist.

```bash
prefix=target/bnix/virtio-streaming-write/virtio-streaming-write-commit
python3 -B tools/qa/stream_trace.py --phase commit --serial "$prefix.serial.log" \
  --result "$prefix.result.txt" --trace "$prefix.qemu.trace.log" --raw "$retained_disk"
```

Set `retained_disk` to the exact archived image path first. For the paired guest use `--phase reopen` and its own prefix. Exit zero indicates successful parsing only. Use the original guest verdict and separate whole-disk checks for acceptance.

### Unlink evidence

The mutable create job first runs the full namespace suite. Identify the actual writer from the failed case. For an unlink timeout, use only its own serial, result, trace and regular-file disk from the same run. The namespace error alone does not identify a specific operation. For a missing trace or disk omit the corresponding argument.

```bash
prefix=target/bnix/virtio-unlink/virtio-unlink-commit
python3 -B tools/qa/stream_trace.py --fixture unlink --phase commit \
  --serial "$prefix.serial.log" --result "$prefix.result.txt" \
  --trace "$prefix.qemu.trace.log" --raw "$retained_disk"
```

Expect leaf, index and root writes at absolute sectors 78, 79 and 80, followed by the first barrier, checkpoint sector 64 and the final barrier. The retained disk describes its state at collection time. A phase-specific trace can show event order but cannot timestamp stable storage or prove receipt by the guest. Always compare the full independently encoded media and require a separate read-only reboot.

## Host setup

Use Linux or Ubuntu 24.04 under WSL2. Run the Linux commands from the repository root. Install Rustup from its official distribution and prepare the host packages.

```bash
sudo apt-get install build-essential binutils ca-certificates curl fontconfig ovmf qemu-system-x86 qemu-utils xorriso
rustup toolchain install 1.88.0 --profile minimal --component rustfmt,clippy --target x86_64-unknown-none
cargo fetch --locked
cargo xtask fetch
cargo xtask doctor
```

`fetch` verifies the pinned Limine downloads by SHA-256. Other commands use the verified local files. `BNIX_OVMF_DIR` can point to a directory containing `OVMF_CODE_4M.fd` and `OVMF_VARS_4M.fd`.

Run `bash tools/qa/host-checks.sh` to reproduce the GitHub Actions locked host and freestanding checks from the repository root. The lock check is offline and uses the registry cache populated by `cargo fetch --locked`.

The default RootFS host and freestanding checks explicitly retain the no-default-feature configuration. The separate `alloc` feature runs strict host and freestanding Clippy and focused `publication_guard` tests for shared-state differential, fallible capped backing and stable bank storage. Reproduce the last exact full host checkpoint and scoped worker verdicts from the [December 21 pause record](checkpoints/2026-12-21.md); its separately published native HeapGuard and host-only kernel candidates still require their listed regressions before integration. Do not count those pending profiles as successful.

## Offline root metadata inspection

With the image disconnected from QEMU and all writers stopped, run
`cargo xtask root-check RAW SECTOR PARTITION_ID VOLUME_ID` under Linux or WSL2.
Supply both IDs as 32 hexadecimal digits in on-disk byte order. The command
opens a pinned regular file read-only, refuses symbolic links and reports GPT
and checkpoint copy health. Use a disposable image for development checks.

The checker walks every directory entry, inode index entry and file extent
in the selected root, including nested directories. It checks inode and
parent identity, depth, cross-sector ordering, unreferenced records and
global extent overlap among unrelated branches. It limits the scan to 4,096
directory/index sectors, 8,192 indexed nodes, 32,768 claimed extents and the
native eight-component path limit. The report covers metadata and allocation
bounds. File payload checksums, validation of the older snapshot's entire
tree and repair remain separate work.

After editing workspace membership or dependency manifests, regenerate the owning workspace's `Cargo.lock` with the pinned toolchain and commit it with the manifest change. `bash tools/qa/check-lock.sh` checks the working tree. `bash tools/qa/check-lock.sh --ref HEAD` checks the exact committed snapshot, including the root and both independent SDK workspaces. Run `bash tools/qa/install-lock-hook.sh` from Linux or Git Bash to install or refresh the repository-local hook. It checks each outgoing commit tip in a temporary source archive and uses WSL2 when Git runs on Windows. CI fetches from the pinned lockfiles before running the same offline check and keeps `--locked` on build and test commands.

```bash
cargo fmt --all -- --check
cargo clippy --locked -p bnix-memory -p bnix-elf -p bnix-initramfs -p xtask --all-targets -- -D warnings
cargo clippy --locked -p bnix-init --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none -- -D warnings
cargo clippy --locked -p bnix-kernel --target x86_64-unknown-none --features vm-test -- -D warnings
cargo test --locked -p bnix-memory -p bnix-elf -p bnix-initramfs -p xtask
cargo xtask build
cargo xtask image
cargo xtask run --memory 1024 --cpus 2
cargo xtask test
cargo xtask test --suite boot
cargo xtask test --suite exceptions
cargo xtask test --suite memory
cargo xtask test --suite memory-high
cargo xtask test --suite paging
cargo xtask test --suite heap
cargo xtask test --suite userspace
cargo xtask test --suite syscalls
cargo xtask test --suite elf
cargo xtask test --suite initramfs
cargo xtask test --suite extended-state
cargo xtask test --suite nested-syscall
cargo xtask test --suite pci
cargo xtask test --suite pci-hotplug
cargo xtask test --suite pci-assign
cargo xtask test --suite virtio-mmio
cargo xtask test --suite smp
cargo xtask test --suite smp-lock
cargo xtask test --suite apic-ipi
cargo xtask test --suite apic-tlb
cargo xtask test --suite ap-ring3
cargo xtask test --suite scoped-mmio
cargo xtask test --suite shell
cargo xtask test --suite scheduler
cargo xtask test --suite wakeup
cargo xtask test --suite sleep
cargo xtask test --suite production
cargo xtask test --suite lifecycle
cargo xtask test --suite wait
cargo xtask test --suite console-read
cargo xtask test --suite ipc
cargo xtask test --suite spawn
cargo xtask test --suite spawn-args
```

The normal kernel initializes memory and loads `/sbin/init` from the read-only Limine module. Init starts `/bin/shell --interactive` on the COM1 console. Enter `help`, `echo TEXT`, or `exit [STATUS]` at the serial prompt. The input loop uses no local echo. On shell exit, init collects the status, the kernel verifies cleanup and reports `BNIX_BOOT_OK`, and the BSP enters HLT. `BNIX_BOOT_SESSION_READY` marks the earlier point when the shell waits for its first serial byte. Stop QEMU with Ctrl+C. The normal ISO, `initramfs.bnix`, and ELF report are in `target/bnix/normal/`.

The VM runner uses q35/TCG, qemu64, private OVMF VARS, a 25-second timeout per case, and no network. The boot suite runs five cases with one vCPU, five with two vCPUs, and one without VGA, all at 1024 MiB. The exception suite confirms #UD, #DE, injected #DF, and a real push into the BSP stack guard. The guard case requires #DF on IST1 and CR2 within the armed guard range. Passing cases require observed kernel identity, boot metadata, five verified stack guards and the retired Limine stack unmapped, two timer interrupts, the expected framebuffer and fault state, `BNIX_BOOT_OK`, and QEMU exit 33. Exit 35 indicates a kernel test failure.

The default VM suite adds physical memory cases at 256 MiB and 1024 MiB. The memory suite runs these plus 6144 MiB. `memory-high` runs only the 6144 MiB case and needs enough RAM for the VM. Each memory case checks frame reservations, unaligned and double-free rejection, 10,000 deterministic allocation/free cycles with restored counts, complete exhaustion, and recovery after freeing one frame. For 6144 MiB, the runner also requires an aligned address above 4 GiB and a verified readback after writing that frame through the HHDM.

The default suite also runs five paging cases. Every QEMU test checks that the kernel installed a distinct CR3 root, enabled NXE and CR0.WP, and initialized the heap. The paging operations case checks kernel section permissions, section alias exclusion, null guarding, real reads and writes, execution after an RW-to-RX transition, rejection of writable executable requests, exact frame accounting, and transactional rollback both during table creation and after publishing part of a virtual range. Four additional cases arm a known address and require exactly one hardware #PF with the matching CR2.

| Case | Access | Required #PF error code |
|---|---|---|
| `paging-nx` | Instruction fetch after changing RX to R/NX | `0x11` |
| `paging-wp` | Supervisor write to a read-only executable page | `0x03` |
| `paging-unmap` | Read from a warmed mapping after unmap | `0x00` |
| `paging-alias` | Supervisor write through the former direct alias of an RX page | `0x02` |

The `heap` suite also runs by default. It uses 256 MiB and one vCPU. It performs 10,000 allocations with varied sizes and alignments, checks for overlap and payload corruption, fills the arena, verifies null on exhaustion and buddy fragmentation, and reallocates one zeroed block covering the entire arena after coalescing. The runner requires zero live bytes and allocations, a full-arena peak, and QEMU exit 33. Host tests cover invalid requests and releases.

The `userspace` suite runs by default and uses 256 MiB and one vCPU per case. The round-trip case requires two ordered entries from CPL3 on TSS.RSP0. The user payload checks the reply after IRETQ before invoking the gate again. The kernel then checks that execution resumed on the BSP stack and that all owned data and page-table frame counts were recovered.

| Case | Required hardware protection result |
|---|---|
| `ring3-supervisor` | User read of a supervisor page raises #PF, error `0x05`, at the armed address. |
| `ring3-supervisor-write` | User write to a supervisor page raises #PF, error `0x07`, at the armed address. |
| `ring3-nx` | Instruction fetch from the user stack raises #PF, error `0x15`, at the armed RIP and CR2. |
| `ring3-cli` | User CLI raises #GP with error `0x00`. |
| `ring3-foreign` | Reading a page present only in another root raises user #PF with error `0x04` at the armed address. |

The fault cases require a saved Ring 3 selector and a frame on RSP0. Each ends its disposable VM after verifying the fault. These cases exercise hardware isolation before process-level fault recovery exists.

The `address-spaces` case uses `qemu64,+smep,+smap` and requires both CR4 protections. It runs user code in root A, root B, and root A again at identical virtual addresses and checks independent values in both spaces. It also checks cross-page copies, missing pages, read-only and RX write rejection, invalid addresses and wrap, the last user byte, and unchanged bytes on validation failure. It destroys two coexisting roots in sequence, verifies zero-initialized pages on reuse, and checks exact frame recovery after 1,000 create/map/destroy cycles. An exhaustion phase checks root allocation failure and rollback with too few frames for a new three-level branch.

The `syscalls` suite runs by default on q35/TCG with `qemu64,+smep,+smap`, 256 MiB RAM, and one vCPU. The fixed Ring 3 fixture invokes native `SYSCALL`. It checks five invalid pointers, an oversized request, a bad handle, and an unsupported call. A valid cross-page write emits exactly one `native-console` line. The fixture checks register and stack preservation and verifies that DF clears on return.

The kernel verifies distinct CPL3 `#PF` and `#UD` outcomes, rejects a noncanonical return RSP, and runs an already allocated sibling after the faults. It checks partial setup rollback and exact frame recovery after 1,000 native spawn/exit cycles. The host requires ordered console, fault, termination, and frame evidence along with QEMU exit 33. The serial log is `target/bnix/syscalls/syscalls-256m.serial.log`.

The `elf` suite builds the separately linked Rust ELF and runs it in a 256 MiB, one-vCPU q35/TCG VM with SMEP and SMAP. The payload checks entry-stack alignment, arguments, environment, the auxiliary vector, initialized data, and zeroed BSS before exiting. The loader rejects 11 malformed inputs and an invalid argument, then repeats a successful execution after forced page-allocation failure and checks exact frame recovery. The serial log is `target/bnix/elf/elf-256m.serial.log`. The allocation-free parser has separate host tests in `bnix-elf`. Run `rustfmt --edition 2024 --check userspace/elf-probe/main.rs` for the standalone payload.

The `initramfs` suite also runs by default. It boots eight disposable ISOs using one vCPU, 256 MiB, OVMF, and `qemu64,+smep,+smap`. The valid case requires the R/NX mapping check, output from native init, a zero exit with frame recovery, and QEMU exit 33. Every positive boot in the regression requires these init markers.

Seven additional images exercise a CRC mismatch, a truncated record with a valid CRC, duplicate paths, traversal, a missing init path, a malformed init ELF, and a module over 4 MiB. The host requires the case-specific refusal and debug exit 35 before executing init or reporting boot readiness. Logs and the inputs for each case are under `target/bnix/initramfs/`. The `bnix-initramfs` host tests also cover format limits, exact lookup, file/directory collisions, and trailing data.

Each profile writes serial, QEMU, and result logs under `target/bnix/<profile>/`, alongside its ELF report and ISO. See [LEGACY_AUDIT.md](LEGACY_AUDIT.md) for v1 reproduction and [STATUS.md](STATUS.md) for results. Debug, bench, clean, and the security suite remain unimplemented.

The extended-state suite boots the same VM-test image with `qemu64` and `max`, each at 256 MiB with one vCPU. It checks reset x87/SSE data and control state, user register patterns across a returning syscall, zero state for a new process after exit and hardware CPL3 #UD, and exact frame recovery. Both guests verify FS/GS selector and base restoration. The `max` guest also verifies distinct nonzero bases through real FSGSBASE instructions and segment memory reads. The runner requires the correct feature status and QEMU exit 33 for both.

The `nested-syscall` suite runs on the same two CPU models. A private probe opens a controlled interrupt window inside the native syscall handler and observes two successive PIT interrupts while the active process CR3 stays installed. The guest checks supervisor CS, the bounds of the full five-word hardware frame on guarded RSP0, separation from the native syscall frame, restored IF and AC policy, and intact register sentinels. Both guests must return through IRETQ, recover their frames and exit 33 without exceptions. The ordinary ELF excludes the probe. Normal syscalls keep maskable interrupts disabled during handling.

The `pci` suite runs two single-BSP `qemu64` guests with a shared VM-test ISO and private OVMF VARS. One attaches a disposable 512-byte read-only raw image as a modern `virtio-blk-pci` function at `00:06.0`. It requires the guest to report `1af4:1042`, header type 0 and the capability-list bit. The control guest leaves that slot empty and requires the explicit absence marker. Both guests exit 33. The probe reads configuration dwords and restores the CF8 selector. Block transfers, BAR sizing, MMIO and DMA are outside this suite.

The `pci-hotplug` suite boots with an empty PCIe root port. After the kernel confirms the downstream slot is empty, the host uses QMP to attach the disposable modern VirtIO block device. The kernel requires bus mastering and decoding to be off, measures implemented 32-bit and 64-bit memory BARs, restores their unassigned values and verifies configuration readback. An empty control VM reaches a bounded absence result. No address is assigned and no DMA or disk transfer occurs in this suite.

The `pci-assign` profile gives the root port separate 1 MiB memory windows for non-prefetchable and prefetchable BARs. On the late-attached fixture, the guest temporarily assigns the 32-bit and 64-bit BARs, checks both programmed addresses and restores the original image while decode and bus mastering stay off. The control profile closes the non-prefetchable window and verifies that assignment is rejected. Both use the same QMP handshake.

`cargo xtask test --suite virtio-read` verifies a real read-only DMA transfer at LBA 7 and a control guest with no device. `cargo xtask test --suite virtio-gpt` verifies matching GPT headers, recovery from a corrupted primary header, and rejection of two corrupted headers. The successful GPT cases read a known sector relative to the validated partition and reject an out-of-bounds request. These guests require status reset, PCI decode disabled, restored BARs, and exact temporary MMIO and frame recovery.

When QEMU closes the QMP socket before acknowledging a fully sent `device_add`, the runner still requires the unforced debug exit 33 and the complete ordered evidence for the requested hardware profile. Connection, handshake, send, timeout and protocol failures are errors. The runner never resends `device_add`.

`cargo xtask test --suite ap-queue` covers `qemu64` and `max` at 2 and 4 vCPUs. One hardware IPI wakes the target AP, which runs two independent CPL3 jobs with distinct roots, verifies kernel state after each return, then acknowledges cleanup.

`cargo xtask test --suite ap-stress` repeats the AP handoff at 2, 4 and 8 vCPUs on both CPU models. It rotates through all available APs and checks an independent FS-relative TLS input and live XMM0 witness for each of two native jobs per AP. Both the AP transaction and kernel-only cleanup must complete before the BSP reclaims either process root.

`cargo xtask test --suite ap-wake` verifies two fixed-vector IPIs per target AP on `qemu64` and `max` with 2, 4 and 8 vCPUs. The first request is visible in the local APIC IRR before interrupt enable. Both requests require an actual hardware return RIP after HLT, EOI, ordered payload acknowledgement and restored masked IF.

`cargo xtask test --suite ap-owner` uses actual CPL3 execution after a nominated AP claims two distinct scheduler grants. Other processors and duplicate grants must fail. The BSP must observe the roots retained through the final acknowledgement before both are reclaimed. The 4- and 8-vCPU cases require a real AP as the wrong claimant.

`cargo xtask test --suite apic-tlb-range` invalidates two adjacent mappings across two epochs. Every AP must see both old values before its local invalidation and both replacements afterward. The BSP rejects a previous epoch acknowledgement, preserves physical frames through every required acknowledgement and then recovers both.

`cargo xtask test --suite virtio-fat32` builds a disposable 36 MiB GPT/ESP image with a fragmented 1,101-byte short-name file. One real guest compares every byte and checks the unused output tail. The other rejects an inconsistent mirrored FAT entry before copying any payload. Both guests verify reset, PCI decode, BAR restoration, scoped MMIO teardown and frame recovery.

`cargo xtask test --suite virtio-flush` uses fresh disposable raw images and explicit QEMU writeback settings. It requires exact FLUSH completion on the writable fixture and a negotiated read-only refusal before queue activation on the control fixture. The runner compares each whole disk before and after QEMU. Both profiles require reset, DMA and MMIO cleanup, disabled decode, and restored BARs.

`cargo xtask test --suite virtio-write` creates an exclusive new 2 MiB regular file. The late-attached commit guest checks the original payload and guard sectors, writes LBA 7 and requires FLUSH completion. The runner compares the entire disk against the expected image. A fresh QEMU process reopens the same disk read-only and verifies the committed payload, guards and device teardown. The runner compares the entire image again after readback. The test exercises restart with QEMU writeback and flush propagation. Interruption and power-loss tests remain separate.

`cargo xtask test --suite virtio-root` uses read-only GPT fixtures with two version-one checkpoint records and independently generated root data. It exercises healthy redundant roots, fallback on a new root checksum error, valid same-LBA alternative root substitution, refusal of two damaged roots and recognized legacy version-zero refusal. The runner compares every byte of the raw image after each case.

`cargo xtask test --suite virtio-root-commit` attaches only a freshly created regular-file image. It verifies the real new-root WRITE, FLUSH, checkpoint WRITE and FLUSH sequence. The host compares the complete file after commit and after a fresh process reopens it read-only. The guest and host check both previous roots, new generation 13 and exactly two changed sectors.

After `cargo xtask image`, run `python3 tools/qa/pci-inventory.py target/bnix/normal/bnix.iso NEW_EVIDENCE_DIR` on the supported Q35/TCG environment. It boots the normal image with a default topology and with a diskless VirtIO SCSI controller behind a bridge, then verifies that CPU/host mismatches are refused and ordinary shell behavior is preserved. It checks exact selector restoration, zero configuration-data writes, and the unchanged ISO digest. PCI command bits are observations of firmware state and grant no ownership. CI runs the same four isolated guests.

The storage interruption job runs the same native guest against a private userspace NBD server. Prepare the ISO pair and a new initial image, then interrupt each ordered WRITE and FLUSH before and after the operation. The results include the exact native I/O failure and a successful read-only reopen. Every output is a new regular-file scratch image. The model scopes durability to completed backend flushes and verifies byte-for-byte expected snapshots.

```bash
scratch=$(mktemp -d)
python3 tools/qa/virtio_root_crash.py --prepare-dir "$scratch/media"
python3 tools/qa/virtio_root_crash.py \
  --commit-iso "$scratch/media/commit.iso" \
  --reopen-iso "$scratch/media/reopen.iso" \
  --initial "$scratch/media/initial.raw" \
  --run-dir "$scratch/matrix" --timing
```

The mutable-file interruption jobs use `tools/qa/virtio_file_crash.py` with `--profile replacement` or `--profile create`. Prepare into a fresh directory using `--prepare-dir`, then pass its `commit.iso`, `reopen.iso`, `initial.raw`, `published.raw` and a new `--run-dir`. Replacement checks all 16 before/after cuts of its eight ordered requests; creation checks all 14 cuts of its seven ordered requests. Each interrupted guest must fail with the exact phase I/O verdict, and its fresh read-only reopen must match the independently reconstructed entire durable image and old/new file namespace. CI runs both profiles in independent mandatory jobs. The full main CI job budget is 30 minutes because run `50624730649` reached the former 20-minute job limit during the existing RootFS recovery step after its expanded boot matrix passed. Guest deadlines and expected verdicts are unchanged.

`cargo xtask test --suite ap-elf` runs an archived shell ELF under a verified AP owner. `--suite ap-elf-wake` uses two distinct roots and fixed-vector xAPIC wake, and rejects the stale completion before reclaim. Both use q35/TCG with 256 MiB and each combination of qemu64/max and 2/4 vCPUs.

`cargo xtask test --suite ap-native-context` uses the ordinary LSTAR entry and CPU-selected continuation on one registered AP under an explicit VM-test admission. Two distinct archived shell roots run in successive fixed-vector generations, an attempted actual console WRITE is rejected as ENOSYS, and both roots remain pinned until exact terminal acknowledgement. The runner requires the completed generation/denial/frame marker and absence of forbidden console output. The other ordinary AP syscall and scheduling authorities remain disabled. The profile uses qemu64/max at 2/4/8 vCPUs.

`cargo xtask test --suite vfs` exercises two actual Ring 3 roots on `qemu64` and `max`. It observes 16 completed file calls, rejects two invalid destinations without changing file position or the writable page edge, and verifies descriptor isolation, actual archive reads, seek, EOF, close and exact frame recovery.

The matched `virtio-inventory` guest additionally runs three live native processes against its validated, exclusively mounted read-only VirtIO volume. The scheduler supplies process identities to the scoped provider. Two authorized workers exercise independent descriptors, protected user copies, seek, EOF and close. The denied worker must receive EACCES before any device read. The second authorized worker exits with a live descriptor and the owner retires it. Require both `BNIX_PERSISTENT_VFS_OK` and the exact two additional physical data-sector transfers, plus existing inventory and whole-image read-only oracles. The corrupt-alias control admits no mounted processes. This is a single-BSP, late-attached fixture; its bounded test service is separate from the ordinary storage-service profile below.

`cargo xtask test --suite storage-service` builds a dedicated ordinary kernel with `storage-service` and `BNIX_STORAGE_SERVICE_PROFILE=q35-rootfs-ro-v1`, without `vm-test`. It runs eleven cases per CPU model (`qemu64` and `max`): actual late read-only device, writable-feature refusal before bus mastering, cold-device refusal, absent bridge, bounded target absence, two-CPU refusal, corrupt GPT, invalid checkpoints, damaged active root, damaged directory and a report payload mismatch with otherwise valid metadata. All media are freshly created regular files. The positive stock shell reads both the boot archive and mounted `/mnt/rootfs/report`, rejects missing paths, transfers the exact known 600 raw serial bytes and retires its combined descriptor table. The kernel reports both the exclusive mounted-owner result and full transport teardown. The report mismatch case must retire exactly one temporary caller and descriptor before device release, retain generation 12/root LBA 8/root CRC `98ad1176` without requiring recovery, and then boot from the archive. Its independent whole-image SHA-256 is `980b8f6dd1e50932e8b72cc63b05f5f8195fc9a5f2e493fae7be72ea15a48ae3` before and after the guest. The runner checks the exact entire disposable image after each case. The test uses an explicit synthetic Q35 route and fixed boot identities; it does not establish general installed-media or writable VFS operation. The `ordinary-storage` CI job runs it separately, retains the same strict guest assertions, and uploads the generated regular-file media with serial, result and optional transport trace logs, including failed runs.

`cargo xtask test --suite storage-write-service` builds the separately authorized ordinary writable image (`BNIX_STORAGE_WRITE_SERVICE_PROFILE=q35-rootfs-rw-v1`) and read-only reopen image. Both CPU models exercise one actual native write, complete descriptor retirement, exact six sector writes including checkpoint publication, two barriers, read-only reopen of the same disposable image and refusal of a read-only device by the writable profile. The runner validates the full media byte oracle and native syscall results. Use `cargo xtask test --suite storage-lifecycle` for the associated mixed descriptor and stock-shell refusal cases. The exact checked source and independent replay are recorded in the dated checkpoint.

`cargo xtask test --suite storage-rename-service` and `cargo xtask test --suite storage-unlink-service` run separate ordinary writable and read-only reopen profiles, without `vm-test`. For each of `qemu64` and `max`, send the real native private shell commands, confirm the exact publication and native owner markers, reopen the exact same regular-file image in a fresh read-only guest, and confirm read-only-device refusal before mutation. Native rename tests two retained descriptors and cursor preservation. Native unlink tests busy refusal, an existing descriptor read, path/type/pointer refusals, close, durable removal, and missing/readonly controls after restart. The whole-image oracle permits only the three rename or four unlink publication sectors and independently checks all old trees. Stock-shell lifecycle cases reject both private commands. Positive native rmdir and general mutable namespace are separate gates.

`cargo xtask test --suite storage-inventory-service` uses the separate explicitly enrolled ordinary read-only tag 0x3f fixture. The complete two retained trees each contain 41 directories and 1000 files. The qemu64 and max suites require exact pre-callback inventory validation, actual Ring 3 reads of two one-byte files, independent descriptor cursors, a distant empty file, missing and foreign-owner denial, rejection of writes and mutations, and one open descriptor retired by the process owner. Separate alias and writable-device refusals retain the ordinary archive fallback before entering the mounted callback. All six newly created regular-file images must equal their independent pristine or alias byte oracle before and after the guest, with verified device cleanup. CI retains all six raw images, serial and optional transport trace logs. The stock lifecycle test also requires the inventory test command to be unavailable. Large mutable namespace operations and ordinary 32 MiB I/O remain separate acceptance gates.

`cargo xtask test --suite storage-create-service` covers twelve ordinary guests, with separate file creation and empty-directory creation profiles and both CPU models. Each writable guest performs a real native creation after invalid flag, path, pointer and existing-name controls, with the generated inode from the next durable generation, and verifies the old file. Each fresh read-only reopen verifies the created empty file's EOF or directory's correct type, a rejected mutation and the unchanged existing raw payload. Each pair also rejects a read-only device before write access. Both media oracles permit exactly absolute LBAs 64 and 78–81 to change. Neither scenario permits arbitrary device/volume provisioning or unrelated updates.

`cargo xtask test --suite storage-rmdir-service` starts from independently encoded prior mkdir media, selects generation 13 / root17 and generation 12 / root8, then verifies real native removal of the empty folder. The allocator naturally reuses unretained relative sectors 2–4; new checkpoint slot1 publishes generation14/root4. The whole-image oracle permits only absolute LBAs 65–68 to change. Both retained physical trees, unrelated orphan sectors and existing report bytes remain unchanged. For both CPU models a separate read-only reopen verifies directory absence and refuses removal, and a read-only feature refusal leaves its own fresh media byte-identical. The scope remains a single authorized publication per boot.

`cargo xtask test --suite storage-native-service` uses a distinct explicit writable/reopen authorization for a freshly created 4,096-sector regular-file disk with a 1,984-sector RootFS partition. Both CPU models execute eight real consecutive publications through the ordinary Ring 3 shell, retaining two checkpoint inventories throughout. The runner independently encodes the complete fixture and final disk, verifies the exact media on completion, reopens read-only on the same disk, and checks read-only feature refusal on separately created media. Required markers include gen20/root4, 37 writes, 16 flushes, exact retained file content, descriptor retirement and teardown. The stock shell refuses the two private probe commands. This suite exercises a shallow namespace and normal restart after completed publications. It does not establish interruption recovery between every publication or general disk admission.

`cargo xtask test --suite storage-native-restarts` uses that same controlled profile and creates its own fresh disposable regular-file disk per CPU model. It boots a fresh writable guest for each one of eight publications, then separately boots read-only on the same disk before proceeding. Every phase must pass exact native owner/cursor and data evidence, two ordered flushes on each publication, device teardown, a complete-media byte comparison and a separately generated generation image SHA-256. This is 32 actual guests with ordinary clean restart. Preserve the previous crash/recovery suites independently.

`cargo xtask test --suite storage-nested-service` uses a distinct matched tag0x3b disposable partition and two validated ancestor directories. It issues native Ring 3 open/seek/read/write on the existing nested regular file, verifies two independent cursors, denies a read-only descriptor write and an unsupported nested rename, preserves the sibling file and both checkpoint trees, then reopens the exact disk read-only. The complete wire fixture verifies only absolute LBAs 64 and 79–83 change. Both CPU models also verify separate read-only feature refusal before device activation. The six guests require actual generation, flush, file ownership and device teardown markers. This profile authorizes one nested-file COW publication only.

`cargo xtask test --suite storage-nested-create-service` uses a distinct matched tag0x3c disposable volume with the same two-level initial tree. It creates the empty regular file in the existing nested directory, checks empty EOF, duplicate and unsupported operation refusal, preserves the original ancestor/sibling content, and reopens the exact volume read-only. Both CPU models require complete raw image equality plus independent initial/published SHA-256, six exact writes, two actual flushes and full owner/device teardown. A separately created image checks read-only device refusal.

`cargo xtask test --suite storage-native-nested-service` uses a distinct bounded dynamic tag0x3d nested volume. The explicit scope admits mutations to direct regular-file children of `docs/notes` while preserving ancestor and sibling bytes. The actual shell creates an empty file, updates the existing nested report across a sector boundary, verifies independent peer cursors and busy unlink refusal, then closes and unlinks the new file. Required aggregate evidence is three publications, 17 writes, six real FLUSHes, gen15/root28 with retained gen14/root24, exact complete-image and independently derived SHA-256 comparison, separate read-only restart and separately created device-refusal image, for both CPU models. Out-of-scope writable opens, creates and unlinks must refuse before backend publication.

`cargo xtask test --suite storage-native-nested-rename-service` uses separate disposable images with the same tag0x3d profile and both CPU models. The ordinary shell tests a same-parent descriptor-bound rename, source and destination scope refusals, a same-name no-op, preserved independent access and cursors, old-path absence, exact file and sibling contents, and a new open. It requires one publication with five writes and two FLUSHes, generation 13/root18, peer generation12/root3, full-image equality against the independent expected SHA-256 and fresh read-only restart. A separate read-only attachment refuses activation and preserves its initial image. The ordinary-storage CI job runs both tag0x3d suites and retains their serial and ISO artifacts.

`cargo xtask test --suite storage-native-nested-dir-service` uses a separate tag0x3e enrolled disposable image on both CPU models. It authorizes the creation and subsequent removal of only `docs/notes/folder` under exact mode and phase constraints. The active generation 14/root23 contains the original three directories, two files and 605 file bytes; the retained generation 13/root19 contains the empty folder and must remain valid. Require 11 metadata writes, four FLUSHes, exact independent whole-image comparison, fresh read-only restart, device-feature refusal and restored ownership. All profiles keep their earlier scope and verdicts.

Set `BNIX_STORAGE_QEMU_TRACE=1` for ordinary hotplug storage suites to retain an observational QEMU event log for each guest (`*.qemu.trace.log`). The ordinary-storage CI job enables this and uploads the exact regular-file fixture media for native mutations. The trace records notify, backend thread pool, request completion and used-ring publication order. The text trace has no timestamps. It may change host execution time and has no guest deadline or success-predicate effect. Retain the serial deadline and scoped failure phase counters independently of any successful repeat.

`cargo xtask test --suite virtio-streaming-write` uses an isolated VM-only image and a freshly allocated 70 MiB regular-file disk. The guest publishes a generated 32 MiB file from a bounded source through 65,536 data sector writes and ordered metadata and checkpoint publication. It compares both old and new files, CRCs, protected guards, unchanged-on-denial, full and zero-length controls, and restored resources. A fresh read-only guest repeats the checks against the same committed media. The separate `large-storage` CI job preserves serial output and exact media checks. The ordinary 128-byte write syscall and this isolated streaming fixture have distinct acceptance scopes. The original selected-handle readback failure remains recorded even after the diagnostic repeat and independent CI pass.

The range-interruption helper independently reconstructs whole durable images and checks all 34 interruption/restart pairs for partial overwrite and EOF gap extension. Use fresh short paths for NBD sockets and regular-file fixture media:

```bash
scratch=$(mktemp -d)
python3 tools/qa/virtio_write_at_crash.py --prepare-dir "$scratch/media"
python3 tools/qa/virtio_write_at_crash.py --fixture-dir "$scratch/media" --run-dir "$scratch/matrix" --timing
```

Only the expected fail-stop and read-only recovery verdicts pass. Unrelated clock refusal or incomplete QEMU execution remains a failed case. The host tests in `kernel/src/arch/flush_clock/samples.rs` check the unchanged sample bounds and agreement. A future calibration refusal now includes both raw samples and its exact reason.

`cargo xtask test --suite storage-lifecycle` uses the same ordinary storage kernel with a separate private shell ELF. It exercises actual native open/read/seek/close calls across the eight shared slots, rejects descriptor overflow, invalid destinations and closed handles, and intentionally causes one user #UD with eight open handles. The supervisor restarts the process. The new process rejects all stale descriptor numbers before opening and closing a fresh set. Exact kernel retirement count, frame recovery, UART and process lifecycle evidence, full storage teardown and unchanged whole media are required in both CPU models. The stock shell has no private regression command. CI runs this suite in the same separate storage job.

The M4 candidate's `smp` suite runs the common boot image at 1, 2, 4 and 8 vCPUs on both `qemu64` and `max`, with 256 MiB and private OVMF VARS for each case. It requires one exact pre-readiness summary with the advertised CPU count, the matching number of completed AP workloads and guarded primary stacks, followed by QEMU exit 33. The guest checks each AP's LAPIC ID, stack, descriptors, active CR3 and interrupt state before counting it. It also requires a valid live MADT with the same CPU count, one I/O APIC for the Q35 fixture, supervisor read-only NX mappings and two unchanged-output invalid-read checks. The normal production shell run exercises the same four CPU counts on both models with the actual interactive shell and the matching topology evidence. Ordinary process placement still requires its own multicore acceptance proof.

The `production` suite also requires AP control retirement, matching LAPIC authority, and one real local timer delivery and EOI per AP (one CPU explicitly skips). `cargo xtask test --suite apic-refusal` disables PAT on `qemu64` at 1/2/4/8 vCPUs, requires exact authority refusal and parked timer state, and completes the ordinary shell with the existing PIC path. The isolated `ap-native-ud` and `ap-native-pf` suites use real static Ring 3 fault programs and a healthy successor on the same registered AP at 2/4/8 vCPUs with both CPU models. They require exact exception vector/code/CR2, recovered roots and frames, and QEMU exit 33. These cases are additional to the existing private AP regression profiles.

`cargo xtask test --suite supervision` uses the ordinary kernel and real init with a private opt-in shell ELF. The host sends a specific fault command only after the first blocked console marker. A real CPL3 invalid-opcode exception terminates the shell, init reaps the child, and a fresh shell must obtain its own authorized IPC and console session. The host sends a normal exit only after the second blocked marker. Both CPU models must report two reaped children, exactly one attributable user fault, two fresh authorized sessions, intact frames and the normal boot verdict. The private command is absent from the ordinary shell. The init restart budget permits one attributable restart and fails closed if the replacement also terminates abnormally.

The `smp-lock` suite requires every AP to observe genuine contention against a BSP-owned lock before each CPU performs 256 writes to shared state. It checks per-CPU counts, the known checksum, and restoration of the prior interrupt flag. The tests run at 2 and 4 vCPUs on both CPU models. No allocator or scheduler state is shared in this fixture.

The `apic-ipi` suite boots the dedicated fixed-vector image with 2 and 4 vCPUs on both CPU models. It requires the ordinary AP rendezvous and boot readiness, then an acknowledgement and verified local EOI from each AP. Each AP recognizes the hardware frame before acknowledging and returns to an interrupt-masked state. A kernel-only uncacheable mapping accesses xAPIC registers for this test. The ordinary release omits the IPI gate and handler. TLB invalidation and scheduler IPIs require separate tests.

The `apic-tlb` suite uses the same two CPU models and vCPU counts. The BSP retains both physical frames while APs warm a fixed kernel test address. After the BSP replaces the mapping, each AP observes the old sentinel, invalidates that specific virtual address and observes the new sentinel. Every AP must acknowledge before the BSP releases either frame. The frame counts must match the starting baseline. General-purpose shootdown and concurrent production address-space changes remain outside this profile.

The `ap-ring3` suite uses 2 and 4 vCPUs on both CPU models. One AP enters CPL3 with a private root and writes a witness to its user stack. Its DPL3 test gate validates the hardware frame on the AP's independent guarded RSP0. The BSP checks the witness after the AP restores its kernel root and then recovers all process frames. The probe uses a private completion gate. Scheduling and production syscalls on APs remain separate work.

The `scoped-mmio` suite maps the BSP's hardware-identified xAPIC page and reads its local APIC identity through a supervisor RW/NX UC alias. The probe checks the leaf and revokes the alias before freeing its three private paging-structure frames. Both one-vCPU QEMU guests must report exact frame recovery. The kernel worker also verified that the same image refused the mapping on both two-vCPU CPU profiles.

The `virtio-mmio` suite maps the late-attached device's common capability through the checked supervisor MMIO lease. The guest verifies one queue of size 8 and the `VERSION_1` feature, restores the selector, verifies a bounded reset, disables memory decoding, revokes the mapping and restores the original BARs and free-frame count. Bus mastering stays off throughout this probe. It never submits a VirtIO request.

Portable graphics and storage fixtures continue to run separately from guest tests. Run `cargo test --locked -p bnix-render -p bnix-gui-protocol -p bnix-gpt` and build those packages for `x86_64-unknown-none`. The portable results cover reference pixel composition, damage, frame negotiation and read-only GPT parsing.

The shell profile loads the separate `/bin/shell` executable from the image five times. It matches `echo` and `help` output, an explicit exit status, errors, and exact frame recovery. The scheduler profile uses `max`, 256 MiB and one vCPU. It requires real PIT preemption in each of 16 separately allocated Ring 3 roots, continued sibling completion after an attributed #UD, state preservation including guest AC isolation, and exact cleanup. Both are included in the default regression. The scheduler remains a VM test configuration.

The wakeup profiles use the same `max` platform. One parks a user continuation while a sibling progresses, then resumes it on the fifth serviced PIT interrupt. The other parks both contexts and enters the guarded BSP idle path with only IRQ0 unmasked. The runner requires four early checks, both resumed tasks and frame recovery. Both profiles are part of the default regression.

The sleep profile exercises experimental syscall 2. It checks two blocking calls, six invalid delays, a noncanonical return RSP, peer progress, idle interrupts and cleanup. The ordinary syscall profile tests ENOSYS for call 2.

`cargo xtask test --suite native-sleep` exercises additive native syscall 16 using the ordinary kernel with an explicitly selected private init and shell. Both qemu64 and max use one BSP and 256 MiB. The runner requires three real deadline parks and matching wakes, a serviced PIT idle interval, peer progress inside the child's wait interval, invalid delay and legacy call refusal, exact child exit and repeat-wait rejection, zero cancelled deadlines in this completed workload, and restored scheduler heap and process frames. It also checks that the private trace and fixture strings are absent from the ordinary image and that the ordinary ISO remains byte-identical across the private run. The suite is part of the default QEMU regression. Host typed-wait tests separately cover rejected wake and deadline cancellation. This profile does not establish multicore ordinary task placement.

`cargo xtask test --suite native-sleep-cancel` runs a separate explicitly private ordinary negative fixture on each CPU model. The init process exits successfully before reaping a still-sleeping child. The host requires the existing exact terminal init error, one genuine cancelled deadline, no child wake or reap, retired init root and credentials, drained ordinary owners, zero roots/deadlines, restored heap and physical frames, no hardware exception and no BOOT_OK. The expected panic is a negative test outcome. The normal ISO remains byte-identical and excludes private trace/fixture strings. The default regression includes this independent pair alongside the unchanged positive suite.

`cargo xtask test --suite native-yield` verifies ABI 17 in the ordinary BSP scheduler through private init and shell workloads on both CPU models. The runner requires three paired actual yield and next-dispatch observations, including a lone task returning to itself and a peer handoff. It checks both saved continuations, exact child status and reap ownership, heap and frame restoration, and absence of private fixture and trace strings from the unchanged stock image. The default regression includes these cases. The typed ready owner remains BSP-only in ordinary boot.

`cargo xtask test --suite native-ipc-wake` uses a private supervisor and the standard interactive shell with the ordinary scheduler on qemu64 and max (one vCPU, 256 MiB). The supervisor sleeps for 32 ticks after granting the channel. Elapsed time alone cannot pass the test. The actual short receiver must park before the sender resumes, both continuations must be published together and the shell must retry successfully before console access. The runner also checks the stock image, normal command sequence, child reap and resource restoration. This is a BSP ownership test. The separate vm-test IPC cases exercise the legacy path.

`BNIX_STORAGE_QEMU_TRACE=1 cargo xtask test --suite storage-native-full-service` exercises ordinary full-disk refusal using the existing explicitly enrolled Q35 native and read-only reopen profiles. The host generates a fresh regular-file image with the independent `tools/qa/native_full_volume.py` wire oracle, pins the exact complete bytes, and verifies both retained checkpoints account for every partition block. Writable init must return ENOSPC for a changed file and create while retaining both live cursors and original data; a new read-only guest reopens the same image, and a separately created read-only-device refusal control follows. Both CPU models require unchanged whole images, zero writes and FLUSHes, and exact descriptor retirement. The traced CI profile additionally verifies every completed request is a data read and excludes status-only completions. The host suite also runs the independent five-test wire oracle.

After the ordinary storage-write-service and storage-lifecycle builders have passed their existing tests, the ordinary-storage CI job runs the explicit controlled failed-FLUSH EIO replay on the same admitted Q35 fixture. It uses a new private short Linux directory for the UNIX sockets and disposable raw copies:

```bash
scratch=$(mktemp -d)
python3 -B tools/qa/native_volume_release_failure.py \
  --write-iso target/bnix/storage-native-write/bnix.iso \
  --read-iso target/bnix/storage-service/bnix.iso \
  --initial-dir target/bnix/storage-native-write \
  --run-dir "$scratch/run"
```

The bounded input selector requires the known complete initial image SHA-256. The script requires one real guest FLUSH completion with I/O error, no timeout, logical release with recovery_required and actual zero owner tables, the original error, physical teardown and an ordinary panic with no healthy success. A separately launched readonly guest must reproduce the exact old raw image and report file. The retained host stop boundary distinguishes QEMU teardown-only rejected FLUSHs from guest I/O; it must prove no extra guest mutation and no durable change. Both CPU models are required. The ordinary CI job retains raw, serial, timing and trace evidence and propagates the original script exit status.

The same ordinary-storage CI job separately repeats the paired failure/reopen workload for an outstanding FLUSH timeout. Use the same command with `--expect-timeout` and a different fresh short Linux directory. The test backend holds the first FLUSH reply until observing the complete ordinary guest deadline marker with unchanged used index, no completion status and a terminal resample under the existing calibrated 250 ms deadline. Only then does the backend reply EIO, without persisting any staged bytes. The oracle requires matching monotonic request/hold/timeout/reply chronology, no further guest notification, exact poisoned mounted release and physical teardown, and a fresh read-only guest with the original full image and report. Both CPU models are required and the separate CI step retains its trace, raw and result artifacts on exit while preserving a failed runner status. See the [actual ordinary timeout evidence](coordination/agents/04-volume-timeout-qa.md) for the initial four verified guests. The controlled late rejection establishes this distinct cleanup path. The historical direct-file timeout cause remains unclassified and a successful durable FLUSH with late completion requires separate evidence.

The ordinary-storage CI job also runs the same paired command with `--expect-write-error` and its own fresh short Linux directory. The disposable test backend acknowledges one staged sector write, rejects the second with completed EIO before applying its bytes, and rejects subsequent mutation requests. The oracle requires the typed WRITE error with one completed write and zero completed FLUSHs, no further guest mutation, logical recovery-required release with empty owner tables, verified physical teardown, and exact unchanged durable media and original report in a fresh read-only guest. Host stop timing distinguishes backend teardown-only rejected FLUSHs. Both CPU models are required; guest and existing host deadlines remain unchanged. The separate archive retains evidence on every exit. This verifies a complete device I/O error before the first barrier; short transfer and broader interruption acceptance remain separate gates.

For the final durable barrier case, use a fresh directory and the same command with `--expect-final-flush-error` and **replace** the read ISO with `--read-iso target/bnix/storage-reopen-service/bnix.iso` from the healthy write suite. Both barriers must synchronize before the test backend reports the final EIO. The failed owner retires with cached generation 12, while the fresh read-only boot must select generation 13 and verify the published report and whole-image hash. The ordinary-storage job retains the runner result and a separate evidence archive on exit. See the [exact evidence](coordination/agents/04-m4-dec21-final-flush-ack.md).

For the **late successful acknowledgment**, repeat the paired command with a new private directory, `--expect-late-final-success` and the published `storage-reopen-service` read ISO. This is separate from the durable final EIO case. The backend completes both real syncs, waits for the exact terminal guest timeout before replying success to request eight, then rejects further mutations. Require a late status-zero QEMU completion, no later guest requests, a poisoned and retired old owner, complete physical teardown, and a fresh read-only boot selecting generation 13 with the exact published bytes. Neither a late device success nor matching media authorizes the old owner to continue. This controlled test does not establish the latency of an uninstrumented host disk.

`BNIX_STORAGE_QEMU_TRACE=1 cargo xtask test --suite storage-nested-fixed-range-service` verifies a separately enrolled ordinary fixed-length patch to an existing canonical `docs/notes/report` file. The issuing registered descriptor writes five bytes at offset 75, while the old second data sector and independent peer cursor remain unchanged. Both CPU models require exactly four staged sector writes, root FLUSH, inactive checkpoint write and checkpoint FLUSH, exact complete published media, fresh readonly reopen and separate feature refusal. This scoped existing-file update uses the native FILE_WRITE ABI and portable partial COW. General large mutable volume admission, arbitrary namespace mutations and production authentication remain separate gates.

`cargo xtask test --suite storage-nested-large-fixed-range-service` exercises a separate exact ordinary 36 MiB disposable image and its 32 MiB report. Both qemu64 and max must validate every admitted sector, perform the canonical five-byte fixed-range write, compare the entire published image, then reopen that same image read-only and verify every logical report byte in 131,072 bounded calls, exact CRC/EOF, owner and device cleanup, and unchanged full media. Separate pristine read-only-device refusals and stock private-command exclusions are required. The initial actual 25.03-second host readiness failure is retained; the measured dedicated host maxima are 60 seconds for the writable case and 300 seconds for the complete fresh read-only workload. The ordinary general and refusal limits remain 25 seconds and guest device request/FLUSH deadlines are unchanged. The dedicated `ordinary-large-storage` CI job retains actual generated media, logs, result and hash manifests. See the [native handoff](coordination/agents/03-m4-dec21-native-large-fixed-range.md). This proves the admitted existing-file workload; combined large mutable namespace and general device/volume lifecycle remain open.

The production profile boots the ordinary image on `qemu64` and `max` with 256 MiB and one vCPU. The guest rejects pre-handshake console reads, reverse messages and a short receive buffer, then delivers the exact 13-byte startup message from init to the shell. The host waits for the blocked console marker and sends `echo tty-ok`, `help`, `cat /etc/motd`, `cat /missing` and `exit 23` in stages based on observed guest output. The verdict requires the real archive file output, the missing-file error, 54 UART bytes, at least one PIT wake from idle, one blocked parent wait, status 23 and recovered frames. The CPU-bound scheduler suite separately requires foreground preemption. The `max` CPU must have SMEP and SMAP active. The host stops the ready guest without a debug-exit device.

Lifecycle and native wait run on both CPU models with 256 MiB. Lifecycle checks private roots, assigned PIDs, orphan adoption, reap authorization and post-fault parent progress. Wait uses the selected image's experimental syscall 3 to park a real Ring 3 parent and resume it with two child statuses. The host verifies a hardware CPL3 #UD, proper error returns, and exact frame recovery. Each positive guest must exit with code 33.

Console input and IPC each boot on both CPU models. The console runner waits for the exact armed marker and sends two bytes to QEMU's UART. The guest checks that invalid user requests leave the next byte pending, a valid short read preserves the adjacent byte, and all frames return. The IPC profile verifies a 32-byte bound, message snapshots, full and short queue errors, foreign endpoint rejection, receiver wake after peer exit and exact teardown. Test-specific calls remain disabled in normal boot.

The spawn suite requires two actual archived ELF children to emit their expected messages after boot. It checks PID allocation, wait statuses, permission and path rejections, bounded checked user copies, and frame recovery when the process table rejects a provisional image. The same image runs under `qemu64` and `max`.

The spawn-args suite checks a real child shell executing `-c echo` with three arguments on both CPU models. The kernel rejects seven argument errors before publishing the next PID. Guest and host checks require shell output, status zero, stable identity, and exact frame recovery.

`bash tools/qa/compare-images.test.sh` checks the artifact comparison utility. `bash tools/qa/compare-images.sh FIRST_BUILD_ROOT SECOND_BUILD_ROOT` compares the ISO, kernel, and initramfs after two clean builds.

## Desktop host previews

Run the locked host renderer twice and compare the fresh output directories.

```sh
cargo run --locked --release -p xtask -- desktop-preview target/bnix/desktop-preview
cargo run --locked --release -p xtask -- desktop-preview target/bnix/desktop-preview-replay
python3 tools/qa/desktop-preview.py target/bnix/desktop-preview target/bnix/desktop-preview-replay
```

The five Silver Birch profiles cover 1280×720 and 1920×1080, 100% and 150% scale, English and Ukrainian, and light, dark, and high-contrast colors. The validator checks the image inventory, exact replay, encoding, dimensions, and reference colors. The command records the median of five redraws per profile and excludes PNG encoding from the sample. Timings depend on the host. These images show the software-painted Toolkit and actual font assets in a host process. Native graphical tests and QEMU screenshots require the display, input, compositor and app-service integration in the [desktop specification](M5_DESKTOP_SPEC.md).

Pass one to six existing manifest files formatted according to [the package format](PACKAGE_FORMAT.md) to render the offline Store. This command creates a fresh file and displays metadata supplied by the caller. It accepts `light`, `dark` and `contrast`, `en` or `uk`, and an optional search expressed as a quoted argument. Use an empty argument for all supplied packages.

```sh
cargo run --locked --release -p xtask -- store-preview /tmp/store-preview.png dark en 'editor' /tmp/editor.manifest
python3 tools/qa/store-preview-test.py target/release/xtask
```

The [Liquid Silver exporter](../assets/wallpapers/README.md) regenerates the original light and dark art with Python's standard library. CI generates the preview size and checks the decoded RGB fingerprints. The 4K profile can be regenerated and verified separately.

## Interactive Desktop host session

On Windows, run the PowerShell script from the checkout. It builds and starts a separate WSL2 client, checks the loopback endpoint from Windows, and opens the default browser. The stable default URL is http://127.0.0.1:47835/. It is available while the server is running. The script keeps the server active when the initiating terminal exits. Stop it explicitly before rebuilding, rebooting or shutting down WSL. The old ad hoc preview command printed a temporary address and its listener ended with the task terminal.

```powershell
.\tools\desktop-preview.ps1
.\tools\desktop-preview.ps1 -Action Status
.\tools\desktop-preview.ps1 -Action Stop
.\tools\desktop-preview.ps1 -Resolution 1080p -Language uk
```

Use `-NoBrowser` to leave the browser launch to the caller and `-Distribution Ubuntu` to select a nondefault WSL distribution. With `-Port`, pass the same port to Start, Status and Stop. Startup diagnoses failures in `target/bnix/desktop-live/<port>/server.log`. The launcher preserves loopback-only access and leaves WSL forwarding and host network settings untouched.

On Linux or inside WSL, run `bash tools/desktop-preview.sh run 47835 720p en` and open the printed loopback URL. Stop the foreground server with Ctrl+C. The low-level command is `cargo run --locked --release -p xtask -- desktop-live 47835 720p en`. The 1080p profile presents a 1920×1080 frame at 150% of the common logical desktop. Independent native resolution reflow remains a separate acceptance item.

The viewer relays pointer and keyboard input to the Rust session and displays software-composited frames. F2 opens Launcher, F4 opens Control Center, and Escape dismisses a panel. Dock clicks launch or restore applications, including windows on the other workspace. Drag the title bar to move a window, or the lower corner to resize it. Use F6/F7/F8 to snap left, restore, or snap right. Desktop 1 and 2 appear in the top panel. Ctrl+Alt+Left/Right switches workspaces and adding Shift moves the focused window. Control Center also offers these actions.

Files reads a fixture tree, Terminal executes bounded preview commands, Settings applies to the current session, and Store reads explicit fixture metadata. Calculator evaluates typed arithmetic, Text Editor edits UTF-8 and saves within the session, and Task Monitor marks its sample data as a fixture. Welcome, Control Center, notifications and lock operate within the same session.

Export deterministic captures and exercise the live browser transport with these commands.

```sh
cargo run --locked --release -p xtask -- desktop-capture target/bnix/desktop-session
cargo run --locked --release -p xtask -- desktop-capture target/bnix/desktop-session-uk uk
python3 tools/qa/desktop-live-test.py target/release/xtask --evidence target/bnix/desktop-live-test
```

The capture command generates both themes without starting the listener. Its lock-frame clock is labeled as sample data. The transport test replays actual input across separate loopback sessions and verifies host policy errors, theme pixels and frame replay outside the live UTC label. Native screenshot and interaction acceptance require the Ring 3 compositor, display/input providers and application services specified in [M5_DESKTOP_SPEC.md](M5_DESKTOP_SPEC.md).

## Installer and SDK preparation

Create a private directory in Linux or WSL2 to generate a reproducible
64 MiB guided installer GPT fixture.

```bash
scratch=$(mktemp -d)
cargo xtask installer-gpt-fixture "$scratch/guided.raw"
fdisk -l "$scratch/guided.raw"
```

The command creates a new regular file and refuses existing paths. It
validates both GPT copies before writing the protective MBR and metadata for
the aligned EFI and root extents. The root entry uses the Linux filesystem-data
type as a test placeholder. The image contains no filesystem.
See [UEFI 2.11 GPT disk layout](https://uefi.org/specs/UEFI/2.11/05_GUID_Partition_Table_Format.html).

The `boot` profile creates a 128 MiB image with a 64 MiB EFI partition at
LBA 2048 (512-byte sectors) and an empty 60 MiB root extent. Prepare standalone
disposable boot media on Linux or WSL2 with Python 3 and `mtools` installed.

```bash
cargo xtask fetch
cargo xtask image
cargo build --locked --release -p xtask
media=$(mktemp -d)
bash tools/installer/prepare-boot-fixture.sh target/release/xtask target/bnix/normal/iso "$media/boot.raw"
```

The preparation tool stages the image in the destination directory and runs
the same readback command available for an existing prepared fixture.

```bash
python3 tools/installer/verify-boot-fixture.py target/release/xtask target/bnix/normal/iso "$media/boot.raw"
python3 tools/installer/test-verify-boot-fixture.py target/release/xtask target/bnix/normal/iso
```

Readback compares the protective MBR and both GPT metadata regions with the
fixed boot-profile layout from the supplied `xtask`. It then reads the Limine
fallback loader, boot configuration, kernel and initramfs from a bounded copy
of the embedded EFI partition and compares them with the normal boot tree.
Use the verifier on regular media files from this fixture profile. It checks
the fixed layout and the four expected files. The preparation command publishes
the verified image in one operation and refuses any existing destination.
The regression command uses temporary media to check successful readback and
rejection of altered metadata, changed payload bytes, and nonregular inputs.

The readback verifier can export the four fixed EFI copy entries for the
installer model. Diagnostics go to standard error in inventory mode. The
binary report contains the measured lengths and SHA-256 digests of the same
embedded ESP bytes compared with the normal boot tree. It emits no report if
any GPT or payload check fails.

```bash
cargo build --locked -p bnix-installer-model --example efi-inventory
python3 tools/installer/verify-boot-fixture.py --inventory target/release/xtask target/bnix/normal/iso "$media/boot.raw" > "$media/efi-inventory.bin"
target/debug/examples/efi-inventory < "$media/efi-inventory.bin"
python3 tools/installer/test-verify-boot-fixture.py target/release/xtask target/bnix/normal/iso --decoder target/debug/examples/efi-inventory
```

The provisional report begins with the eight ASCII bytes `BNIXEFIV`, a
version byte of `1`, and seven zero bytes. Four 48-byte records follow in
the order shown by `efi-inventory`. Each has a little-endian 64-bit file ID
starting at one, a little-endian 64-bit length, and 32 SHA-256 bytes.
The Rust decoder produces four Base `FileSpec` entries. A later installation
service must establish trusted report provenance and stage those exact bytes
through its inventory and approval checks.

Run the CI helper with QEMU and OVMF installed to verify firmware boot.

```bash
evidence=$(mktemp -d)
bash tools/qa/uefi-disk-boot.sh target/release/xtask target/bnix/normal/iso "$evidence/results"
```

The CI helper uses the same preparation tool and attaches its raw image as a
read-only VirtIO disk in QEMU. The `qemu64` and `max` guests boot under OVMF with
separate firmware variable files, one vCPU and 256 MiB, with no ISO or network
attached. They use the same ordered native shell, IPC, lifecycle and
frame-restoration checks as `cargo xtask test --suite production`. The helper
compares the whole disk digest after both guests stop and removes its disposable
raw image. The evidence directory keeps the preparation log and the guest
serial, QEMU and verdict logs. This profile exercises UEFI fallback boot from
prepared media. Native installer execution, Secure Boot, RootFS formatting
and post-install persistence need their own verification.

`cargo run --locked --release -p xtask -- installer-preview target/bnix/installer-preview` follows explicit fixture events through the shared renderer. It exports review, confirmation, unavailable executor, plan-ready, error, cancellation and Live Mode states in both themes. The model consumes typed fixture metadata in memory.

`bash sdk/rust-cli/stage.sh` builds a static x86-64 ELF and stages a validated package manifest. `cargo xtask sdk-cli-smoke ELF NEW_EVIDENCE_DIR` runs the sample in a private initramfs with the normal kernel under OVMF on `qemu64` and `max`. It checks exact sample output, a native zero exit and restored frames, and leaves the normal image intact. See [the SDK instructions](../sdk/README.md#run-the-cli-sample-in-an-isolated-guest) for the build order and installation boundary.

CI supplies this ELF using the signed catalogue fixture's `export-plan-entry` command. The exporter copies the exact verified root executable from the borrowed plan after every required archive passes. The host fixture then compares that executable against the staged build and publishes it without replacing an existing output. It also checks that a changed payload or a kept release produces no executable output.

`cargo xtask sdk-ui-smoke ELF NEW_EVIDENCE_DIR` uses the same two QEMU
profiles with the freestanding UI SDK binary. Its Ring 3 code checks the
zero-initialized private canvas and literal RGBA values rendered by
the toolkit in light, dark and high contrast. The serial verdict requires
the exact pixel validation line, exit 0 and full frame recovery. The
sample exercises memory rendering without attaching a display service.
See [the UI SDK build](../sdk/ui-components/README.md).
