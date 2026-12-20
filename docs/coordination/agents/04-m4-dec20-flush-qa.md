# M4 RootFlush independent QA handoff, December 20

The current M4 acceptance gate remains open. This record documents independent diagnostics on disposable regular-file images. It does not change the strict interruption verdict or the production driver.

## Baseline and instrumentation

- Exact baseline `fda17bdf3d5ef5b5d00db7f872969c0537825eff`. Fresh source archive passed `cargo xtask doctor` and `python3 tools/qa/virtio_root_crash.py --prepare-dir ...`, both exit zero, on Rust 1.88.0, QEMU/TCG 8.2.2 Debian package `1:8.2.2+ds-0ubuntu1.13` and verified Limine. Its commit ISO SHA-256 is `a3979c1fd6a21d853a1425061c4485252d5a34e659db93d7cefbcedef2c6e390`, reopen ISO `a11b72d7524b5894ac150b1067739b017c63d89bc8079fb8e23127fc85a48f26`, initial image `d4dd348e06bfea73cb35899751fd79c9130ee77f134c3b1dd09c46137251b606`.
- Host diagnostic commit `5f8c47f6e77c82a94001a6c5bff10cc0ba3eb65a` adds opt-in `--timing` to the existing crash harness. It records NBD mutation arrival, real fsync bounds, reply or cut, socket close and launcher observation in separate monotonic-nanosecond JSON files. QEMU trace reports event order and request status. This packaged QEMU trace does not carry timestamps. Three NBD tests passed, including identical logical trace bytes with and without timing on both FLUSH cut boundaries.
- Guest diagnostic commit `08ff0965e1a90de3b6776b5753a3d816e4bf4584` supplies raw guest TSC timestamps and poll count, initial/final used index, observed completion status and terminal result. It retains the original 65,535 iteration limit. Guest-traced ISO SHA-256 values: commit `c9e3bf26d92f967dbd14b31234ea76ae963169d3e4e3ea327b36ac2ff6db0221`, reopen `a4b90303869397c9ebfe33aa6a7b68330fae61a76ad615d94c79f19dbc811173`, same initial image hash as baseline. Host and guest time domains remain separate.

Three ordinary, three host-timed and three guest-and-host-timed independent pairs passed (9/9) at `before-2`, `after-2`, and `before-3`. Every pair had QEMU/NBD 35/0 for the expected failed commit and 33/0 for the read-only restart at generation 12. The full-image oracle expected no changed LBAs for before-2 and only LBA 91 for the other two, with exact restart marker, absence of reopen writes, and unchanged ISO/input hashes. The final guest-and-host observations were:

| Case | Guest polls | Raw TSC delta | Used index | Status | Host fsync |
| --- | ---: | ---: | --- | --- | ---: |
| before-2 | 5,063 | 26,287,237 | 78 to 79 | 1, RequestError | No fsync |
| after-2 | 19,531 | 18,669,416 | 78 to 79 | 1, RequestError | 5.962671 ms |
| before-3 | 7,067 | 19,375,242 | 78 to 79 | 0, Complete | 6.293860 ms |

The differing relationship between TSC delta and number of iterations demonstrates why a fixed iteration count is an unstable elapsed-time budget.

## Controlled delivery-delay experiment

A scratch-only copy of the NBD diagnostic server injected a single bounded delay for ordinal 2 (FLUSH), after completion of actual fsync and the ordinary applied event, before either sending the response or cutting the connection. The delay was measured with the host monotonic clock. The original strict verifier was invoked unchanged: exact guest marker, unforced exit, backend command/apply/reply/cut sequence, full durable image comparison, and separate read-only restart equality. No trace or storage semantics changed.

| Requested delay | Case | Observed delay | Actual fsync | Guest polls | Result |
| ---: | --- | ---: | ---: | ---: | --- |
| 0 ms | after-2 | 0.010031 ms | 10.850451 ms | 15,772 | Pass |
| 0 ms | before-3 | 0.034671 ms | 6.548797 ms | 16,831 | Pass |
| 5 ms | after-2 | 5.142447 ms | 6.475244 ms | 13,062 | Pass |
| 5 ms | before-3 | 5.374519 ms | 6.329070 ms | 19,488 | Pass |
| 10 ms | after-2 | 10.283526 ms | 20.643509 ms | 29,640 | Pass |
| 10 ms | before-3 | 10.681813 ms | 6.629397 ms | 30,252 | Pass |
| 20 ms | after-2 | 20.219039 ms | 6.965529 ms | 60,857 | Pass |
| 20 ms | before-3 | 20.147125 ms | 10.425359 ms | 53,804 | Pass |
| 40 ms | after-2 | Not executed | Not executed | Not executed | QEMU startup failure |
| 40 ms | before-3 | 40.373882 ms | 10.190971 ms | 65,535 | Strict fail |

All eight passes committed the expected error (QEMU/NBD 35/0), reopened read-only (33/0), and showed generation 12 with only LBA 91 changed. The controlled matrix command exited 1 and all three immutable inputs rehashed successfully.

The 40-ms before-3 run produced:

```text
BNIX_VIRTIO_FLUSH_TIMING begin_tsc=9924677303 end_tsc=Some(9983239785) polls=65535 used_start=78 used_last=Some(78) status=None result=Timeout
Root publication: Device { phase: RootFlush, error: Timeout }
QMP=0 QEMU=35 NBD=1
```

The backend trace contained write 1 and its reply, FLUSH 2 applied durable true and its reply, then peer_closed with two mutations. There was no checkpoint write or cut at request 3. QEMU trace confirmed generation of the flush request and its successful completion status 0, while the guest reported no observation of the incremented used index. The controlled host delay is sufficient to trigger the same failure class as CI run 50089124811. It does not identify the trigger in that historical uninstrumented run.

The 40-ms after-2 launch aborted before the guest could issue a request. QEMU log reported incompatible `ui-opengl.so` and `audio-pipewire.so` modules, then `module_load_dso` assertion failure. Launcher recorded exit -6 and no live process at cleanup. QMP helper's deadline expired and NBD recorded zero mutations. No guest serial file existed. This is a failed infrastructure attempt separate from FLUSH behavior.

## Evidence availability and environment change

The raw baseline and diagnostic work was initially saved in `/tmp/bnix-qm4.RS09hS`, and the delay matrix in `/tmp/bnix-qdelay.ar7RsR`. Immediately after the matrix, the package query returned QEMU `1:8.2.2+ds-0ubuntu1.16`; both `qemu-system-x86` and `qemu-system-gui` reported that version. The first host doctor had reported `.13`. All previous `/tmp/bnix*` directories disappeared, including those independent evidence and captured media roots. The additional after-2 retry aborted before running because its scratch source path no longer existed. The cause of the package transition and removal was not established, and QA made no host package or configuration changes.

The numeric observations above were copied from the direct command output before losing the scratch files. Complete raw serial/QMP/NBD and QEMU trace artifacts from that run must be regenerated. Future runs copy result and per-case logs into the Windows worktree's ignored `target/qa/dec20-evidence` directory before any additional experiment.

## Independent Q651 format check

Exact `68dfba87f002e9ad3bc5226ef19adee7e36b63f8` passed 59 `bnix-rootfs` locked offline unit tests and strict freestanding Clippy, both exit zero. Current logs:

- `target/qa/dec20-evidence/rootfs-tests.log`, SHA-256 `3a9e445d2bdd0d95da9b408110f64b973691eb2bd6fba7417a3121ff9e4bd038`.
- `target/qa/dec20-evidence/freestanding.log`, SHA-256 `b5417c90cbc4a87d433155d6853f497a215d6c208585b1fb901dbfe7232f24cd`.

The portable decoder recognizes checkpoint v1, computes independent Castagnoli CRC-32C over the full root sector, retains IEEE for header and typed metadata, rejects both legacy records, and refuses mutation for an ambiguous alternate v0. A test reproduces the same-layout IEEE residue and verifies v1 refuses the alternate root and recovers the intact older checkpoint. The real Q651 eight-pair native run was performed by Platform. QA did not repeat it after the scratch removal. Production mounting and arbitrary corruption/physical power-loss guarantees remain separate.

## Ordered next action

Use the lead's next exact calibrated-clock or bounded elapsed-time deadline candidate, with fresh verified ISO inputs after the QEMU environment change. Review monotonic source qualification, calibration bounds, arithmetic overflow and wrap, behavior when the clock is unavailable, queue ownership on timeout, and ordinary I/O completion. Re-run before-3 and after-2 with ordinary and controlled 40-ms diagnostic delivery cases, keeping identical failure/byte/reopen rules. Record strict pass/failure outcomes and independent timing evidence. Keep version-one CRC and timing experiments separate until their exact integrated suite passes.

## Calibrated deadline candidate verification

Exact `4ab8a58bc0d3a94ede8c2afa2fabfa78e7c8ad1c` passed an independent clean-source doctor and native positive fixture preparation, exit zero, under the now-consistent QEMU 8.2.2 Debian package `1:8.2.2+ds-0ubuntu1.16`. The fixture has checkpoint v1. The separately built trace media were:

| Input | SHA-256 |
| --- | --- |
| commit ISO | `3cf42bf244a299e3f8cedb02e7e8c09d0697f8d94daff603908b7b8574d0f91e` |
| read-only reopen ISO | `cea614afd21643882444293c645a40dbaa9f484cb6cf8d47862d2addad915540` |
| initial raw image | `76ee255358bfd56351692fcffdd4058ad18ef624e988537d79f4f41803e2f995` |

The isolated BSP fixture calibrates a raw TSC clock using two PIT channel 2 mode-zero intervals of approximately 10 ms. It requires an idle gate/speaker, interrupts disabled, plausible agreeing samples, TSC support and monotonic observations. It uses the smaller sample multiplied by 25, checked absolute deadline arithmetic, and a finite poll watchdog for a stalled clock. Only the FLUSH transport opts into the elapsed deadline. Read and write waits retain their existing iteration limits. Completion before or at the first nonempty poll takes priority over an elapsed deadline check in this candidate. This permits a valid completion first observed after host descheduling across the deadline. It does not establish a strict completion-observation timestamp bound. PIT channel ownership and port writes are limited to the controlled VM fixture.

The scratch-only delay experiment again inserted delay after fsync of mutation two and before its reply or planned cut, preserving all logical verifier rules. The root environment did not change during these cases.

| Requested delay | Boundary | Observed delay | Real fsync | Guest polls | Strict result |
| ---: | --- | ---: | ---: | ---: | --- |
| 0 ms | after-2 | 0.020314 ms | 5.858746 ms | 17,756 | Pass |
| 0 ms | before-3 | 0.009352 ms | 7.665038 ms | 15,739 | Pass |
| 40 ms | after-2 | 42.021001 ms | 7.197045 ms | 96,618 | Pass |
| 40 ms | before-3 | 40.311721 ms | 5.415388 ms | 107,650 | Pass |
| 300 ms | after-2 | 300.136434 ms | 6.603427 ms | 471,709 | Timeout, strict failure |
| 300 ms | before-3 | 301.092347 ms | 5.858115 ms | 565,666 | Timeout, strict failure |

The four successful strict pairs produced expected guest/backend exits 35/0 and 33/0, exact recovered generation 12, and only LBA 91 changed. The test observed valid completion with the 40 ms injected delay despite more observations than the original 65,535 limit. The 300 ms after-2 guest expired with a calibrated budget of 602,983,775 raw TSC ticks, a measured notify-to-terminal delta of 601,875,744 ticks, used index 78 unchanged and no status. NBD exited 0, QEMU exited 35, and strict cut checking failed because the guest reported Timeout rather than the required RootFlush Request(Io). At 300 ms before-3, the budget was 602,232,725 ticks, observed delta 600,388,250, used index 78 unchanged and status absent. QEMU exited 35 and NBD exited 1 because no request/cut three occurred. Neither deliberately timed-out run attempted a reopen. Both failed durable images matched the independent pre-checkpoint byte oracle exactly with only LBA 91 changed, SHA-256 `401370bdc67c37c9b8376c0b4dca55e5157a0ef8380fbfa77f59311457f9bccb`. No checkpoint write was requested.

