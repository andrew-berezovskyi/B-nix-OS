# Ordinary staged WRITE I/O-error lifecycle

Source base: `b4e84f0513eb1b0fb0aa2b99e0d818787b26c5e0`. This isolated test-only fault mode uses the existing explicitly admitted tag `0x38` ordinary 2 MiB Q35 regular-file fixture and unchanged guest time limits. It introduces the private `rw-stage-failure` command; the previous `rw-flush-failure` command, exact FLUSH EIO and deadline timeout checks remain separate. The scoped ordinary WRITE error branch emits the original typed device error and completed/attempted counters before returning that same error. It changes neither block admission nor publication state.

The disposable NBD backend accepts the first actual WRITE to staging without a barrier. It rejects the second staged WRITE with EIO before applying any of its bytes, then rejects all later mutations. Its dedicated runner requires exact absolute LBAs 78 and 79, one staged successful reply, a typed `Request(Io)` error with one completed WRITE and no completed FLUSH, no later guest queue notification or completion, and only the existing two rejected backend FLUSHs after a measured host-stop boundary. The private shell checks native EIO, no further usable mounted descriptor operations, unchanged read sentinel, close and ordinary residual descriptor retirement. Exact recovery-required logical retirement must preserve generation 12/root8/root CRC `98ad1176`, followed by verified physical cleanup and the original terminal error without BOOT_OK. A separate fresh read-only guest must read all original 600 report bytes. The complete original and recovered disk SHA-256 must remain `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8`. This is a completed device WRITE error with no durable publication; it is not a partially successful user write or a power-loss claim.

## Current evidence

- `python3 -B -m unittest discover -s tools/qa -p test_durability_nbd.py -v` in WSL: 10/10, 3.124 s, exit 0. The newly added protocol test distinguishes one staged successful sector, a second refused sector, later rejected WRITE/FLUSH, and unchanged durable media. The independent verdict tests reject wrong typed error, wrong stage/count, absent/incorrect stop boundary, applied failed sector, extra mutation, erroneous FLUSH and late guest queue notification. Existing cut, FLUSH-EIO and held deadline tests also pass.
- `cargo fmt --all -- --check` in WSL: exit 0. `git diff --check`: exit 0.
- Native target compilation, actual guest and exact full-image verdicts on this revision are pending the scheduled exclusive test window. Do not mark this ordinary profile accepted yet. No guest transport or host timeout changes were introduced.

## Continuation

1. Run exact lock, focused strict host/target checks and the existing `cargo xtask test --suite storage-write-service` builder/controls on this isolated source when the execution window is granted.
2. Run `cargo xtask test --suite storage-lifecycle` to verify the stock image rejects the additional private command.
3. Run `python3 -B tools/qa/native_volume_release_failure.py --expect-write-error --write-iso target/bnix/storage-native-write/bnix.iso --read-iso target/bnix/storage-service/bnix.iso --initial-dir target/bnix/storage-native-write --run-dir <fresh-short-linux-path>` with a fresh short private Linux directory. Retain actual failure or success results, serial, NBD and QEMU traces, exact virtual images, input and output hashes. Preserve actual first verdict; no timeout or predicate relaxation.

## Completed ordinary guest validation

Exact source `fd5eedd9d3cf18cd4b6c653ea69efa9a93a50ad7`. The exact `check-lock.sh --ref HEAD` check exited 0. The one-job offline locked strict Clippy checks for xtask all targets, ordinary RW and RO kernel release profiles, and both stock and private native shell release profiles exited 0. The three existing Limine boot dependencies were individually copied from previously verified local assets only after matching the pinned SHA-256 manifest. The ordinary builders verified those hashes on every build. No guest deadline or readiness change was made.

Both existing control suites passed all ordinary cases with command exit 0 and verified complete media:

| Exact command and profile | qemu64 | max |
| --- | --- | --- |
| `cargo xtask test --suite storage-write-service`, commit | 14.77 s | 14.87 s |
| same, fresh read-only reopen | 15.45 s | 13.86 s |
| same, read-only device refusal | 14.67 s | 14.79 s |
| `cargo xtask test --suite storage-lifecycle`, attached descriptor retirement | 15.36 s | 14.54 s |
| same, stock private command refusal | 8.77 s | 8.49 s |

