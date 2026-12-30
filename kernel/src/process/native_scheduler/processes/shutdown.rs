//! Ordinary BSP shutdown admission. No process table reference is needed
//! to reject a busy executor, inbox, or direct-map domain.
use super::{
    completion_inbox::Inbox,
    direct_map::{DirectMap, EditPermit},
    runnable_owner::RunnableOwner,
};

/// Local proof kept live from preflight through the final root release.
/// No scheduler IRQ leaf is retained across hardware or external checks.
#[must_use]
pub(super) struct Permit<'map, Slot> {
    pub(super) cpu: Slot,
    _edit: EditPermit<'map>,
}

impl<Slot> Permit<'_, Slot> {
    /// A failed terminal service call leaves its task live. Retry those
    /// external owners before detaching even one root. Unknown IDs are
    /// idempotent, and an error leaves cleanup authority with the caller.
    pub(super) fn retire_services<R, E>(
        &self,
        records: &[Option<R>],
        mut retire: impl FnMut(&R) -> Result<(), E>,
    ) -> Result<(), E> {
        for record in records.iter().flatten() {
            retire(record)?;
        }
        Ok(())
    }
}

/// The verified, masked BSP is the sole reducer. It cannot wait after the
/// timer is disarmed. Close once; refuse any existing charge without taking
/// a task, touching a service or manufacturing a completion on its behalf.
pub(super) fn preflight<'map, const N: usize, const C: usize, T: Send + 'static, Slot>(
    owners: &RunnableOwner<N, C, N>,
    inbox: &Inbox<T, C>,
    maps: &'map DirectMap<C>,
    queue: usize,
    observe_idle: impl FnOnce() -> Option<Slot>,
) -> Result<Permit<'map, Slot>, &'static str> {
    owners.close_admission();
    let cpu = observe_idle().ok_or("shutdown requires an idle local context")?;
    if !inbox.is_empty() {
        return Err("shutdown with an outstanding native completion");
    }
    // A physical reader can be charged before queue removal. Conversely,
    // a prior Run may have no inbox yet or already have a withdrawn root.
    owners
        .verify_quiescent(queue)
        .map_err(|_| "native shutdown has outstanding execution authority")?;
    let pending = maps
        .try_close()
        .ok_or("shutdown with a native map editor")?;
    let edit = pending
        .try_upgrade()
        .map_err(|_| "shutdown with an active native map loan")?;
    Ok(Permit { cpu, _edit: edit })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::scheduler::{
        ThreadId,
        ownership::{Disposition, Error},
    };

    type Owner = RunnableOwner<2, 2, 2>;
    type Mail = Inbox<usize, 2>;

    fn ready(owner: &Owner, inbox: &Mail, maps: &DirectMap<2>) -> Result<(), &'static str> {
        preflight(owner, inbox, maps, 0, || Some(0)).map(|proof| assert_eq!(proof.cpu, 0))
    }

    #[test]
    fn a_peer_without_an_inactive_root_receipt_blocks_reclamation_even_after_queue_drain() {
        let owner = Owner::new().unwrap();
        let inbox = Mail::new();
        let maps = DirectMap::new();
        let active = maps.try_slice(1).unwrap().bind(1).unwrap();
        assert_eq!(
            active.withdraw(1, || Err::<(), _>("active peer root")),
            Err("active peer root")
        );
        assert!(owner.is_drained() && inbox.is_empty());
        for _ in 0..2 {
            assert_eq!(
                ready(&owner, &inbox, &maps),
                Err("shutdown with an active native map loan")
            );
            assert!(maps.try_spawn().is_none());
        }
    }

    #[test]
    fn external_refusal_keeps_the_edit_and_every_live_record_until_retry_finishes() {
        let owner = Owner::new().unwrap();
        let inbox = Mail::new();
        let maps = DirectMap::new();
        let permit = preflight(&owner, &inbox, &maps, 0, || Some(0)).unwrap();
        let live = [Some(0), None, Some(1), Some(2)];
        let mut attempts = [0; 3];
        // Model the real terminal callback before shutdown: an unknown
        // external owner is harmless; a refused owner is still present.
        let mut retire = |id: &usize| {
            attempts[*id] += 1;
            if *id == 1 && attempts[*id] <= 2 {
                Err("external retirement failed")
            } else {
                Ok(())
            }
        };
        assert!(retire(&1).is_err());
        let cleanup = permit.retire_services(&live, retire);
        assert_eq!(cleanup, Err("external retirement failed"));
        assert_eq!(attempts, [1, 2, 0]);
        assert_eq!(live, [Some(0), None, Some(1), Some(2)]);
        assert!(maps.try_slice(0).is_err());
        assert!(maps.try_spawn().is_none());
        drop(permit);
    }

    #[test]
    fn unissued_slice_charge_refuses_cleanup_without_revoking_live_membership() {
        let owner = Owner::new().unwrap();
        let inbox = Mail::new();
        let maps = DirectMap::new();
        let id = ThreadId::new(7).unwrap();
        owner.register_balanced(id, 1).unwrap();
        let held = maps.try_slice(0).unwrap();
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("shutdown with an active native map loan")
        );
        assert_eq!(owner.dispatch(0), Err(Error::CpuUnavailable));
        assert_eq!(owner.is_empty(0), Ok(false));
        assert!(!owner.is_drained());
        assert!(maps.try_spawn().is_none());
        drop(held);
        let proof = preflight(&owner, &inbox, &maps, 0, || Some(0)).unwrap();
        assert_eq!(proof.cpu, 0);
        assert!(maps.try_slice(0).is_err());
        assert!(maps.try_spawn().is_none());
        owner.revoke_inactive(0).unwrap();
        assert!(owner.is_drained());
        drop(proof);
        assert!(maps.try_slice(0).is_ok());
    }

    #[test]
    fn writer_refusal_cannot_cancel_an_existing_request_or_reopen_a_permit() {
        let owner = Owner::new().unwrap();
        let inbox = Mail::new();
        let maps = DirectMap::new();
        let waiting = maps.try_close().unwrap();
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("shutdown with a native map editor")
        );
        let Ok(editor) = waiting.try_upgrade() else {
            panic!("a second writer disturbed the first request");
        };
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("shutdown with a native map editor")
        );
        assert!(maps.try_slice(0).is_err());
        drop(editor);
        assert_eq!(ready(&owner, &inbox, &maps), Ok(()));
    }

    #[test]
    fn idle_inbox_and_unpublished_run_rejections_precede_mapping_ownership() {
        let owner = Owner::new().unwrap();
        let inbox = Mail::new();
        let maps = DirectMap::new();
        owner
            .register_balanced(ThreadId::new(9).unwrap(), 1)
            .unwrap();
        let run = owner.dispatch(0).unwrap().unwrap();
        let active = maps.try_slice(0).unwrap().bind(0).unwrap();
        let (ticket, receiver) = inbox.reserve_pair(0, 0, run.generation()).unwrap();
        assert!(matches!(
            preflight(&owner, &inbox, &maps, 0, || None::<usize>),
            Err("shutdown requires an idle local context")
        ));
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("shutdown with an outstanding native completion")
        );
        ticket.publish(21).unwrap();
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("shutdown with an outstanding native completion")
        );
        assert_eq!(receiver.try_receive().ok(), Some(21));
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("native shutdown has outstanding execution authority")
        );
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert_eq!(
            ready(&owner, &inbox, &maps),
            Err("shutdown with an active native map loan")
        );
        active.withdraw(0, || Ok::<(), ()>(())).unwrap();
        assert_eq!(ready(&owner, &inbox, &maps), Ok(()));
    }
}