The diagnostic experiment explicitly classifies four strict passes and two strict failures with the two expected timeout signatures. Its own summary exits zero to indicate that the experiment observed this expected classification and verified unchanged inputs. It is not a passing six-case crash matrix or changed acceptance criteria.

The persistent Windows worktree evidence is under `target/qa/dec20-scratch-clock/`, including exact input files and hashes, separate per-case serial/NBD/QMP/QEMU timing traces, the scratch injection and driver scripts, and `controlled-result.log` (SHA-256 `e88234575768654adac9dc3808844cc05d6ef1dd4746a7de657ef3f8364a6a99`). The actual diagnostic logs survived in the Windows worktree.

### Isolated display verification

The same clean integration source independently ran `cargo xtask test --suite display`, exit zero. All six QEMU guests exited 33 on `qemu64` and `max`, 256 MiB, one vCPU:

- 1280 × 720 and 1920 × 1080 each produced `BNIX_DISPLAY_PAGING headless=0` with exact dimensions, `rw=1 nx=1 uc=1 user=0 guards=2 readback=1`.
- Both headless guests emitted `BNIX_DISPLAY_PAGING headless=1 mapped=0`.
- All six emitted `BNIX_BOOT_OK`.

The aperture path checks 32-bit RGB format, distinct fields, aligned pitch, checked dimensions/span, a complete bounded page envelope inside one disjoint framebuffer-type region, absence of direct mapping aliases, exact UC/PAT permission bits, supervisor access and both guard pages. It verifies the first and last visible pixel through aligned volatile access and restores the saved values. The headless path proves the aperture is absent. This is a VM-only test of the kernel mapping and readback, not native Ring 3 display, production aperture ownership or authenticated input. Persistent `display.log` SHA-256 is `b0c785881ef98d9e67c40dcd045166a8f98acc5507b276f524e15775fe0e855c`, with all six serial files alongside it.

### Complete v1 interruption regression

The original `4ab8a58` crash harness was replayed with the same exact persisted fixture and `--timing`, without delay injection. All eight strict commit/read-only-restart pairs passed, exit zero. Every commit exited QEMU 35 and every separate reopen exited 33. The harness checked exact NBD operation/apply/reply/cut sequences, failure phase and guest I/O status, durable full-image bytes and the read-only reopen oracle. Seven cases recovered generation 12 (before-1, before-2 and after-1 unchanged, remaining cases LBA 91 only). After-4 recovered generation 13 with only LBAs 64 and 91 changed. All three original hashes verified unchanged.

An initial matrix preparation stopped before QEMU because the former WSL temporary directory had disappeared again. The repeat restored the exact verified inputs from the Windows evidence directory and extracted the unmodified harness files directly from the original `4ab8a58` Git archive. All 16 process result records and per-guest serial, NBD, QMP and QEMU trace evidence are persisted in `target/qa/dec20-scratch-clock/full-matrix-replay/`. The summary `full-result.log` has SHA-256 `0128863fa0925b01b2c64e998101d7e51cb30c5d82797d15f97a34cd4c917433`, and `full-rehash.log` has SHA-256 `ee1550637ad33c912d2f1ebf17f8ab2394b42d9736e94d247ac5509cc3f356c0`. This is measured evidence for the controlled fixture deadline and checkpoint v1 in the exact candidate. The production M4 gate remains subject to its remaining integration requirements.

## Combined AP, ordinary production and native namespace regression

The independent clean-source archive at `4d96389f425c5571432913ff211adf1b5844e917` passed the exact three-workspace lock check with `bash tools/qa/check-lock.sh`, followed by `cargo xtask doctor` (both exit zero). It used pinned Rust 1.88.0, QEMU 8.2.2 package `1:8.2.2+ds-0ubuntu1.16`, q35/TCG, verified Limine, OVMF and fresh regular-file virtual images only.

| Command | Actual result |
| --- | --- |
| `cargo xtask test --suite ap-stress` | Exit 0, all six guests exit 33 for qemu64/max and 2/4/8 vCPUs. |
| `cargo xtask test --suite ap-owner` | Exit 0, all six guests exit 33 for qemu64/max and 2/4/8 vCPUs. |
| `cargo xtask test --suite ap-wake` | Exit 0, all six guests exit 33 for qemu64/max and 2/4/8 vCPUs. |
| `cargo xtask test --suite production` | Exit 0, both ordinary 256 MiB, one-vCPU guests reached the required serial verdict. Host then stopped both. |
| `cargo xtask test --suite virtio-namespace-edit` | Exit 0, four commit/reopen guests exit 33 for rename and unlink. |

Both actual eight-vCPU stress logs give `aps=7 ipis=7 jobs=14 tls=isolated fpu=isolated roots=restored frames=restored`. Both eight-vCPU owner logs give `ap=1 grants=2 claims=2 wrong=2 wrong_ap=1 duplicate=2 runs=2 retained=1 frames=restored`. Both eight-vCPU wake logs give `aps=7 rounds=2 requests=14 wakes=14 acks=14 if=masked`. These are isolated VM profile results, with an ordinary BSP production owner still in use.

Both ordinary shells handled the complete 54-byte interactive console input, a successful archive read and rejected missing path, delivered the 13-byte boot IPC and reaped the native child with status 23. The scheduler and init frame recovery markers and `BNIX_BOOT_OK` were present. The actual normal ISO SHA-256 is `53207988cc5149b53d900b1fe180300406b5d54f8da2fb5d7417c73bf9bc6b9f`. The host ended the ready guests in 6.36 s (qemu64) and 5.06 s (max).

For native namespace rename, both profiles reported current checkpoint generation 13 at root LBA 15, preserved previous generation 12 at root LBA 8, and the 600-byte payload. Commit performed 3 writes and 2 flushes. Reopen performed zero writes and flushes. Unlink obtained generation 13 at root LBA 16, preserved the same preceding checkpoint, performed 4 writes and 2 flushes, then reopened with zero writes and flushes. Both pairs had exact old-tree checks, successful device status, bus-master and memory decode disabled and restored BAR, MMIO and frame ownership markers. The host runner's `verify_committed` compares the entire disposable disk to its byte oracle after each commit and again after the read-only reopen of the same image. These are fixed namespace fixtures rather than authorization for writable production mounting.

The persistent Windows worktree evidence directory is `target/qa/4d96389-evidence/`. All suite logs and corresponding serial files were copied there after each suite. SHA-256 values:

- `suites.log` `d7b42ee37b7d3f47325c56f132b19a654e981b8df3250ab49143260c5b449c06`
- `ap-stress.log` `a975b85efd8a4f7193f1ca055ba96d4f89c169e8d4c1c036ca93dc8133c7016c`
- `ap-owner.log` `bed63092244fdd78f49edd877b315e70a5bc8fbc15a9eaac9ef37fb7478e4cc4`
- `ap-wake.log` `8676f31591d3914e8d67fed12772b4f6a451fbcf116e2309340eba3a90a67ec9`
- `production.log` `1aedee9a0643dc444999fe20100a7e9f773af3b24abfcb072729941c11e36c50`
- `virtio-namespace-edit.log` `4ed101eb7b6a3db011358e6073d00136082a32b78ec2f7fa84012957b226a220`

No failures occurred in these five requested commands. The remaining M4 acceptance work includes ordinary concurrent native task placement, allocator and IPC stress, persistent VFS operations and physical hardware qualification.

## Combined live ACPI and ordinary PCI evidence

Exact integration `23fa97b3c0f20840a9e6f9fae9a96c55cbdf715a` passed the exact three-workspace lock checks in two independent clean WSL Git archives, one under a normal directory path and the other under a path containing spaces. Both `cargo xtask image` commands exited zero with separate build outputs and verified Limine assets. The resulting hashes and byte comparisons matched:

| Artifact | SHA-256 |
| --- | --- |
| Ordinary ISO | `0b97a34d534d75cc1defe50db035aee50cf3de4d2f59c1f508d8b6b4f2cb937c` |
| Kernel ELF | `94ab162c666e44d9bebffd68112b6ee5e37540548e72c109d0f11e4e27677aa5` |
| Initramfs | `957a29abca417d7499a0372d956f141f68aaa9683ec1233d195ae74a67c68693` |

All three `cmp` comparisons succeeded. Both copies and manifests are retained in the Windows QA worktree `target/qa/23fa97b-evidence/{first,second}/`.

The exact normal profile `cargo xtask test --suite production` passed eight guests (qemu64 and max, each at 1, 2, 4 and 8 vCPUs) with exit zero and host stopping after the complete serial verdict. All eight guests emitted the bounded PCI inventory `outcome=ready buses=1 storage=1 config_writes=0 selector_restored=1`, with the observed storage controller `00:1f.2`, vendor/device `8086:2922`, command `0007`, and `kernel_owned=0`. The MADT reported the exact corresponding CPU count, one I/O APIC, LAPIC `0xfee00000`, `ro=1 nx=1 denied=2 routes=unchanged`, and all emitted `BNIX_BOOT_OK`. This confirms topology discovery on the tested QEMU platform. It does not establish ordinary AP process scheduling, device ownership, native storage mounts, or firmware interrupt routing.

ACPI source review verified that the boot memory map first checks full endpoints for integer overflow and physical bounds. The ACPI copy authority is restricted to disjoint, page-aligned reclaimable type-2 memory, at most 32 ranges and 4 MiB. The active kernel root and exact read-only supervisor NX leaves are checked before every copy. The root table is bounded at 256 entries, and the MADT at 64 KiB. Copied tables are checksummed before parsing, the two invalid-copy probes preserve sentinel bytes, and the enabled CPU list matches the boot CPU set. I/O APIC record addresses are checked for alignment and physical extent. Their unique ownership and interrupt/GSI coverage are still separate prerequisites to installing routes.

PCI source review verified the q35 and TCG identity checks and sole bootstrap BSP/IF exclusion before AP release. The mechanism writes only the selector, reads configuration data, and restores and verifies the exact previous selector. Bounded bus/depth/storage counts, disjoint child routes and stable storage IDs are checked before emitting observations. The firmware command register is reported rather than changed. No configuration write, driver attachment or DMA access is inferred from the inventory.

Durable Windows evidence includes `target/qa/23fa97b-evidence/repro-result.log` (SHA-256 `f67a69f166ad352e0210a68b2cb0bd57871b74ac44becb3f505230f40ab086a5`), `production.log` (SHA-256 `e7cdcfc0308912b66b269292dd412eca95c6afdc13dec0d6c2d01d6950066599`), both lock/build logs and the eight individual serial files. No other native suites were duplicated by independent QA for this revision.

## Scoped Ring 3 persistent VFS bridge

Independent QA rebuilt exact `7e415e2f3ee4358f9130600a39362c8535ae7a6f` from a clean WSL2 archive with Rust 1.88.0, QEMU 8.2.2 and verified existing Limine inputs. The commands `cargo xtask doctor`, `cargo metadata --locked --offline --format-version 1`, `cargo xtask test --suite virtio-inventory`, `cargo xtask test --suite vfs`, and `cargo xtask test --suite production` each exited zero. All 12 guest scenarios passed.

The inventory matched guest exited through QEMU status 33 in 3.72 seconds and emitted:

```text
BNIX_PERSISTENT_VFS_OK processes=3 roots=distinct file_returns=11 fd_isolation=1 bad_destinations=2 denied=1 denied_reads=0 cursor=unchanged data=verified seek=verified eof=verified retired=3 frames=restored
BNIX_PERSISTENT_VFS_DATA reads=2 exact=1
```

The alias guest exited 33 in 4.52 seconds after reporting the exact overlap at partition-relative blocks 1700..1702 with zero data reads. It emitted no persistent process marker. Both guests verified reset, BME and MEM disabled, restored BARs, revoked MMIO and full frame recovery. Both disposable raw images passed the complete byte-for-byte comparison with their pristine fixture. The final raw hashes are retained in `readonly-media.sha256`.

Source review confirms current scheduler PID ownership, captured canonical names and complete writable user ranges before backend dispatch, private descriptor tables, checked seek arithmetic, no cursor advance on transfer failure, and owner retirement before root teardown and exit publication. The upper-half MMIO branch borrowed by the process roots retains supervisor-only mappings. All process roots are destroyed before device reset and lease revocation. The denied root lookup and invalid-pointer preflight cannot issue backend I/O. The fixture remains a single-BSP read-only mount of a fixed virtual volume, with three registered workers and an inert init task. General mount discovery, production storage integration and generalized exceptional teardown remain open.

