use super::*;
use crate::{
    Architecture, Dependency, Manifest, Scope, Version,
    catalog_snapshot::Snapshot,
    installed_graph::Target,
    update::{Channel, Coverage},
};

const PACKAGE: &[u8] = b"BNIX-PACKAGE\t1\nid\treader\nversion\t1.0.0\narch\tx86_64\nkind\tlibrary\nscope\tuser\nmin-os\t1.0.0\ntitle\tReader\ndescription\tReader library\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\t-\nicon\t-\nfile\tlib/reader\tdata\t12\t0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";

fn with_plan(test: impl FnOnce(BoundPlan<'_>)) {
    let manifest = [Manifest::parse(PACKAGE).unwrap()];
    let snapshot = Snapshot::new(&manifest, &[Channel::Stable], Coverage::Complete).unwrap();
    let session = snapshot
        .session(
            &[],
            Target {
                architecture: Architecture::X86_64,
                scope: Scope::User,
                os: Version(1, 0, 0),
            },
            Channel::Stable,
        )
        .unwrap();
    test(
        session
            .plan(&[Dependency {
                id: "reader",
                version: Version(1, 0, 0),
            }])
            .unwrap(),
    );
}

fn id(value: u128) -> OperationId {
    OperationId::new(NonZeroU128::new(value).unwrap())
}

fn ticket(transaction: &Transaction<'_>, phase: Phase) -> Ticket {
    let Status::Pending(ticket) = transaction.status() else {
        panic!("expected pending transaction")
    };
    assert_eq!(ticket.phase(), phase);
    ticket
}

fn forward(transaction: &mut Transaction<'_>, phase: Phase, receipt: Receipt) {
    transaction
        .accept(ticket(transaction, phase), receipt)
        .unwrap();
}

fn to_commit(transaction: &mut Transaction<'_>) {
    forward(transaction, Phase::Stage, Receipt::Staged);
    forward(transaction, Phase::Verify, Receipt::Verified);
}

#[test]
fn only_matching_durable_commit_receipt_finishes_install() {
    with_plan(|plan| {
        let mut transaction = Transaction::new(plan, id(1)).unwrap();
        let stage = ticket(&transaction, Phase::Stage);
        assert_eq!(stage.operation().value().get(), 1);
        assert_eq!(
            transaction.plan().steps().next().unwrap().release.id,
            "reader"
        );
        let durable = Receipt::Commit(Commit::Durable);
        assert_eq!(transaction.accept(stage, durable), Err(Error::WrongReceipt));
        to_commit(&mut transaction);
        let commit = ticket(&transaction, Phase::Commit);
        assert_eq!(transaction.accept(stage, durable), Err(Error::StaleTicket));
        assert_eq!(transaction.status(), Status::Pending(commit));
        transaction.accept(commit, durable).unwrap();
        assert_eq!(transaction.status(), Status::Committed);
        assert_eq!(transaction.accept(commit, durable), Err(Error::StaleTicket));
    });
}

#[test]
fn unknown_commit_cannot_roll_back_without_service_reconciliation() {
    for observed in [Reconciliation::Durable, Reconciliation::NotApplied] {
        with_plan(|plan| {
            let mut transaction = Transaction::new(plan, id(1)).unwrap();
            to_commit(&mut transaction);
            let commit = ticket(&transaction, Phase::Commit);
            transaction
                .accept(commit, Receipt::Commit(Commit::Uncertain))
                .unwrap();
            let resolve = ticket(&transaction, Phase::ReconcileCommit);
            assert_eq!(
                transaction.accept(commit, Receipt::Commit(Commit::NotApplied)),
                Err(Error::StaleTicket)
            );
            assert_eq!(
                transaction.accept(resolve, Receipt::RolledBack),
                Err(Error::WrongReceipt)
            );
            assert_eq!(transaction.status(), Status::Pending(resolve));
            transaction
                .accept(resolve, Receipt::Reconciled(observed))
                .unwrap();
            match observed {
                Reconciliation::Durable => assert_eq!(transaction.status(), Status::Committed),
                Reconciliation::NotApplied => {
                    forward(
                        &mut transaction,
                        Phase::Rollback(Cause::CommitNotApplied),
                        Receipt::RolledBack,
                    );
                    assert_eq!(
                        transaction.status(),
                        Status::RolledBack(Cause::CommitNotApplied)
                    );
                }
            }
        });
    }
}

#[test]
fn negative_stage_verify_and_commit_results_require_rollback_acknowledgment() {
    for (phase, receipt, cause) in [
        (Phase::Stage, Receipt::StageFailed, Cause::StageFailed),
        (
            Phase::Verify,
            Receipt::VerificationFailed,
            Cause::VerificationFailed,
        ),
        (
            Phase::Commit,
            Receipt::Commit(Commit::NotApplied),
            Cause::CommitNotApplied,
        ),
    ] {
        with_plan(|plan| {
            let mut transaction = Transaction::new(plan, id(1)).unwrap();
            if phase != Phase::Stage {
                forward(&mut transaction, Phase::Stage, Receipt::Staged);
            }
            if phase == Phase::Commit {
                forward(&mut transaction, Phase::Verify, Receipt::Verified);
            }
            forward(&mut transaction, phase, receipt);
            let rollback = ticket(&transaction, Phase::Rollback(cause));
            transaction
                .accept(rollback, Receipt::RollbackFailed)
                .unwrap();
            assert_eq!(transaction.status(), Status::RollbackFailed(cause));
            assert_eq!(
                transaction.accept(rollback, Receipt::RolledBack),
                Err(Error::StaleTicket)
            );
        });
    }
}

#[test]
fn receipt_from_another_transaction_with_same_phase_is_stale() {
    with_plan(|first| {
        with_plan(|second| {
            let mut first = Transaction::new(first, id(1)).unwrap();
            let second = Transaction::new(second, id(2)).unwrap();
            let foreign = ticket(&second, Phase::Stage);
            assert_eq!(
                first.accept(foreign, Receipt::Staged),
                Err(Error::StaleTicket)
            );
            forward(&mut first, Phase::Stage, Receipt::Staged);
        })
    });
}

#[test]
fn keep_only_metadata_does_not_start_a_transaction() {
    let manifests = [Manifest::parse(PACKAGE).unwrap()];
    let snapshot = Snapshot::new(&manifests, &[Channel::Stable], Coverage::Complete).unwrap();
    let session = snapshot
        .session(
            &manifests,
            Target {
                architecture: Architecture::X86_64,
                scope: Scope::User,
                os: Version(1, 0, 0),
            },
            Channel::Stable,
        )
        .unwrap();
    let keep = session
        .plan(&[Dependency {
            id: "reader",
            version: Version(1, 0, 0),
        }])
        .unwrap();
    assert_eq!(Transaction::new(keep, id(1)).err(), Some(Error::NoChanges));
}
