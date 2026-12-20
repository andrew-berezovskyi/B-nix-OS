# M4 range-write interruption handoff

## Verified checkpoint

The scoped native range-write interruption source is `74658c67e7d60302578f688ca8f55607343042c5`, with the observed two-line kernel panic parser corrected by `51395cf2c2d562c48137a360854d1c97db67fa40` on `codex/m4-dec20-write-at-cuts`. The source base is the lead's `ded66f7592b20c154c45414cee49c4869de04cf9`. The work is limited to the exclusive VM fixture and independent host harness.

- `kernel/src/drivers/pci_read_write_at.rs` records exact attempted and completed writes and barriers. A failed operation emits its specific storage error before the existing fail-stop path. The same read-only reopen verifies the selected checkpoint identities, both predecessor trees, the selected file and exact EOF. For modeled old-generation recovery it also checks that all prospective staging sectors are either blank or the exact complete first-barrier state.
- `tools/qa/virtio_write_at_crash.py` captures both healthy guest pairs through the existing suite and independently encodes the expected raw v1 data, inode, index, root and checkpoint bytes. It reuses the existing NBD/QEMU launcher without modifying older interruption matrices. Every cut checks operation order, applied and acknowledged mutation ordinals, exact guest counters and error phase, fail-stop, the whole durable image, fresh read-only reopen and byte-identical reopening and input fixtures.

## Actual verification

Pinned Rust 1.88.0 under WSL2, strict VM kernel Clippy and exact lock check passed at `74658c6`. The Python harness passed its syntax check. The clean `51395cf` archive rebuilt and tested **four healthy q35/TCG, qemu64, one-BSP, 256 MiB guests** with QEMU exit 33. Both full independently encoded after-images matched. Each of the following eight interruption and fresh-process reopen pairs passed with commit guest exit 35, reopen guest exit 33, and NBD exit 0 in both phases.

| Profile | Boundary and ordinal | Recovered generation | Exactly changed durable absolute LBAs |
| --- | --- | --- | --- |
| Partial overwrite | Before 6 (first FLUSH) | 12 | none |
| Partial overwrite | After 6 | 12 | 78–82 |
| Partial overwrite | Before 8 (second FLUSH) | 12 | 78–82 |
| Partial overwrite | After 8 | 13 | 64, 78–82 |
| EOF gap extension | Before 7 (first FLUSH) | 12 | none |
| EOF gap extension | After 7 | 12 | 78–83 |
| EOF gap extension | Before 9 (second FLUSH) | 12 | 78–83 |
| EOF gap extension | After 9 | 13 | 64, 78–83 |

The initial parser incorrectly expected the panic payload on the same serial line as the prefix. The actual kernel prints the source location and exact panic payload on adjacent lines. The corrected parser requires both. Separately, the first clean corrected run completed the partial before-6 pair, then the partial after-6 guest refused its FLUSH before any configured NBD cut because PIT/TSC calibration was inconsistent. Its actual NBD exit was 1, and that run is recorded as failed. The gap run completed all four pairs successfully. A deliberately separate partial repeat of after-6, before-8 and after-8 passed all three remaining pairs with unchanged guest images, calibration policy, and input fixtures. The calibration inconsistency remains an observed environmental failure and was not removed from the record. The complete default matrix has 34 pairs, of which 26 were not executed here.

Evidence is retained outside the tracked repository in the worker worktree `C:/Users/aa200/.codex/worktrees/m4-dec20-write-at-cuts/OS/target/bnix/write-at-cuts-51395cf/`. The logs `healthy-suite.log`, `partial.log`, `gap.log`, and `partial-repeat.log`, exact exit-code files, `fixture.sha256` and verification logs, serial records and NBD event files preserve the actual results. The earlier parser-format failure is preserved separately in `write-at-cuts-74658c6/`. The healthy source/capture archive is `/home/berezovskyi/bnix-m4-verification/wa-51395cf.cvASvU` in WSL. Temporary run directories can disappear independently of the recorded logs.

## Continue

Run from a clean Linux or WSL2 checkout using verified boot dependencies and pinned Rust. The preparation command runs the healthy suite once and captures the immutable regular-file input and after-images for both profiles in a fresh directory. The replay command uses short fresh paths because Unix socket names have a 108-byte bound.

```sh
python3 tools/qa/virtio_write_at_crash.py --prepare-dir "$CAPTURE_DIR"
python3 tools/qa/virtio_write_at_crash.py --fixture-dir "$CAPTURE_DIR" --run-dir "$NEW_SHORT_RUN_DIR"
```

For a targeted run, specify one profile and unique explicit cuts with `--profile partial --cut before:6 --cut after:6 --cut before:8 --cut after:8`. The gap equivalents use ordinals 7 and 9. A repeat always uses a new run directory, the same verified capture and the same failure and byte oracles. All test disks remain disposable ordinary regular files.

The verified results establish recovery on the explicit volatile/stable NBD interruption model for the selected two-barrier cuts. Native ordinary writable service, streaming write-at and general filesystem acceptance use separate gates. The durable byte model and selected evidence do not establish physical-power-loss durability.