The old initramfs VFS profile passed both CPU models with QEMU exit 33, exact 16 file returns, isolated descriptors and restored frames. All eight ordinary production profiles (qemu64 and max, 1/2/4/8 vCPUs each) passed the live serial verdict and were stopped by the host. No persistent probe marker appeared in the ordinary logs. The normal ISO SHA-256 is `e536907206d59a694c47ed63a67d9a2b8374e0573fa538e5259c9ca5d28a0a9d`.

Durable evidence is in the independent Windows QA worktree `target/qa/7e415e2-evidence/` (command results, per-guest serial logs, ISO and media hashes). The tested source archive is retained alongside it.

## Published mutable-file interruption matrices

Independent QA tested published `711e37dce558835f5f0ec78534c0bed177372ac2` from a fresh WSL2 Git archive (SHA-256 `a92a0eb050ea408f7d94e961d52e6958d5f5ed70eab800e469426258fea98561`) with pinned Rust 1.88.0, QEMU 8.2.2 and Python 3.12.3. The root and both SDK workspace lock checks in `bash tools/qa/check-lock.sh` and `cargo xtask doctor` exited zero.

For each of `replacement` and `create`, the command `python3 tools/qa/virtio_file_crash.py --profile PROFILE --prepare-dir NEW_MEDIA` passed. The replacement preparation ran three healthy guests (commit, reopen, full). The creation preparation ran six healthy guests (rename, unlink and create, each commit and reopen). All nine ended with QEMU status 33. The independently constructed version-one publication matched each complete healthy final regular-file image.

The command `python3 tools/qa/virtio_file_crash.py --profile PROFILE --commit-iso NEW_MEDIA/commit.iso --reopen-iso NEW_MEDIA/reopen.iso --initial NEW_MEDIA/initial.raw --published NEW_MEDIA/published.raw --run-dir NEW_MATRIX` then passed for both profiles. All 30 interrupted guests returned status 35 with the exact native operation phase and request I/O error. All 30 separately launched read-only recovery guests returned status 33, verified the selected snapshot and file contents, issued no mutation and produced the exact expected durable image. Every NBD process exited zero. Each whole input image and both captured ISOs retained their SHA-256 before and after the corresponding matrix.

| Profile | Cases | Generation 12, original | Generation 12, staged LBAs | Generation 13, published LBAs |
| --- | --- | --- | --- | --- |
| Replacement | 16 | 11 | 4 (78 through 82) | 1 (64, 78 through 82) |
| Empty-file creation | 14 | 9 | 4 (78 through 81) | 1 (64, 78 through 81) |

Replacement first retains the staged allocations after flush request 6. Empty-file creation first retains its staged allocations after flush request 5. Only the cut after the last flush selects generation 13. The previous snapshot remains readable throughout. No unexpected failures occurred. These are actual guest operations against fresh regular-file virtual media through a deterministic staged NBD model. Native production mounting and physical power-loss qualification remain open.

| Artifact | SHA-256 |
| --- | --- |
| Common pristine image | `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8` |
| Replacement commit ISO | `8c63f93246a39e5945e61722790aa891d125d890f266ec46a385b3b98a2d6a6c` |
| Replacement reopen ISO | `9ef62825d434d8afa31c1e9dfc6be48db413094dfe9a133333f97c17e1d0603d` |
| Replacement published image | `2c8fa49f8927224fd1b2c84a375f4d286e41db5a901e1af1a99cc11fa69dc574` |
| Replacement matrix log | `55dd27b2babef27d958f2f4d3324847036a53cb38a22d3d6804fba05be70cc2e` |
| Replacement transcript tar | `98def21b76550dd7cea2708318c4ad71f390bd012e0a4e301da9613ef584f466` |
| Creation commit ISO | `9127d0d05469007ba5ee88432896c6488cdd3e22b8ef3cbfbc3a999a4ada8a60` |
| Creation reopen ISO | `af8014c497cf0cff85a40e8f954fc338c12baeac3df99f294af2621edbcda20a` |
| Creation published image | `3691ccfe7e261a88394e614d380aa2ce5df5c9c8ebff0217141319c772ee0f28` |
| Creation matrix log | `94a0e9fab1808424f22b0736dc21f19e29a8c1dc3300f2e8a28c3690d80e82aa` |
| Creation transcript tar | `938e2a93115182d22b85000670e69e87c1e714059f52093594141c1d284bf5b4` |

The Windows QA worktree `target/qa/711e37d-evidence/` contains all command statuses, media manifests before and after replay, healthy preparation logs and both full transcript archives. The source archive remains in `target/qa/711e37d.tar`. The experiment did not change shared code, guest deadlines, the strict verdict or any host disk settings.

## Integrated assembly regression and ordinary shell supervision

Independent QA rebuilt exact `50559e4315f1530cde833fd4239f56a54393a7ec` from a fresh WSL2 ext4 Git archive with SHA-256 `110515867c65ded39f1469c6bd40c0e156d951441890748de8749c089bf1ffe5`, Rust 1.88.0 and QEMU 8.2.2. The three-workspace lock check and doctor exited zero. All four focused QEMU suite commands exited zero. Fourteen individual guest scenarios passed.

| Command | Guest cases | Exit evidence | ISO SHA-256 |
| --- | --- | --- | --- |
| `cargo xtask test --suite nested-syscall` | qemu64, max | QEMU 33 both | `50bb6f36f308af1bb33dbc60c44548a03aa083323f1a4094b2688285f6470b27` |
| `cargo xtask test --suite extended-state` | qemu64, max | QEMU 33 both | `73aa2c7c61fd29770cd53302aa7a73b1c10df739c92e0dd5eaf6c6f805a7518d` |
| `cargo xtask test --suite supervision` | qemu64, max | Host stopped after exact boot verdict | `6c0fd06071243a184fb81bb3f5240a221dae467698c8e044f2cd864bd8f77874` |
| `cargo xtask test --suite production` | qemu64 and max, 1/2/4/8 vCPUs each | Host stopped after exact boot verdict | `af5330f1abd640472b0e23bd1abf8ae63f521080d3bcf9fa03a914832c88dedf` |

The earlier assembly collision did not recur. Commit `27fa0a3` prefixes the persistent VFS assembly file's macros and named local labels. Neither mandatory profile shares those names. Both nested-syscall guests emitted `BNIX_NESTED_SYSCALL_OK` with two IRQs, kernel CS 0x8, RSP0, preserved CR3 and registers, IF masked, AC clear and exact free-frame restoration (53123 on qemu64 and 54149 on max). Both extended-state guests emitted `BNIX_EXTENDED_OK` with isolated x87, SSE and TLS state, preserved syscall state, one expected user fault and two sibling completions. FSGSBASE correctly differed between the CPU models. Both restored their exact free-frame baselines.

The supervision tests use the ordinary kernel and init with the shell command enabled only by a private feature and separate cargo output tree. On each CPU model, the ordered serial transcript showed an authorized 13-byte IPC, original blocked session, one actual CPL3 invalid opcode at RIP 0x410646 (vector 6, CS 0x23, error 0), init reaping the fault and restarting, a fresh authorized IPC and blocked session, and replacement exit status 23. Both reported two spawned and reaped children, two parked waits, 20 UART reads/bytes, three scheduler tasks, restored frames and `BNIX_BOOT_OK`. The test runner stopped each successful live guest, as designed. The ordinary eight production boots all completed their normal child exit 23 and boot verdict without exception diagnostics.

The ordinary and private shell ELF hashes differed (ordinary `9fe37e7c4c44c3519147d597e9e4cfa5ac72dbff1718caed18c511bfdb47a74d`, private `55382f892efc62261840df61b26d0ac4ecab145f3bd2a557b3dc4d356923b7d1`). The optional literal string diagnostic returned 1 because neither optimized ELF contains the full literal; this diagnostic provides no binary exclusion proof. Source feature gating, separate build paths and positive fault guest evidence establish the tested scope. A repeated-fault budget-exhaustion guest has not been independently launched. The source contains the bounded two-attempt loop and failure exit.

Durable evidence is under the Windows QA worktree `target/qa/50559e4-evidence/`, including all individual serial/QEMU logs, command statuses and ISO hashes. Suite log hashes:

- Nested syscall: `ca2a5ed2e3442b9dfe73b31b8ab1d7d8621872b99c204d1b2f7f86ac238ca0d8`
- Extended state: `b5dc36cc15a0fd5c20e6d49a157af7af50aa028e2aa1dbfb996991ca8d491903`
- Supervision: `3a24b110c71e4564615d80f9a63d12d68a19f533e4ab5a03cc680fff480a5e8e`
- Production: `3b74394a7eba0a7eb993ddf7735d6421466be9c4377bfbda60025084159ac893`

## High memory, clean-source reproduction and hardware ownership review

Additional independent checks of exact `50559e4315f1530cde833fd4239f56a54393a7ec` used the same verified Git archive. `cargo xtask test --suite memory-high` exited zero. A real 6144 MiB QEMU guest returned status 33 in 4.10 seconds and emitted `BNIX_PMM_HIGH phys=0x100001000 readback=0xface4badf00dcafe`. This is a physical frame above the 4 GiB boundary with checked readback. The exact memory-profile ISO SHA-256 is `7e7eae733306028cf5c2f9a49ec8ea08bb1c6d2553a9d9bedcf439a7db119172`.

Two fresh independent ext4 source archives, one inside a directory named `second source`, each passed the three-workspace offline lock verifier and `cargo xtask image`. Each used a separate Cargo target and verified pinned boot assets. All three output comparisons with `cmp` passed, with these identical SHA-256 digests:

| Artifact | SHA-256 |
| --- | --- |
| Ordinary ISO | `af5330f1abd640472b0e23bd1abf8ae63f521080d3bcf9fa03a914832c88dedf` |
| Initramfs | `7b21e0d81e2958bbcf7370618e015685b6e035e88a8d8a6c4e8c4f605f42c311` |
| Kernel ELF | `b7bb6d6b2a48ed6243972a5fad3ce592f1566e2227cd6eb09f434e0386bad708` |

Both complete artifact sets, build logs and manifests are preserved under the Windows QA worktree `target/qa/50559e4-hardware-evidence/{first,second}/`. The memory suite's actual output directory is `target/bnix/memory`, and its exact serial/QEMU logs are preserved under the same evidence root.

Using a read-only copy of the kernel specialist's inspected `no-pat.py` test harness in the independent first build directory, two actual QEMU guests with `qemu64,-pat` and 1 or 2 vCPUs passed the ordered ordinary shell verdict. Both reported `BNIX_LAPIC_MAPPING_UNAVAILABLE xAPIC, MSR or PAT unavailable` and `BNIX_LAPIC_AUTHORITY_UNAVAILABLE MADT and hardware xAPIC mapping disagree`. Neither emitted successful LAPIC authority. The ordinary AP registration, CLI, child exit 23, frame restoration and boot verdict completed. The host intentionally stopped each successful guest. The copied harness and exact transcripts are preserved in the hardware evidence directory.

Independent K-429 review confirmed disjoint owner, generation and phase fields, exact atomic claim and retirement, release/acquire publication and duplicate or wrong-owner rejection. The BSP publishes only static dense CPU slots. An AP must match its current hardware ID, loaded registered GDT, TSS selector and guarded RSP0 before writing its private scratch. Registration verifies unchanged STAR, LSTAR, FMASK and EFER after installing KERNEL_GS_BASE. Ordinary user entry remains BSP-only.

K-430 checks CPUID APIC, MSR and PAT before relevant MSR reads, then exact enabled classic xAPIC mode, physical address and width, strong UC PAT slot 3, whole-page memory-map exclusion and existing direct/virtual mapping absence. The permanent leaf is supervisor RW/NX/UC. Framebuffer pages must be explicitly type 7 and scoped MMIO policy excludes the permanent hardware page, so these mapping paths cannot introduce a second alias. Firmware observation requires the final masked kernel root, strict MADT candidate, exact CPU set and hardware base agreement from every registered CPU. The ordinary path issues no LAPIC MMIO register accesses and grants no interrupt routing. No blocker was found in this scope. Existing boot topology requires classic xAPIC. An unsupported x2APIC boot is outside the verified no-PAT fallback. General AP timers, user scheduling and interrupt routing remain open.

