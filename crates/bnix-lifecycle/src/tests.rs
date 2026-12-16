use super::*;

#[test]
fn parent_reaps_once_and_a_recycled_slot_gets_a_new_pid() {
    let mut table = ProcessTable::<4>::new().unwrap();
    let parent = table.spawn(INIT).unwrap();
    let sibling = table.spawn(INIT).unwrap();
    let child = table.spawn(parent).unwrap();
    assert_eq!(table.spawn(parent), Err(Error::Full));
    assert_eq!(table.reap(sibling, child), Err(Error::NotChild));
    assert_eq!(table.reap(parent, child), Ok(None));
    assert_eq!(
        table.exit(child, ExitStatus::Exited(44)),
        Ok(ExitNotification {
            parent,
            init_adopted_zombie: false,
        })
    );
    assert_eq!(
        table.exit(child, ExitStatus::Exited(77)),
        Err(Error::AlreadyExited)
    );
    assert_eq!(table.spawn(child), Err(Error::ParentExited));
    assert_eq!(table.reap(parent, child), Ok(Some(ExitStatus::Exited(44))));
    assert_eq!(table.reap(parent, child), Err(Error::Missing));
    assert!(table.spawn(parent).unwrap() > child);
}

#[test]
fn init_adopts_both_live_and_exited_orphans() {
    let mut table = ProcessTable::<4>::new().unwrap();
    let parent = table.spawn(INIT).unwrap();
    let live = table.spawn(parent).unwrap();
    let zombie = table.spawn(parent).unwrap();
    let fault = ExitStatus::Fault {
        vector: 6,
        error: 0,
    };
    assert_eq!(
        table.exit(zombie, fault),
        Ok(ExitNotification {
            parent,
            init_adopted_zombie: false,
        })
    );
    assert_eq!(
        table.exit(parent, ExitStatus::InvalidReturn),
        Ok(ExitNotification {
            parent: INIT,
            init_adopted_zombie: true,
        })
    );
    assert_eq!(table.reap(parent, zombie), Err(Error::ParentExited));
    assert_eq!(table.reap(INIT, zombie), Ok(Some(fault)));
    assert_eq!(table.reap(INIT, live), Ok(None));
    assert_eq!(
        table.exit(live, ExitStatus::Exited(0)),
        Ok(ExitNotification {
            parent: INIT,
            init_adopted_zombie: false,
        })
    );
    assert_eq!(table.reap(INIT, live), Ok(Some(ExitStatus::Exited(0))));
    assert_eq!(
        table.reap(INIT, parent),
        Ok(Some(ExitStatus::InvalidReturn))
    );
}

#[test]
fn protects_init_and_checks_id_exhaustion_before_publishing() {
    assert_eq!(ProcessTable::<0>::new().err(), Some(Error::Full));
    let mut table = ProcessTable::<2>::new().unwrap();
    assert_eq!(
        table.exit(INIT, ExitStatus::Exited(0)),
        Err(Error::InitialProcess)
    );
    assert_eq!(table.reap(INIT, INIT), Err(Error::NotChild));
    table.last = Pid::new(i64::MAX as u64 - 1).unwrap();
    let last = table.spawn(INIT).unwrap();
    assert_eq!(last.get(), i64::MAX as u64);
    table.exit(last, ExitStatus::Exited(0)).unwrap();
    assert_eq!(table.reap(INIT, last), Ok(Some(ExitStatus::Exited(0))));
    assert_eq!(table.spawn(INIT), Err(Error::IdExhausted));
    assert!(table.slots[1].is_none());
}
