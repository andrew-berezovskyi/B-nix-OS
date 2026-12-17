# P-802 installer execution handoff

The portable `bnix_installer_model::execution` coordinator consumes a still-confirmed installer wizard. An unconfirmed, live, cancelled, or finished-preview wizard cannot enter it. The caller supplies an authorized operation identity and never reuses it while any earlier receipt might arrive. The approved plan remains tied to one disposable fixture's opaque ID, revision and declared capacity.

The authorized service first revalidates that exact fixture and reports an exclusive lease. A changed fixture or denied lease closes the operation. Starting requires a separate action and issues one execution ticket tied to the operation, phase, fixture and lease. Before issuing that ticket, cancellation closes the operation locally and invalidates pending revalidation. Afterward, cancellation issues a separate lease-bound ticket and remains pending. The first authenticated matching terminal execution or cancellation result closes the operation. Delayed, duplicate, wrong-phase and foreign results cannot overwrite it. An uncertain response requires review. A failure receipt says the executor failed and conveys no guarantee about media state.

Tickets identify requests. The adapter authenticates receipt origin, validates capacity, ownership and disposable status independently, keeps the same exclusive lease alive across revalidation and execution, checks state before activation, and releases or reconciles resources on every path, including grants that arrive after cancellation. The coordinator performs no operations against media. It records executor-reported outcomes and leaves real installation, bootability and M8 acceptance to native tests.

## Verification

Pinned WSL formatting, locked offline metadata, all 12 installer model tests, strict host and freestanding Clippy, and the locked `x86_64-unknown-none` build returned exit code 0. The six new cases cover the approval boundary, changed fixture identity/revision/capacity, wrong phase/operation/lease responses, cancellation before dispatch, both orderings of terminal receipts after cancellation, and failure or uncertainty. No VM or disk was used.