## Ordinary AP timer and attributable native faults

Review of exact `1647f7d4c20c0d200ad14df5416858484b24c6b8` confirmed that the new CANCELLED phase can consume only an exact READY grant of the same owner and generation. It cannot claim, retire or admit a successor. The BSP releases the generation only after publishing all AP grants. A failed publication cancels its preceding unclaimed grants, and an AP timeout before resolution requires exact cancellation by the BSP before continuing.

The pinned Rust 1.88.0 independent test wrapper compiled the exact control module with `rustc --test --edition=2024 -D warnings` and passed all three built-in tests. A separate disposable wrapper raced the same claim and cancel from two barrier-synchronized host threads for 256 iterations. Exactly one won each time. A claimed queue could retire, and a canceled queue could neither run, retire nor publish its successor. All four wrapper tests passed. The reproducer and logs are in `target/qa/1647f7d-evidence/`.

The timer owner checks the local registry identity, exact running generation, PAT, hardware base, masked kernel root and guarded supervisor stack. The immutable private AP IDT is installed before release. The IRQ path validates the complete five-word CPL0 hardware frame, CS and SS, saved IF and AC, exact resume instruction, one in-service interrupt and the local guarded stack. It masks the timer before verifying EOI. Success requires pending/in-service queues empty and restored local register masks and IF. On an unavailable outcome a permanently parked AP may still retain a pending local interrupt if an earlier check failed. General future AP activation must explicitly revalidate or drain it before admitting interrupts or user scheduling. The current unavailable verdict grants no successful timer authority.

Independent QA built exact `f181a8cb77be122dbe194df3f2982946ffbd5b0f` from a fresh ext4 Git archive (SHA-256 `3d4de71317f207a197cb415df9dbd77a179c45d0c99d9656233ab401cf8ca9cb`). The root and both SDK lock checks and doctor passed. All five requested suite commands exited zero, with 26 successful real guests:

| Suite | Guests | Verified outcome |
| --- | --- | --- |
| `production` | 8 qemu64/max at 1/2/4/8 vCPUs | Host stops after boot verdict, one-vCPU skip and exact 1/3/7 guarded AP timer deliveries and EOIs at 2/4/8 vCPUs |
| `apic-refusal` | 4 qemu64,-pat at 1/2/4/8 vCPUs | Host stops after boot verdict, mapping/authority unavailable and timer skip |
| `ap-native-ud` | 6 qemu64/max at 2/4/8 vCPUs | QEMU 33, vector 6, error 0x0, CR2 0x0 |
| `ap-native-pf` | 6 qemu64/max at 2/4/8 vCPUs | QEMU 33, vector 14, error 0x4, CR2 0x0 |
| `supervision` | 2 qemu64/max | Host stops after real child fault, fresh replacement session, two reaps and final boot verdict |

Both AP exception profiles report one participating AP, two tasks, one attributable fault, healthy successor exit 29, two generations, restored frames and masked IRQs. The exact scope validates the shared exception entry and isolated AP execution. General ordinary AP user dispatch or multi-AP native process scheduling is still open.

The scoped mounted RootFS adapter was independently reviewed during integration. A scheduler-selected live PID owns one eight-slot descriptor namespace shared between the archive and persistent backends. It performs full writable user-span preflight before reading, preserves cursors on failure, binds fixed credentials to the boot init and its allowlisted shell children, and clears descriptor ownership before successful terminal publication. The failed-boot path drops remaining service owners after process-root shutdown. The explicit boot callback preserves even a failed native init result, avoiding a duplicate fallback launch. The PCI guard requires masked access for each transaction and mapped VirtIO accesses require the owning kernel root with IF clear. The repaired Q35 route admits the observed secondary bus and at most one reserved subordinate bus, scans every routed device/function before insertion and after attachment, and rechecks route/window and endpoint identity. The runner demands the exact measured route 01..02, an independently computed 600-byte binary payload exactly once in the stock shell's raw serial stream, native file-owner retirement, and unchanged entire disposable media. The separate storage suite was assigned to the platform and integration owners and was not rerun by this independent pass.

Windows QA evidence is under `target/qa/f181a8c-evidence/`. The exact ordinary ISO SHA-256 is `1d67b76c2b42ef32a2c274d84e4b9d607d5414bcdf8802be0883bd1392e268c0`. The per-suite log hashes are:

- Production: `bf694e8618146d80c0edbedc5a3e32e9ae4e667b9c3a90d0a6669f4846d2e163`
- APIC refusal: `8b95a8239f2db63f5fd38384c615fe70a81bd89a6897d08b28a45cc92f8b05ab`
- AP invalid opcode: `fd902d5079aa96bea6649957ca344c2ae7e2e894079748d75b221565c183a442`
- AP page fault: `95e345a25aa61fa0b02963ac7cc7ce2761912e3367de7ed1ebd02daceeeb9d69`
- Supervision: `47b8485ac7dca6c09abd9def43ffa9646809e3ff8888e83930be6e2545559a29`

## Native mounted descriptor lifecycle and private command exclusion

Independent QA tested exact `ae128cf5f4ce8583740e392b0da9bd5442f08388` in a fresh WSL2 ext4 archive (SHA-256 `8dba3d761706c92a3ade31ff854f954c3a4d7beb563c6a23a6e8e80eb33087e3`) with Rust 1.88.0 and QEMU 8.2.2. The root and both SDK workspace lock checks and doctor passed. The root lock change adds the existing optional ABI dependency of the privately featured shell.

The `storage-lifecycle` suite passed both qemu64 and max real guests. The first stock-compatible private-feature shell opened eight mixed archive and persistent descriptors, rejected overflow of either backend with -24, verified independent cursors, crossed the sector boundary, rejected a supervisor destination with -14 without cursor movement, checked EOF and untouched tail bytes, closed one descriptor and rejected its stale numeric handle with -9, and reopened the same slot. It left eight live handles before a real CPL3 invalid opcode at RIP 0x410c3c. Init reaped it and restarted the shell. The fresh process rejected every prior descriptor with -9 before opening its own fresh eight handles, read verified bytes, then closed every handle and repeated the stale checks. Both guests reported:

```text
BNIX_STORAGE_NATIVE_FILES owners=2 retired=2 archive_opens=8 persistent_opens=9 persistent_read_bytes=38 retired_open=8 descriptors=0
```

The exact aggregate count of eight open handles is computed by the kernel from the live handle table before successful owner removal. Both guests emitted one fault-ready and one fresh-success marker, exactly one user exception, two reaped children, 26 UART bytes, restored frames and complete transport cleanup before `BNIX_BOOT_OK`. Both disposable images matched all pristine bytes.

The `storage-service` suite passed 12 real guests (matched read-only, writable-refused, cold-refused, missing bridge, missing endpoint, and multiple CPUs, each on both CPU models). The matched cases emitted exactly 600 mounted raw file bytes once and required one archive open, one mounted open, retired_open=0 and zero descriptors after the normal shell exit. All twelve image comparisons passed, including the writable-refusal inputs. The supervision suite also passed both CPU models. These sixteen live guests were intentionally stopped by the host after the complete verdict.

Two additional independent actual ordinary ISO boots received `fd-fault` and `fd-fresh`. Both returned exactly two unknown-command responses, no exception or probe marker, one ordinary child exit 23 and restored frames. The normal and storage-service stock shell binaries were byte-identical (SHA-256 `ac67efb5ca3c2cb7dcfd79d7c51b6e9e3c7dd1b15a7a2dff330c1e20b0431ac8`). The separately built private shell differed (SHA-256 `d7ba52839204ea862cab5226665b99692eeeec0f3a692fa011f9d55cfd511256`). This confirms the private commands are absent from the tested stock execution. All eighteen actual guests passed without unexpected failure.

Durable QA evidence is under `target/qa/ae128cf-evidence/`, including the exact disposable stock-refusal script, all serial and QEMU logs, media and ELF manifests, and command exit statuses. The fourteen virtual storage images had the common pristine SHA-256 `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8`.

| Artifact | SHA-256 |
| --- | --- |
| Ordinary ISO | `f726b7830e7bbe7c4231052f88e944b9cec33a401a6979007150dee57a534cc2` |
| Storage lifecycle ISO | `44b5be935c6763855b51ed54a7c7f5c41582c647c155ab2232369797af44d551` |
| Storage-service ISO | `1ae02ab70abccff0cb561f2a8a500f471b29ca9825f37220adf3d854e1b45ed6` |
| Supervision ISO | `6d0b73625ce681d3fe4053d7867e14625c2d728a7fc9abb027f2f6017270436b` |
| Storage lifecycle log | `ae6709227018488c98f9689cdf5581d45e9dda7de425096501a4e567a2a3394e` |
| Storage-service log | `78440bd267828671d9eeafdd66405e214fdb4864d3af7f7fdf62bfc3c82e526c` |
| Supervision log | `2b8e706db67e5cf6441ab23f6e83f427b805a4a7623b89cddb4471d79db71bd0` |
| Stock command refusal log | `6c1d7fdcd01c85290ecf4138302f935a4cb44732e80d0a1a551ddc18ab652ddd` |

The current native storage service is still limited to the explicit read-only Q35/TCG single-BSP fixture and its reserved root port.

## Portable bounded regular-file write

Independent exact `5a6f93f6c5f5fd791b748fea42c7bfb675daa915` archive checks passed all 86 `bnix-rootfs` tests, strict host all-targets Clippy, strict freestanding Clippy and release freestanding build. Logs are in `target/qa/5a6f93f-evidence/`. The source archive digest is `c6835a4470b4efc57bd7d8ba424f18d3b8e2d873a690d85b10533e8d0ccce377`.

Review verified canonical names, selected volume/generation/inode identity and permission before any mutation. A zero-length authorized write leaves the length unchanged. Every nonempty write publishes even if bytes equal old content. The bounded replacement planner checks current and previous checkpoint inventories plus external pins before staging. It preserves untouched bytes and zero-fills dense extensions, with a maximum of 128 data blocks. The old inode metadata/checksum and index location are reread before the first mutation. The privileged filesystem owner reconstructs old payload bytes even for a write-only caller in private scratch and clears all used payload, transfer and stage slices after data attempts, including uncertain failures. The successful result reports only committed bytes and length. Stage, index and publication errors preserve their distinct uncertainty semantics and require recovery before retry. This is portable component evidence only. Native writable file handles, device durability across arbitrary power loss and general production mount support remain open.

## Scoped write-at and invalid mounted media

Independent QA tested exact `4296308ba082084f2d92e38506e1ed09bde5e607` from a fresh WSL2 ext4 archive with SHA-256 `f3fe2e8f575fce81155c007a6ea2776e321625f371bfba7d1acc3d3caea05c85`. The three-workspace lock check and doctor passed. All three requested native suite commands exited zero, with 28 actual guests.

The `virtio-write-at` suite passed four guests with QEMU status 33. The partial case changed ten bytes at offset 509 in a 600-byte file. It reported six writes and two flushes, slot 0 generation 13 and root LBA 18. The extending case wrote four bytes at offset 1025, zero-filled the 425-byte gap, and published a 1029-byte file with seven writes, two flushes and root LBA 19. Both verified denied, full and empty no-op controls with zero attempted and completed mutations. Each separate read-only reopen of the same disposable image verified zero writes and flushes, exact previous generation 12/root 8, both protected predecessor trees, full resulting file contents, EOF and complete PCI/MMIO/DMA cleanup. The complete independent host image oracle passed for both paired fixtures.

The `storage-lifecycle` suite passed both mixed-descriptor fault/restart guests and two integrated stock private-command refusal guests. The expanded `storage-service` suite passed 20 guests: matched read-only, writable refusal, cold refusal, absent bridge, absent endpoint, multiple CPU skip, corrupt GPT, damaged checkpoints, damaged active root and invalid directory, on both qemu64 and max. The host deliberately stopped these 24 live guests after their exact boot verdict. All 22 nonmutation fixture images and two committed paired write fixtures passed their whole-image oracles. No unexpected failure occurred.

Windows evidence is under `target/qa/4296308-evidence/` with exact source archive, command statuses, ISO/whole media SHA manifests and all individual serial logs. Suite log hashes:

