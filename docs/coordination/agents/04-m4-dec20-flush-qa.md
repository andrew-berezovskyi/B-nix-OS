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