The healthy native-write pair's final whole-image SHA-256 was `f22720d80c30d8db5a1951048df7ecf93fbf4da5187584b4861ca72c9c91b3f0` on both CPUs; both unmodified refusal images matched the original `084f456c1b64e466ca2fea39c20dbb8789f928e71477b91fcc6c6d2c1cb7faa8`. Both stock controls emitted exactly 36 unknown-command responses with the new private command absent.

The exact dedicated `--expect-write-error` command above exited 0. Both actual independent Q35/TCG CPU pairs passed. QEMU was stopped by the host only after the verified terminal guest verdict, so the recorded process exits are host-stop exit codes, not guest debug-exit numbers.

| CPU | Failure/reopen elapsed | Host stop/terminal observed | QEMU and NBD exits |
| --- | --- | --- | --- |
| qemu64 | 4.03 / 3.53 s | 1 / 1 | 0 / 0 in each run |
| max | 3.36 / 3.15 s | 1 / 1 | 0 / 0 in each run |

Both actual guest WRITE failures reported `lba=15 completed_writes=1 completed_flushes=0 attempted_writes=2 poisoned=1 error=Request(Io)`. Backend ordinal 1 staged LBA 78, acknowledged it without making it durable, and ordinal 2 refused the 512-byte WRITE at LBA 79 before applying its bytes. Both QEMU traces recorded 159 device completions, exactly one final status 1, and no guest queue notification or completion afterward. On qemu64, the relative monotonic times from the first request were first reply 80,207 ns, second request 591,549 ns, error reply 644,480 ns, host stop 24,642,694 ns, and rejected teardown FLUSH requests 33,502,936 / 35,502,362 ns. On max, these times were 56,912 ns, 310,551 ns, 337,802 ns, 32,847,350 ns, and 41,211,771 / 42,520,020 ns respectively. Both teardown FLUSHs were rejected with EIO, after the measured host stop, and followed by disconnect. No guest FLUSH, applied second WRITE or durable mutation occurred.

The failed ordinary owner reached the explicit private success marker for observed EIO handling, child reap status 23, INIT frame retirement, `recovery_required=1` with zero owners/descriptors and original generation 12/root 8/CRC `98ad1176`, exactly one implicitly retired open descriptor, restored PCI selector, disabled decode/BME, restored BAR/MMIO/frames, the original classified boot error and expected panic. Neither failed guest reported BOOT_OK or a healthy mounted-owner result. The fresh read-only guest revalidated the same full 600-byte original report, one descriptor opened and retired, zero residual descriptors, healthy original checkpoint (recovery_required=0), actual transport shutdown and BOOT_OK. The independently rehashed initial and all four durable regular-file images were byte-identical to the pinned original SHA above. The positive controls use separate media. This is actual completed device error handling; numeric native short writes, real power loss and generalized writable media remain separate acceptance gates. Existing FLUSH EIO/timeout predicates passed the unchanged host fixtures and remain mandatory in combined CI; their actual QEMU modes were not repeated in this scoped run.

Artifacts are retained in `target/bnix/ordinary-write-error/` in the QA worktree, `staged-write-error-evidence/` and archived as `staged-write-error-evidence.tar.gz`, SHA-256 `67700a4a15c09bb29ffe3b50ccf5fd541e880b82db0917e755d0a8d53955709b`. The `staged-write-error.sha256` manifest has 54 entries, digest `9b554641eca1ae142ade1138cedfde60c1f844bc7875d530f7662d64f054361f`; all entries were independently verified inside the archive. Native inputs were RW ISO `4e15bf8b01245a625367d0583c3434d81c1c3f8e1f6700746a21d9cf62867283` and ordinary RO ISO `e730f0c8420588aecc1d26a0ddafeb90f53948eaf6681d1ba2e93c0ea3d0cdcf`. Source ISO and selected pristine raw remained unchanged. Original scratch `/tmp/bnix-stage-error.aLWZND/run` was retained. Combined healthy/write/lifecycle/strict/dedicated logs and exact raw data are in the archive. No guest or build process remains active.

Next: lead independent source/artifact review and exact combined CI (add an independent ordinary WRITE-error step using the existing standard builders and existing evidence retention); retain completed EIO, timeout and interruption tests unchanged. No additional hardware authority or native production claim.