- Write-at: `61e659a14fb67da684996aaaa6cb453c95aa3b8f83441355d42b7789f25f23b3`
- Storage lifecycle: `ede271a10ed4c24eeed87d9ccb3c6ef77418ae833b2a3ccdb0eb6285b23f2c67`
- Expanded storage service: `4b27b207aff1a882054851e479587b52cb055a995c0392627da152f0c5956493`

## Authored portable streaming COW prerequisite

The QA specialist was explicitly assigned implementation of the portable streaming prerequisite, separate from independent validation. Source checkpoint `3752c5a3cc7b0fe9502988c0ecf29fd07e3950a6` on `codex/m4-dec20-streaming-write` adds `file_write::StreamRequest`, `Source`, `StreamScratch`, `StreamError` and `write_at_streaming`. It retains the existing 128-sector bounded API and shares metadata validation, both checkpoint inventory admissions, root/index preparation and ordered publication. The separate streaming plan admits a resulting logical file of at most 32 MiB, chooses one checked free contiguous span with both snapshots and pinned extents excluded, and revalidates both checkpoint identities immediately before staging.

All data transfers use private sector-sized buffers. A trusted source receives only its own zeroed requested subsection, relative to the supplied range, with no underlying device or old bytes. Old fragments are read only when they must be preserved. Destination data and inode are staged in order with exact transfer counts, then the existing index, root and two-flush publication path executes. Source, short transfer, old-data and device errors carry completed data-block counts. Post-staging uncertainty preserves the existing publication error phase and full completed-block count. The exclusive volume owner must retain reservations and recover before reuse or retry. Used data/transfer/stage scratch is cleared after attempts.

The authored exact component was tested again in a clean ext4 archive (SHA-256 `be88339a254af630bfab6e497c491d3ed27356c785fd631c4b474b554c7d85d1`). All three lock checks, formatting, 91 RootFS tests, strict host/freestanding Clippy and freestanding release build exited zero. Five new tests include a full 32 MiB generated source with 65,536 exact data writes, no full kernel payload buffer, old reverse-order fragmented data and guard preservation, exact index/root publication, previous generation selected appropriately and complete resulting data readback. Other tests cover a cross-fragment overwrite, write-only dense extension and source data isolation, denied/full/oversized/no-op preflight, source error and short source after a completed block, short physical transfer, old fragment read failure and first flush uncertainty. The used private scratch is verified cleared on success and failure. Logs are preserved separately at `target/qa/3752c5a-evidence/`. Native 32 MiB write/restart and other-agent verification remain open.

## Independent ordinary native writable descriptor replay

Independent QA reused the verified exact `ded66f7592b20c154c45414cee49c4869de04cf9` integration ISOs, without recompiling or modifying them. The write image SHA-256 was `e9bcb425c309b33f55e7fb4a871aa9620b97a8903a17b61aec58004ba5efe57e` and the separate read-only reopen image was `3ece3ff12bcbaf74a1ef35b7a5bc5598ba1f9dd89023066873190541517fbdba`. The original QA temporary source disappeared before setup, so a verified preserved pristine fixture with the known whole-image SHA was copied into fresh regular scratch files. No guest ran during the initial failed setup.

A separate Python oracle reconstructed the exact 600-byte partial publication at offset 509, including the replacement inode/index/root sectors and version-one checkpoint CRC-32C, using independent wire-field arithmetic. It verified precisely physical LBAs 64 and 78 through 82 differed. The pristine raw SHA-256 was `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8` and the independent expected committed image SHA-256 was `f22720d80c30d8db5a1951048df7ecf93fbf4da5187584b4861ca72c9c91b3f0`.

Three standalone real qemu64 guests passed with the verified private write shell and separate ordinary read-only reopen. The writable guest ran the mixed-access descriptor witness and read result. It emitted exact one-owner clean retirement, one archive open, two persistent opens, 30 bytes read, ten bytes written, six physical writes and two flushes. A fresh separate read-only boot of that same file emitted the exact 600 updated raw serial bytes once, selected generation 13 and root 18, and provided the exact clean read-only owner and teardown diagnostics. Both complete image comparisons matched the independent expected bytes. The third guest attached a separately pristine read-only image and refused writable service before BME or queue activation, then completed the ordinary archive shell. Its complete image remained the exact original. Each guest was stopped by the host after its successful boot verdict (3.70, 3.56 and 3.37 seconds, respectively). The standalone replay exited zero.

Durable QA evidence, including both input ISO manifests, the copied verified QMP helper, independent wire oracle and all guest/QMP logs, is under `target/qa/ded66f7-evidence/`. The native writable service remains the explicitly reserved Q35 synthetic scope.

The next native streaming fixture source was prepared separately at `96f2a48b8edb8d558f916250dfb46cbe48b03720` on the streaming branch, building on the tested portable component. It supplies guest and independent host submodules and an explicitly bounded disposable geometry factory. The agreed profile uses a 32 MiB two-checkpoint tree, full generated input, 65,536 data writes plus four metadata/checkpoint writes and two barriers, old and new CRC-32 values 6a64d240 and 7843d678, protected predecessor trees, guard sectors and a fresh read-only reopen. Shared dispatch and actual execution remained assigned to the lead, with the unfinished stage not accepted until its QEMU result.

## Native streaming verification failure and exact medium diagnosis

The lead's combined `e2c3af9` actual streaming commit guest exited 35 after 73.33 seconds with `VirtIO fixture failed: streaming published payload read`. It had already completed publication and the predecessor verification. This guest failure remains open and cannot be counted as a successful commit/reopen pair.

An independent read-only diagnostic on the original 73,400,320-byte failed guest medium confirmed slot 0 generation 13/root 132307 and slot 1 generation 12/root 3, matching checkpoint checksums, the exact new inode extent 66769..132305 with valid metadata CRC, both old and new file CRC-32 values 6a64d240 and 7843d678, and all four unchanged guards. A separate streamed Python whole-image oracle independently encoded GPT, metadata and version-one checkpoint bytes and generated both payload patterns sector by sector, with no new disk image or whole-image buffer. All 73,400,320 bytes matched the expected committed image. Exactly 65,540 sectors differed from the independently reconstructed pristine image. Pristine SHA-256 was `6523186feeee843057ae4200c6201480c18326e96990d94f498c81886fef55cf`. Expected and actual committed SHA-256 both were `62afaf9869acb03ae275c45e0ec0d067378f67d0ec857d0634016fe75d51e2e1`. The exact oracle and log remain in `target/qa/e2c3af9-streaming-failure/`.

The authored focused diagnostic commit `e21ab7fa6b563605886d974d2bb46e44bcd8c309` reports the offset and typed read result for any old or published data verification failure. It preserves the strict complete read/CRC and teardown verdict. The persisted medium bytes establish a correct durable publication in this one observed failed guest. The subsequent read failure's specific cause remains unverified pending diagnostics. No independent duplicate QEMU or large image preparation was started.

## Range-write crash-harness independent source review

The independent review of platform checkpoint `4bec779ee24cba9730995995ae11f898faa14394` against `ded66f7` found no correctness blocker in the bounded experiment. The partial profile requires the exact eight-request sequence of five staged sector writes, first flush, checkpoint sector write and second flush. The gap profile requires nine requests with six staged writes. The guest independently records attempted and exact completed writes and flushes. The harness accepts only QEMU exit 35, NBD exit zero, the exact operation error and both lines of the expected post-cleanup kernel panic. Every case checks ordered request prefix, applied and reply ordinals, durable whole-image equality, and a separate fresh read-only guest with no attempted mutation and exactly unchanged expected bytes. Reopening generation 12 verifies either the complete pristine prospective allocation or all exact first-barrier staged sectors, with both old predecessor trees preserved. The ordinary healthy suite still strictly requires generation 13.

The original platform partial after-first-flush attempt actually failed with QEMU exit 35 and NBD exit 1 before the configured cut. The preserved serial error was `Publish(Device { phase: RootFlush, error: Bus("PIT/TSC calibration inconsistent") })` with five attempted/completed writes and one attempted, zero completed flush. The separate repeat at the same cut with unchanged source and media passed the exact `Request(Io)` verdict. Eight selected barrier-boundary pairs across both profiles passed in the platform evidence. The default full matrix contains 34 pairs, with 26 not yet executed. No full-matrix, physical-power-loss or production-mount conclusion follows from the selected tests. This QA pass was source and existing-evidence review only and did not duplicate the native runs.

## K-436 experimental per-slot AP ownership review

Independent source-only review of `973eac0590062b9abfde64fba74965c7c75b5123` against K-435 found no blocking ownership defect within the isolated VM experimental lane. This review did not independently rerun specialist guests.

The AP admission record is separate for every registered hardware slot and transitions atomically from idle to transition to active. Release publication follows local syscall-entry installation. Active resolution checks the current hardware GDT and LAPIC identity before consulting the CPU-local alternate GS scratch. The exact frame validator rechecks the registered TSS selector, immutable RSP0 and guarded stack bounds using checked end arithmetic. A foreign AP cannot select the active entry record of another slot even while both ordinary syscall-entry scopes overlap. Before returning to idle the same AP clears its continuation, leaves the active phase and restores the saved syscall MSRs. Existing process context publication remains separately indexed by the hardware-authorized CPU.

The BSP serializes wake publication. The AP authorizes a finite two- or four-round mailbox before its first arm. Each later generation requires the previous exact publication and acknowledgement and the locally published round bound. Stale generation replay and an unauthorized third wake to the two-round AP fail before IPI issuance. The deferred task owner binds the nonwrapping generation and phase, PID, registered AP slot and hardware ID, kernel root and user root. Crossing tokens between two parked tasks fails before touching task state. Cancellation consumes the parked request, records a terminal outcome and requires a real AP acknowledgement without entering the user continuation again. The BSP retires the address space only after that acknowledgement. The slot-reuse fixture verifies a new PID and generation despite actual reuse of the same physical root, and rejects the prior request token.

The erased address-space lifetime remains confined to the synchronous owner installation scope, and unexpected intermediate failure fail-stops rather than releasing the live borrowed task. This component remains a scoped two-AP experimental lane. It provides no ordinary production AP scheduling, general migration or preemptive admission. The earlier unclassified K-433 timer failure remains an independent unresolved upstream gate. The dependent chain must remain isolated pending its classification and acceptance.

The lead subsequently reported a successful actual streaming diagnostic commit/reopen repeat. That separate success does not classify the first failed streaming verification guest recorded above. This QA turn retains the original failed verdict.

## Ordinary writable mount focused source audit

Independent review of exact `ebfbc4e9c0fa4e706ab68a8e9dfde65d5533f170` covered the native syscall capture, mount ownership, generation/cursor transitions and cleanup. This was source-only review with no new QEMU or build.

The WRITE syscall copies the complete bounded Ring 3 source into a private kernel buffer through checked user pages before the process parks (`kernel/src/process/native_files.rs:49,87`). The scheduler-selected PID and masked kernel root own service execution. The matching READ path validates the complete destination before backend access and preserves the checked cursor rollback. Archived and read-only descriptors retain their access-denial semantics. A successful writable result requires exact byte count, unchanged volume identity, next committed generation and checked cursor addition. Descriptor owners are registered with the boot-supervisor-selected credentials. The fallibly allocated private 64 KiB payload and writable backend remain heap-owned throughout the scoped scheduler callback (`kernel/src/process/native_mount/writable.rs:175`), outside the guarded execution call stack. The mount service refuses successful exit reporting when recovery or owner retirement is incomplete (`kernel/src/process/native_mount.rs:354`), and teardown retires live process handles before root destruction and terminal publication.

One defensive binding gap was identified. `crates/bnix-rootfs/src/writable_mount.rs:236` passes only the cached volume identity and generation into the file writer. The read path at `:359` compares the exact recovered checkpoint, including the root LBA and root checksum. A separately valid changed checkpoint with the same generation could therefore satisfy the writer's initial identity check despite differing from the mounted checkpoint. The current exclusive fixture has no planned external writer, but the portable owner should fail closed if the device presents a changed same-generation root. Suggested correction: recover the selected checkpoint from the trusted device before starting write staging and compare it exactly with the cached checkpoint (or bind the full checkpoint in the internal writer request), poison the mount on mismatch, and prove zero device mutations and unchanged cursor on a checksum-valid same-generation replacement. The lead received the finding and owns any source change.

