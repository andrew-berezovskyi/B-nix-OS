# Installer reconciliation after uncertain execution

The installer execution coordinator retains the original operation, approved fixture and exclusive lease when an authenticated execution or cancellation receipt reports uncertainty. It issues a separate read-only reconciliation ticket. A trusted service must authenticate the response and match the original operation, fixture, lease and inquiry phase. Conclusive results attest either durable activation of that operation or that it stopped without activation and cannot activate later. An inconclusive lookup leaves reconciliation pending.

Progress, execution and cancellation receipts issued for earlier phases are stale during reconciliation. A conclusive response closes the inquiry and duplicate receipts cannot change the result. Neither outcome issues a new execution request. A service may need to examine partial work even after confirmed non-activation. Any future retry needs independent review, target validation, authorization, and a fresh operation identity.

The model performs no I/O. The service must retain or safely reconstruct the original lease and operation binding and verify persistent evidence before supplying a conclusive receipt. Native boot and storage recovery remain open.

Pinned WSL formatting, locked offline metadata, all 23 installer tests, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build passed. Two new tests cover both uncertain entry paths, both conclusive outcomes, mismatched operation/fixture/lease/phase, late receipts, replay, and rejected retries. The previous outcome test also verifies that a definite failure remains terminal. No VM or disk was used.
