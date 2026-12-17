# P-707 package transaction lifecycle

The dependency-free `bnix_package::transaction` state machine consumes a validated bound plan and a nonzero service-assigned operation ID. A plan needs an Install or Upgrade action to start. The authorizing service must allocate IDs without reusing any value while an earlier receipt with that ID could arrive, including after restart. It binds the ID to the exact plan, authenticates receipts before handing them to the model, and prevents duplicate execution per ticket. Each pending phase exposes an opaque ticket with the operation ID and phase. An out-of-phase, foreign, or duplicate receipt cannot advance the operation.

Stage and verify each require their own success receipt before a commit can be requested. The commit acknowledgment distinguishes durable activation, definite non-activation, and uncertainty. An uncertain result moves to reconciliation. The service must then explicitly establish durable activation or definite non-activation; it leaves the operation pending if it cannot establish either. A staging or verification failure, or confirmed non-activation, requires a matching rollback acknowledgment. Rollback failure remains a distinct terminal outcome. The service supplies these receipts only once the associated work has stopped.

The model performs no work on storage or the network. The native service still needs caller and receipt authentication, live-state preconditions, content verification, durable and atomic activation, persisted operation identities and state, interruption recovery, and real rollback. The tests validate receipt handling and do not establish filesystem durability or M7 acceptance.

## Verification

Pinned WSL returned exit code 0 for `cargo fmt --all -- --check`, locked offline Cargo metadata, all 41 package tests, strict host and freestanding Clippy, and the locked offline `x86_64-unknown-none` build. Five new cases cover matching durable acknowledgment, reconciliation in both directions, failed phases with failed rollback, same-phase receipts from different operations, and rejection of a Keep-only plan.