Absolute and current seeks only change the local cursor; the data-bearing operations and SEEK_END resolve the current durable file. The ordinary synthetic storage adapter at `kernel/src/drivers/pci_read_write_service.rs:97,200` permits the exact first COW sector order and checks the expected file bytes after callback completion. If first-publication authority is intended to bind the specific ten-byte fixture patch, that content and offset should be validated before mutation. The current disposable backing and fixed boot shell scope permit no access outside the checked owner and fixture partition. A general writable mount or arbitrarily reusable publication authority remains outside this checkpoint.

## K-437 permanent default kernel table owner

Independent source review of exact `7e1eda6d9746bb1eaee2c31079752088dd6ca666` and the lead's normal-image verdict found no ownership blocker. This pass did not run builds or QEMU. The static storage owns a fully moved `Tables` value, not a fabricated lifetime from a local stack address. The verified hardware BSP requires masked interrupts and matching active kernel CR3 before its one-time atomic empty-to-initializing claim. It initializes the full descriptor, release-publishes readiness and exposes only an immutable genuinely static borrow through the acquire-guarded accessor. The compiler independently checks the descriptor's Sync bound. The AP bootstrap receives numeric root identity and does not retain a borrow of the former local descriptor.

The feature-free normal boot seals after the final bootstrap memory, heap, firmware, AP control, address-space, syscall and PIT preparation. Scoped VM and storage profiles retain their separate mutable mapping lease and bypass this static path. The immutable descriptor does not prevent the existing privileged BSP-only controlled page-table/direct-map alias operations, and grants no new concurrent mapping owner.

The witness creates a distinct process root with the existing supervisor upper-branch admission rules, allocates one user RW page, checks both copy directions from that process root and verifies return to the active kernel root. It destroys the process-owned lower-half mappings and root even after a partial witness failure, then requires exact free-frame recovery, masked interrupts and preserved CR3 before emitting the success marker. A failed initialization or witness fails boot.

The normal-host verdict requires a unique installed nonzero aligned kernel root, then a unique exact frozen owner marker for that root and a different aligned user root, with verified copy and frame reclamation. It refuses a native init marker before the freeze. The lead applies this to ordinary shell boot, no-PAT refusal and disk smoke while excluding scoped storage and VM tests. Further optional coverage would enforce the full installed VMM marker protection fields and require the freeze witness in supervision and SDK ordinary-kernel boot profiles using their own ordered execution marker. These are coverage extensions, not ownership blockers for the requested ordinary matrix.

The previously reviewed writable fixture boundaries are now explicitly documented by the lead in the architecture, security and testing notes. One authorized publication may contain arbitrary captured file bytes within the permitted sector layout, and expected-payload post-verification is a fixture oracle that cannot undo already durable writes. Absolute and current-relative seeks update their checked local cursor. General device provisioning, authenticated identities, native namespace-edit admission and general writable mounts remain outside the scope. The full same-generation checkpoint comparison finding from the earlier writable audit remains separate until a corrective source change is independently verified.

## Writable namespace ownership and exact checkpoint binding

Independent verification of `0f6eb05754e2e1c7c973a07631a8f6f35ab83228` against `ebfbc4e` confirms that both data mutation and namespace mutation now compare the complete selected checkpoint with the mounted checkpoint before staging. A checksum-valid alternative root at the same generation is rejected and poisons the owner before a device mutation or cursor change. This closes the previously recorded binding defect.

The namespace caller resolves registered process credentials and validates canonical bounded names. The portable editor checks parent modification permission and the current directory entry identity, type and destination collision before the trusted live-handle callback. Unlink rejects a matching open inode from any registered process; creation rejects a live reused inode; stale name-to-inode correspondence rejects and poisons the owner. Same-name rename returns unchanged before the callback and has no publication. Successful rename rebinds the affected descriptors only after a complete committed checkpoint result, retaining access mode and cursor. Busy, denied and capacity refusals have no staged mutation, while stale identity and uncertain publication errors poison the owner. Close and owner retirement remain available after poison. The allocation and retained-identity checks cover both reachable snapshots and externally supplied pins. The device is still required to have an exclusive, serialized owner.

A clean exact Git archive was extracted to WSL ext4 `/tmp/bnix-qa-writable-namespace.UdNmyJ`. All commands exited zero with `CARGO_INCREMENTAL=0`:

- `bash tools/qa/check-lock.sh`: root and both SDK workspace checks.
- `cargo test --locked --offline -p bnix-rootfs`: 100 passed, zero failed; zero doctests.
- `cargo clippy --locked --offline -p bnix-rootfs --all-targets -- -D warnings`.
- `cargo clippy --locked --offline -p bnix-rootfs --target x86_64-unknown-none -- -D warnings`.
- `cargo build --locked --offline -p bnix-rootfs --target x86_64-unknown-none --release`.

The exact suite includes the cross-process open-handle rename, busy unlink and retained identity, and same-generation checksum-valid replacement regressions. Durable command outputs are in the QA worktree's `target/qa/0f6eb05-evidence/` (results and individual logs). No correctness blocker was found in the requested diff. This verifies portable ownership and mutation semantics only; no native namespace syscall or duplicate QEMU replay was performed.

## K-433 original wake failure and controlled negative preparation

The original `qemu64`, two-vCPU pre-diagnostic K-433 guest returned debug exit 35 following the ordinary `BNIX_BOOT_OK` marker. The only subsequent serial evidence is `ordinary AP context loan timed out: "AP wake generation timed out"`. The original ISO SHA-256 `7661beab724d3a8c0646b1e42eb52ec7ce18e9794594d88d046459fa4419668e` remains in the exact failure log under the kernel specialist's `target/bnix/k433/failed-first/`, and its binary is unavailable. The independently recalculated preserved diagnostic ISO hash is `7ab09166152ba3ebd4e10963d34cee90eced02f10b49dc36fb0aebfbf9d076a9`; the reconstructed pre-diagnostic ISO hash is `1d1ccf39d8849503aacfc6e3707779333faaf9491c0cfc7eb641b70936b1f430`. Neither image is the failing original.

Comparing exact reconstructed source `d1fb39c05e07382efeb6fabbb69c3e007b242ea9` with `73c532fd00c4e2642b80f95c092a1eab6eec0a84` shows only IRQ and panic witness changes. The wake sender uses the identical 20-million-spin timeout for armed and terminal acknowledgement. The original error therefore cannot distinguish those phases. There are no original raw clock or host scheduling observations. A concrete independent timing hazard exists: the first real AP one-shot is programmed before ordinary user entry, while IF is masked. An already-pending interrupt on entry or early legitimate CPL3 delivery can precede the probe's register, progress, TLS and denied-syscall initialization. The gate rejects those incomplete fixture witnesses, permanently halts that AP and can leave the BSP awaiting acknowledgement. This is compatible with the original symptom, as is vCPU service delay relative to the BSP spin budget. Neither is established as the original cause. K-436 adds finite generation authorization, stale request rejection and cancellation but does not repair the timer readiness ordering.

The lead approved a diagnostic-only negative variant, separate local branch `codex/m4-dec20-qa-k433-early` at `da75dacc9b0fb070238b9d2853dc6bb23bb64551`. It observes the actual local timer's IRR bit with IF masked before entering the unchanged first scheduled slice. The opt-in `BNIX_AP_NATIVE_TIMER_EARLY_IRR=1` flag changes only the diagnostic fixture. It preserves gate validation and timer count, and adds observed-IRR and actual CPL3 CS witnesses to the existing diagnostic tuple. From a clean exact WSL archive (`/tmp/bnix-qa-k433-early.jsG6Mo`), lock verification, workspace formatting, strict VM Clippy, and pinned locked offline kernel release build all exited zero. The new negative ISO SHA-256 is `5ab120a697a51383f7c829d1e160f9c4c769168c5aced98a89039dbd9537344e` and the shared verified initramfs SHA-256 is `051cffbc06ffa6d1a9ab295588c8bd3a949af39337ffeae247cb6eb6718ae00d`. The private branch's `target/qa/` holds the exact archive, ISO and build evidence. No guest from this branch has run yet. After the lead authorizes the isolated timing slot, execute a positive control with the preserved diagnostic ISO and a negative with the controlled ISO on qemu64/2-vCPU Q35 TCG, requiring genuine observed IRR, actual early CPL3 frame and unchanged rejection/exit verdict. Do not merge this diagnostic branch. The unclassified initial K-433 incident remains open independently.

## Native shallow rename byte authority and independent VM replay

Source review of exact `e13d81dfa5e0dbb4c59d994262fd813d3bec3e0d` found no blocking defect in the explicitly authorized Q35 one-owner disposable publication. The kernel captures the canonical absolute bounded destination under the native caller root, then resolves only its registered scheduler PID and live descriptor. Parent directory write/search authority controls rename; the descriptor's independent data access and cursor are unchanged. The archive and read-only adapters refuse mutation. The writable adapter sets poison before each allowed operation and submits only the exact expected leaf, typed root and version-one checkpoint sector bytes. It clears poison only on exact completion, preserving ordered two-barrier publication. The prior physical trees and current file data remain unchanged. The native shell verifies two retained descriptors and new path resolution with old path absent, pointer and destination refusals, same-name no-op, retired descriptors and exact readback. Cross-process handle rebind is established by the portable mount tests; the native fixture's two descriptors belong to one shell.

An independent Python stdlib oracle generated a completely zero-initialized 4096-sector disk, protective MBR, primary/backup GPT tables, both RootFS generations, directory/index/inode and file payloads from the documented wire fields. IEEE CRC and separately implemented CRC-32C (standard vector verified) produced the initial full-image SHA-256 `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8` and the committed full-image SHA-256 `80a60afc86f4ca212a6c583224b7fcb5cb464e84dbb2274dd357de226e0a7dcf`, with differences strictly at absolute LBAs 64, 78 and 79. All four retained lead raw files match their respective independent complete expected images exactly (two published and two unmodified initial images), and all six original serial/result pairs carry the expected native owner, publication, refusal, clean initialization, scheduler and reclamation evidence without panic. Each read-only reopen contains one exact copy of the 600-byte binary payload. The sealed lead commit ISO is SHA-256 `d3e57aa4a01fb7bce3191d549d98a8b1d008e958ee418484a1bd52649651ef12`; reopen ISO `e64867de502c1fac830460165ced0cfa46f6c74b48c63079e5cefa0812c05c16`.

Independent replay of those exact existing images used a fresh regular-file disk generated by the oracle, private OVMF VARS and the exact PCI hotplug helper. The first qemu64 commit passed all evidence and whole-image checks. The initial separate read-only reopen reached the correct payload and refusal, but the QA driver ignored the unterminated final prompt line and failed to deliver the last exit command. It host-stopped at the unchanged 25-second bound, retaining the failed QA trace. This is a reproduced defect of that duplicated test driver; no guest error established. Correcting only its line handling to match the ordinary runner, a fresh second pair on `/tmp/bnix-qa-rename-replay.5768h_5_/media.raw` passed: ordinary commit 3.567 seconds, fresh read-only reopen 3.498 seconds, both intentionally host-stopped after BOOT_OK with exit -9. Each guest satisfied ordered shell UART and exact byte-count/idle evidence, owner cleanup, scheduler frame reclamation, exact selected snapshot/destination and complete committed image hash. Reopen also confirmed the exact binary payload once. Both ISO hashes were unchanged.

The QA worktree's `target/qa/e13d81d-rename-evidence/` contains the independent wire oracle, generated initial/expected bytes, all original and corrected replay drivers, serial logs, QMP logs and results. No physical storage, power-loss durability, unrestricted production filesystem or general authentication conclusion follows from this controlled scope.

## Authorized portable path removal

Independent verification of exact `00490cd1ccc87852a2e0a1ce50d3eb8b78c40650` found no blocker in the shallow portable namespace owner. A full recovered-checkpoint comparison and root checksum verification precede parent directory modification authorization. Only then does the editor read the directory leaf, resolve the current name to a trusted stable identity, validate the requested file/directory kind and invoke the mount's cross-owner live-handle guard. The path-based operation does not require a caller-supplied inode, an open descriptor or file-data permission. Existing exact-identity callers retain stale identity checks and explicit rename semantics. The authorized path cannot unlink a file while any registered owner retains an open handle. Permission, missing, type, busy, nonempty directory and capacity failures do not stage writes. Stale and inconclusive publication paths poison the mount. The older durable peer snapshot and retained inode identity remain protected by the existing inventory and allocation checks.

From the exact clean WSL archive at `/tmp/bnix-qa-rootfs-unlink.L18eyj`, root and independent SDK lock verification, `cargo test --locked --offline -p bnix-rootfs` (106 passed, zero failed), strict host and freestanding Clippy and freestanding release build all exited zero. The new tests cover denied existing and missing names, no file data permission, all-owner busy behavior, wrong type, nonempty child, stale full checkpoint and uncertain first barrier. Durable outputs are in `target/qa/00490cd-evidence/`. This pass concerns portable behavior only; no native removal guest was run by QA.

The separate K-433 diagnostic source and compiled ISO remain isolated and unlaunched following the automatic interruption. No further execution was attempted. No diagnostic guest verdict exists and the original timeout remains unclassified.

The subsequent native dispatch and host runner source at `4e1f8d2bb4e48aca578c519e3da29178a1c32389` was reviewed independently without new builds or guests. FILE_REMOVE admits only kind zero or one and captures the bounded canonical absolute ASCII pathname under the issuing process root before parking. The existing scheduler selects the PID and derives the fixed profile credentials on initial owner registration. No target inode or descriptor number is taken from the caller. Archive/immutable providers refuse; the writable provider admits only a shallow name beneath the exact mount prefix and maps it to the portable owner previously verified. The mount root itself is outside the admitted leaf prefix; it is treated as immutable. A nested name, wrong type, busy handle and invalid pointer/kind are exercised by the private native shell before the successful close and unlink. Its subsequent attempts must observe absence.

The independent host fixture source encodes a new empty leaf and index, new typed root and version-one checkpoint. The exact expected changed absolute LBAs are 64, 78, 79 and 80. The runner requires exact whole-image equality, and a fresh read-only guest must observe ordered missing, immutable removal refusal and a second missing before exit, with no persistent opens or reads and no matching old payload on serial. The immutable device refusal retains its original full image. No source blocker was identified in the requested native dispatch and oracle scope. The new device driver and all actual native removal guests remain separate pending integration.

## Generation-owned ordinary BSP scheduler

Independent source-only review of `889b0c752de822a39d89e6427693cc9c2f27051a` found no blocking ordinary lifecycle or dispatch defect. One authoritative `Owners<N,1,N>` table now grants dispatch after the actual registered BSP descriptor identity and masked IF are verified. Each dispatch advances the checked generation, and completing an exact running PID/CPU/generation publishes ready, blocked or retired ownership. The fixed capacity and single-owner lifecycle bound ensure a valid ready/wake transition has room, and no ordinary AP placement or migration authority was exposed.

Spawn retains its existing address-space teardown on failed lifecycle registration and queues the caller before the newly admitted child. Wait conditions are registered under the same masked owner as the child lifecycle check, and a failed blocked-owner transition rolls back that condition. The wake callback must succeed before wait membership is removed; the saved wait result is installed before any next dispatch. Console input preflights the blocked owner and generation before consuming its pending read, while short or failed IPC delivery retains the message and returns the appropriate receiver result. The sender's terminal peer notification also preflights the blocked receiver before releasing the mailbox. The scheduler retires the exact terminal ownership record, retires external handles, destroys the root, publishes the terminal lifecycle result and only then wakes the parent. Ordinary successful init shutdown additionally requires both drained ownership and no retained live roots. Internal inconsistency or exhausted generation fails stop; it does not publish a partial successful boot. No independent QEMU or executable test was run in this source-only pass.

## Native unlink image evidence and initial reopen failure

The first integrated native unlink checkpoint `6e233b1` had a successful qemu64 commit guest but a real failed fresh read-only reopen. The original regular-file disk `disk-462-1797778230467119117/write-probe.raw` exactly matches the independently generated complete published image: SHA-256 `97e4539eeb3562215db12fd5a137fc43f2ba0ba1469f4e96314925faf64da4b3`. The untouched initial image independently generated from zero-filled GPT and RootFS wire fields has SHA-256 `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8`. Only absolute LBAs 64, 78, 79 and 80 differ. The original commit ISO SHA-256 is `14025f226a46333297475ac2cd7197b97cae811e40f6491b4810c3e02f1e4bf1` and original reopen ISO `b930c6ca612a593b3f49048c4d6bd46964a4b0425fc88c62ba6c26f030461f33`. The preserved initial reopen verdict was FAIL, host-stopped after 5.28 seconds, with `BNIX_EXCEPTION vector=8 error=0x0 rip=0xffffffff80031fc1 cs=0x8 frame=0xffffffff80073fc8 df_ist=true cr2=0xffffffff80059f88`. No BOOT_OK occurred. The preserved ELF resolves the RIP to `core::num::<impl usize>::checked_add`; the lead's separate guard analysis attributes the fault to the ordinary BSP stack during child ELF parsing while the descriptor inventory remained stack-owned. This actual first failure remains recorded independently of subsequent success.

The corrected source uses fallible one-element allocation for the mounted descriptor inventory and a separate non-inlined construction call so large construction temporaries are no longer live across native execution. Its storage lifetime remains tied to the same scoped partition and root buffer, with no stack enlargement or relaxed verdict. Independent analysis of all four new lead disks (`disk-446-*`) found two exactly published and two exactly initial full images, all byte-identical to the independent wire oracle. All six actual corrected guest result and serial pairs passed the independent raw log review: exact selected generation/slot/root and prior retained geometry, full restoration and owner cleanup, correct qemu64/max protection state, ordered UART commands and count, idle observation, clean lifecycle and BOOT_OK. Both read-only reopens independently contain exactly two ordered missing-name records, immutable mutation refusal and zero old 600-byte payload occurrences. The two immutable-device refusals show no queue start or writable owner. The corrected commit ISO SHA-256 is `42c1d441588253fe96fbd91b18faff6f7ad3498eb09a5dcc8449a60d8a78a457` and reopen ISO `267db78392ab01ce57514c9389546159e35c31a1c84ab3f5672ce1ca38ee5861`. All six were normal guests stopped by the host after the required readiness marker, not debug-exit guests.

The QA evidence directory `target/qa/native-unlink-evidence/` retains the stdlib wire oracle and its generated initial/expected regular files, original-failure readback and artifact hashes, and corrected media/serial verification script and logs. These are independent analysis of actual lead guests, not additional QA guest launches. No native rmdir, general writable mount, physical-media or power-loss acceptance is claimed.

## Native unlink independent repeat and trusted portable creation

The corrected native unlink images were additionally replayed independently on a new regular-file image generated by the wire oracle, `/tmp/bnix-qa-unlink-replay.tjw_8v_4/media.raw`, with the original tested and hash-verified private ISOs. Actual qemu64/one-vCPU commit passed in 3.631 seconds and separately launched read-only reopen in 3.550 seconds. Both ordinary guests reached BOOT_OK and were intentionally host-stopped with exit -9. Each complete raw image exactly matched SHA-256 `97e4539eeb3562215db12fd5a137fc43f2ba0ba1469f4e96314925faf64da4b3`. Exact user shell responses, raw data absence, blocked UART count/idle, owner retirement, lifecycle and restoration results passed, and the two ISO digests remained unchanged. The independent replay driver and QMP/serial/result evidence are retained in `target/qa/native-unlink-evidence/`. The separate first integrated reopen fault is still classified as an actual failure; the corrected repeat does not overwrite it.

Independent source and executable checks of exact `d7762b761ff27822ddd480d9dd74a9a88c2b91f0` found no blocker in the portable trusted `create_name` owner. The complete selected checkpoint, typed root checksum, registered parent modification authority and absent destination precede generation-bound native ID allocation. The checked high-bit policy derives `2^63 + next_generation`; the final allowed next generation yields the maximum nonzero u64 inode and further native creation fails without writing. Both retained snapshot inventories reject a collision anywhere in their indexed roots or children, and all live registered descriptors are checked before staging. Imported arbitrary IDs and previous exact-ID, rename and path-removal interfaces remain valid in the shared editor. A collision is a definite refusal, with no alternative identity chosen. An uncertain publication poisons the owner until explicit recovery; a never-published generation can be reused after recovery verifies the predecessor. External history rollback and reclaimed arbitrary imported IDs outside the retained snapshots are beyond the documented native provenance guarantee.

From the clean WSL exact archive at `/tmp/bnix-qa-rootfs-create.XX0Nl4`, root and SDK lock verification, `cargo test --locked --offline -p bnix-rootfs` (112 passed, zero failed, 2.16 seconds), strict host/freestanding Clippy and freestanding release build all exited zero. The exact evidence is in `target/qa/d7762b7-evidence/`. The portable creation checkpoint does not establish native creation or directory syscall success.

## Native creation transport and planned guest oracle

Independent source-only review of exact transport `f1072e0c2c7bb37aad8add5e97f543949593100c` and the lead's FILE_CREATE capture, owner, shell and runner edits on `668606d` found no blocker in the separately authorized Q35 empty-file and empty-directory profiles. One bounded canonical captured path, validated ordinary permission bits and directory flag flow through the existing scheduler PID and registered parent authority into the previously verified trusted creation policy. The caller supplies no inode. The immutable and archive providers refuse writes. The expected generation-13 inode `0x800000000000000d` is embedded in the sorted leaf, sorted index and exact empty regular inode or empty child directory (with correct parent, owner, mode and zero extents). The mutation adapter admits only the precise byte contents and sequence: relative metadata 16, leaf 14, index 15, root 17, flush, checkpoint slot 0, flush. It remains poisoned until each exact completion. Both predecessor physical trees and the existing report are validated before and after publication. The read-only reopen keeps the corrected fallibly allocated mounted inventory and moves additional lookup scratch into a separate non-inlined helper. It verifies the empty file and unchanged output on EOF, or the empty folder and missing child. The private shell exercises malformed flags/path/pointer, destination collision, type and read-only refusals, and actual newly created entry observations. The runner requires the retained report's entire raw 600 bytes once in a fresh read-only guest, exact owner-retirement markers and whole-image equality.

A separate standard-library Python wire oracle was generated from a completely zero-initialized image, GPT, RootFS v1 checkpoint and typed metadata records. The expected initial SHA-256 is `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8`, the created-file full image is `71c8ddd8284df456c6c618c2658b9322d734db67d331a34e995cac0c4ad1e626`, and the created-directory full image is `9ec3a18c6770ff97bc9be6838e282cbd22954e297ddbeab3b97e6262fea59c27`. Both expected changed absolute LBA sets are exactly 64, 78, 79, 80 and 81. The independent script, generated regular images and hashes are in `target/qa/native-create-evidence/`. This checkpoint precedes actual device/guest validation and does not claim a successful native creation test.

### Native create and mkdir actual independent verification

Exact integrated source `353726647f1c1c81a3ee002456fab25c02192e67` preserves the reviewed FILE_CREATE behavior with captured kind and mode represented as distinct immutable fields. The lead's six create and six mkdir actual guests were independently verified after completion. All eight retained 2 MiB regular-file media match the independent entire wire images byte-for-byte: two published and two unchanged initial for each profile, with exact absolute changed LBAs 64/78/79/80/81. All twelve serial/result pairs independently satisfy ordered native UART commands and consumption, idle/wait/lifecycle and exact owner cleanup, installed CR3/protection, clean BOOT_OK, expected generated inode and publication/immutable-device refusal. Each fresh read-only reopening exposes the retained report's exact 600 binary bytes once. No error/panic appeared. The verified create ISO SHA-256 is `b13ba40b4ac00787b99e94dd6a9a2dbd4ec6b0e0c9372e44e1cecb15ab37dbe9` (commit) and `acfc70754500126463fd8982729e962760f363cf14299e8d55f6b50c4559bb19` (reopen). Mkdir ISO SHA-256 is `565b3132db9bc4b04ef0100fcc053b7aa1c440161bd6f4d677b704ec53723b9b` (commit) and `2ffc402a516ae0e10daba10339e7e171b0dd086c156b98848115ccc9b678d677` (reopen).

Four additional independent actual qemu64/one-vCPU Q35 TCG guests used these exact tested immutable images, new privately generated regular-file media and independent UART and byte oracle checks. Create commit 4.235 seconds and fresh read-only reopen 3.609 seconds ran on `/tmp/bnix-qa-create-replay.8ai7nc9x/media.raw`; both exact whole-media SHA-256 `71c8ddd8284df456c6c618c2658b9322d734db67d331a34e995cac0c4ad1e626`. Mkdir commit 4.084 seconds and fresh read-only reopen 3.414 seconds ran on `/tmp/bnix-qa-mkdir-replay.vkjexaak/media.raw`; both whole-media SHA-256 `9ec3a18c6770ff97bc9be6838e282cbd22954e297ddbeab3b97e6262fea59c27`. All four guests reached ordinary BOOT_OK and were intentionally host-stopped with exit -9 after successful verdict. Exact UART inputs and idle counts, native owner retirement, selected generation, original report payload and complete media were verified. Both private ISO pairs retained their pinned hashes. An initial host launch attempt failed before any VM started because a shell interpolation produced an invalid script path; the subsequent exact command transported the script literally and all four ran. No guest source or verdict was changed.

All wire oracle, source, hash, original result validation and independent replay inputs/serial/QMP/result logs are retained in the QA worktree's `target/qa/native-create-evidence/`. This scoped success establishes native empty-file and empty-directory publication, fresh immutable lookup and exact preservation of the two predecessor physical trees. General mounting, unrestricted mutation, native rmdir and actual physical power-loss remain outside these tested cases.

## Native rmdir transport and planned byte oracle

Independent source review of exact transport `7b410292ebff26f6f51eb8b35935dcc7d5ec7528` and the lead's host/shell edits on `ba31394` found no blocker in the fixed Q35 directory-removal profile. Its initial volume is the previously committed mkdir image: generation 13 slot zero root 17 and generation 12 slot one root 8. Both physical previous trees and the mkdir publication are verified before admission. The shared portable owner checks exact checkpoint, registered parent modification permission, target directory kind and identity, the live-handle guard, both complete retained inventories and the child metadata's parent identity and emptiness before allocation. The old generation-seven relative sectors 2, 3 and 4 are unretained and legitimately reusable without artificial pins. The permitted exact sequence is new leaf 2, index 3, root 4, first flush, checkpoint slot 1 and second flush; each exact sector is validated before its transport write. The postcheck and independent read-only reopen require generation 14 slot one root 4 and retained generation 13 slot zero root 17. They compare the physical generation-12 tree, full generation-13 publication and unrelated old generation-seven inode and data tail at relative sectors 5..7. The report remains unchanged, and the removed directory and descendant lookup are absent in the selected namespace. The native shell checks the source's directory kind, invalid path/pointer, file-kind removal refusal, successful removal and absent repeat, while permission and nonempty-directory refusals were verified previously in portable tests. The host requires an exact full prior-mkdir image for immutable-device refusal and entire published image equality after commit and fresh readonly reopen.

The independent Python wire oracle used the prior independently generated mkdir image, SHA-256 `9ec3a18c6770ff97bc9be6838e282cbd22954e297ddbeab3b97e6262fea59c27`, verified both exact v1 checkpoint/root links, and separately encoded the new leaf, index, root and checkpoint as SHA-256 `667a56d3d59648d3887fcb1531e78ee4ee145557466d90293f086c90ed85cfd4`. Only absolute LBAs 65, 66, 67 and 68 differ. Complete prior physical trees, the orphan tail and both old 600-byte payloads remain exact. Evidence, source and newly generated regular-file images are in `target/qa/native-rmdir-evidence/`. No actual native rmdir guest result is claimed in this source/oracle checkpoint.

### Actual rmdir initial admission failure and independent corrected replay

The first actual native rmdir integration `d171ed6` failed on qemu64 before native init. The lead's original result is FAIL after 5.66 seconds, with `BNIX_STORAGE_RMDIR_SERVICE outcome=failed reason=rmdir-not-published callback_started=1`, cleanup evidence and panic, without BOOT_OK. Independent comparison of original regular-file media `disk-383-1797779870464183467/write-probe.raw` confirmed every byte was unchanged from the prior-mkdir oracle, SHA-256 `9ec3a18c6770ff97bc9be6838e282cbd22954e297ddbeab3b97e6262fea59c27`. It does not match the expected rmdir publication. Original commit and reopen ISO hashes were `b832c8c7c40547d7f6dcc5551c404ec00cbf324317b1f719dfa4609428742494` and `ebfd0dd80c7e50b2665ea91cfc1c1418bbc24a5ed18e16b50a8a778466a97625`; original serial SHA-256 `caf98b0dc29e0ba646f6877bae39eb8f1e8bb28f2c9862be3a9ad5124a5548c0`. The independent prior assessment missed a separate existing native writable descriptor mount inventory bound: `prepare_backend` supplied zero directory jobs, although the actual prior mkdir volume contains a child. The lead corrected it to one bounded directory job and inventory budget eight, and now propagates and reports native boot callback errors directly rather than wrapping a failed native result as a successful transport callback. No guest verdict was relaxed. General file-write scratch still has zero directory jobs and is not used for a file-data mutation in these fixed namespace profiles; broader writable-tree behavior remains a separate downstream scope. The original raw media and serial/QEMU/result artifacts were independently preserved.

The corrected lead's six actual native rmdir guests and four newly created media were independently verified. All two published images exactly match `667a56d3d59648d3887fcb1531e78ee4ee145557466d90293f086c90ed85cfd4`, and both immutable-device refusals exactly match the prior mkdir image. The unchanged absolute-sector complement, prior two physical trees, old orphan tail and retained report were checked by full bytes. All six actual serial/result pairs pass exact selected and previous generation markers, native owner retirement, processor protection and installed root, ordered UART count and idle/lifecycle/scheduler/restore, and BOOT_OK. The two fresh reopen logs expose the retained report's exact binary 600 bytes once. Corrected commit ISO SHA-256 `73d827a5173694cadf077c73356c9855d26cf293c2ca23e7f205908f0c7522ba`; corrected reopen `5bd2aeed81fad09eae4bc4f7ce9151c3c7d23f7701e7d4268cdef55c18881806`.

A further independent actual qemu64/one-vCPU pair on the new oracle-generated prior-mkdir regular file `/tmp/bnix-qa-rmdir-replay.anzqaipw/media.raw` passed: commit 3.557 seconds and fresh read-only reopen 3.624 seconds. Both actual normal guests reached BOOT_OK and were intentionally host-stopped with exit -9; both complete images exactly matched the published rmdir SHA-256, with the retained binary report verified and unchanged ISO hashes. The QA directory `target/qa/native-rmdir-evidence/` preserves the initial failure raw/logs, both complete wire oracle images, corrected six-result validation, two independent guests, UART and QMP evidence. The initial failed attempt remains separately recorded.

## Typed wake generations in native condition owners

Independent source-only review of exact `172421d399ace4bbf4ec44e79c09c7f63152f5b7` found no blocker in the single exclusive ordinary BSP scheduler. Parking validates the exact active Run and publishes a blocked CPU and generation, returning a private typed Wake with PID, CPU and generation. Every ready publication and redispatch advances the checked generation. Old, foreign CPU, retired and previously consumed grants are rejected before mutation. Actual child condition membership, COM1 pending receive and IPC pending receive now retain the exact typed wake rather than a bare identity. Wait notification removes membership only after successful validated wake; the authorized parent result is installed before subsequent dispatch. Console validates the token before pending input or UART data consumption and preserves the same grant if no byte was available. The authorized IPC sender preflights the exact receiver's pending grant before publishing mailbox data; an unauthorized sender still receives ordinary access refusal. Short or failed copy preserves queued data, and the terminal sender checks a pending grant before consuming the mailbox. The native wait fixture retains two actual successive blocked generations for one parent, requires stale refusal from both validate/wake and unchanged current membership, then verifies two real completions and exact resource recovery. Its unchanged serial success marker is emitted only after the additional stale-rejection assertion. This is source review and the specialist's existing runtime evidence; independent QA did not launch a duplicate guest. Cross-table global identity and AP-placement policy remain beyond this single-table proof.

## Controlled ordinary multi-operation RootFS wire oracle

Independent standard-library Python modeling prepared the complete disposable 4096-by-512-byte GPT disk with GUID tag `0x3a`, partition relative geometry 1984 sectors (absolute 64 through 2047), and previous generation 7 / root 2 and generation 12 / root 8 with the existing report inode and deterministic payloads. The implementation uses the documented IEEE CRC-32 and independently computed CRC-32C (standard vector checked). It enumerates finite free sector sets directly from both retained tree models and independently encodes each metadata/data record and checkpoint. Every staged region is disjoint from both retained trees. Before and after each write group it independently proves exact preservation of both previous physical trees, then advances only the inactive checkpoint and checks the selected tree.

| Generation | Operation | Ordered staged relative LBAs | Checkpoint slot | Root |
| --- | --- | --- | --- | --- |
| 13 | create work | 16, 14, 15, 17 | 0 | 17 |
| 14 | write HELLO at 0 | 2, 3, 4, 5 | 1 | 5 |
| 15 | mkdir folder | 8, 6, 7, 9 | 0 | 9 |
| 16 | write RANGE at 509 | 15, 16, 17, 18, 19 | 1 | 19 |
| 17 | rename work to renamed | 4, 5 | 0 | 5 |
| 18 | create trash | 22, 20, 21, 23 | 1 | 23 |
| 19 | unlink trash | 24, 25, 26 | 0 | 26 |
| 20 | rmdir folder | 2, 3, 4 | 1 | 4 |

Each stage is followed by a flush, the stated checkpoint write and a second flush. The model records 37 sector writes, including eight checkpoints, and 16 barriers. The final selected generation 20 has root 4, previous generation 19 has root 26, and the root exclusively exposes the unchanged 600-byte report and renamed regular file with stable inode `0x800000000000000d`, data sectors 15 and 16, length 514 and exact content HELLO followed by 504 zero bytes and RANGE. The initial complete whole-disk SHA-256 is `716f42d060f3ded8518602e7ba530fe74eddd256aa65d5395b0da0b6d60994df`; final `4b6f498b823752e06fbdcf805d05679cfb73d17a218f672051ad613723739e4f`. The independently generated two complete regular files, source and `trace.json` containing all ordered write/barrier events, per-sector SHA-256 and intermediate complete image hashes are in `target/qa/native-multi-evidence/`. This is deterministic wire-oracle preparation only, without a native guest execution or production source change.

## Bounded streaming writer through the ordinary mounted owner

Independent review of exact `f2d49b796ce5e17a423274964005389da435655a` found no blocker in the shared mounted-owner contract. Both legacy and streaming writes use the same healthy-process/descriptor/access validation, checked cursor addition and full recovered checkpoint comparison before any mutation. The private SliceSource receives relative offsets for the complete immutable captured input only, uses checked conversion/addition and a bounded slice, and cannot access preserved filesystem bytes or the device. The stream planner independently zeroes each private sector, reads only required old bytes and overlays the exact source fragment. Old-data read, short read, source, stage and publication errors preserve the stream completion evidence and poison the owner without changing the committed checkpoint or cursor. Preflight read/short/layout errors in the streaming entry also poison; definite access/full/offset and other ordinary refusal semantics remain consistent with the existing APIs. Successful committed results require the exact requested byte count, same volume and next generation before updating the issuing descriptor cursor. Authorized zero-length writes retain the prior no-op behavior. The legacy path preserves its previous error and cursor policy.

The exact clean WSL source `/tmp/bnix-qa-rootfs-stream-owner.vQu5dP` independently passed root and both SDK lockfiles, `cargo test --locked --offline -p bnix-rootfs` (116 passed, zero failed, 2.13 seconds), strict host and freestanding Clippy, and freestanding release build, all exit zero. New regressions cover writing with an empty child present and retaining other-process cursor, same-generation checkpoint substitution and uncertain first barrier, exact private source bounds and fresh remount beyond the legacy 128-data-block limit. Durable output is in `target/qa/f2d49b7-evidence/`. This proves portable mounted-owner behavior; no new guest run or native general transport claim was made.
