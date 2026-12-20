use super::*;

const BOOT: Credentials = Credentials {
    uid: 1000,
    gid: 1000,
};
const CHILD: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};

#[test]
fn parent_reaps_once_and_a_recycled_slot_gets_a_new_pid() {
    let mut table = ProcessTable::<4>::new(BOOT).unwrap();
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
    let mut table = ProcessTable::<4>::new(BOOT).unwrap();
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
    assert_eq!(ProcessTable::<0>::new(BOOT).err(), Some(Error::Full));
    let mut table = ProcessTable::<2>::new(BOOT).unwrap();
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

#[test]
fn trusted_admission_binds_credentials_and_default_spawn_inherits() {
    let mut table = ProcessTable::<4>::new(BOOT).unwrap();
    let inherited = table.spawn(INIT).unwrap();
    let assigned = table.spawn_with_credentials(INIT, CHILD).unwrap();
    let descendant = table.spawn(assigned).unwrap();
    assert_eq!(table.credentials(INIT), Ok(BOOT));
    assert_eq!(table.credentials(inherited), Ok(BOOT));
    assert_eq!(table.credentials(assigned), Ok(CHILD));
    assert_eq!(table.credentials(descendant), Ok(CHILD));
    let last = table.last;
    assert_eq!(
        table.spawn_with_credentials(assigned, BOOT),
        Err(Error::Full)
    );
    assert_eq!(table.last, last);
    assert_eq!(table.credentials(assigned), Ok(CHILD));
    assert_eq!(
        table.credentials(last.checked_add(1).unwrap()),
        Err(Error::Missing)
    );
}

#[test]
fn adoption_and_pid_recycling_cannot_reassign_credentials() {
    let mut table = ProcessTable::<4>::new(BOOT).unwrap();
    let parent = table.spawn_with_credentials(INIT, CHILD).unwrap();
    let orphan = table.spawn(parent).unwrap();
    table.exit(parent, ExitStatus::Exited(0)).unwrap();
    assert_eq!(table.credentials(parent), Err(Error::AlreadyExited));
    assert_eq!(table.spawn(parent), Err(Error::ParentExited));
    assert_eq!(
        table.spawn_with_credentials(parent, BOOT),
        Err(Error::ParentExited)
    );
    assert_eq!(table.credentials(orphan), Ok(CHILD));
    assert_eq!(table.reap(INIT, parent), Ok(Some(ExitStatus::Exited(0))));
    assert_eq!(table.credentials(parent), Err(Error::Missing));
    let replacement = table.spawn(INIT).unwrap();
    assert!(replacement > orphan);
    assert_eq!(table.credentials(replacement), Ok(BOOT));
    assert_eq!(table.credentials(orphan), Ok(CHILD));
    let descendant = table.spawn(orphan).unwrap();
    assert_eq!(table.credentials(descendant), Ok(CHILD));
    assert_eq!(
        table.spawn_with_credentials(parent, BOOT),
        Err(Error::Missing)
    );
    table.exit(orphan, ExitStatus::Exited(23)).unwrap();
    assert_eq!(table.credentials(orphan), Err(Error::AlreadyExited));
    assert_eq!(table.credentials(descendant), Ok(CHILD));
}

#[test]
fn initial_supervisor_retirement_closes_credentials_admission_and_reaping() {
    let mut table = ProcessTable::<2>::new(BOOT).unwrap();
    let child = table.spawn_with_credentials(INIT, CHILD).unwrap();
    table.exit(child, ExitStatus::Exited(7)).unwrap();
    assert!(!table.shutdown_complete());
    assert_eq!(table.reap(INIT, child), Ok(Some(ExitStatus::Exited(7))));
    assert!(!table.shutdown_complete());
    assert_eq!(table.credentials(INIT), Ok(BOOT));
    assert_eq!(table.retire_init(ExitStatus::Exited(23)), Ok(()));
    assert!(table.shutdown_complete());
    assert_eq!(table.credentials(INIT), Err(Error::AlreadyExited));
    assert_eq!(table.spawn(INIT), Err(Error::ParentExited));
    assert_eq!(
        table.spawn_with_credentials(INIT, CHILD),
        Err(Error::ParentExited)
    );
    assert_eq!(table.reap(INIT, child), Err(Error::ParentExited));
    assert_eq!(
        table.exit(INIT, ExitStatus::InvalidReturn),
        Err(Error::InitialProcess)
    );
    assert_eq!(
        table.retire_init(ExitStatus::InvalidReturn),
        Err(Error::AlreadyExited)
    );
    assert_eq!(
        table.slots[0].unwrap().outcome,
        Some(ExitStatus::Exited(23))
    );
    assert_eq!(table.last, child);
    assert!(table.shutdown_complete());
}

#[test]
fn early_initial_supervisor_exit_is_terminal_without_fabricating_child_cleanup() {
    let mut table = ProcessTable::<4>::new(BOOT).unwrap();
    let live = table.spawn_with_credentials(INIT, CHILD).unwrap();
    let zombie = table.spawn(INIT).unwrap();
    table.exit(zombie, ExitStatus::Exited(3)).unwrap();
    let fault = ExitStatus::Fault {
        vector: 6,
        error: 0,
    };
    assert_eq!(table.retire_init(fault), Ok(()));
    assert_eq!(table.credentials(INIT), Err(Error::AlreadyExited));
    assert_eq!(table.spawn(INIT), Err(Error::ParentExited));
    assert_eq!(table.reap(INIT, zombie), Err(Error::ParentExited));
    assert_eq!(table.reap(INIT, live), Err(Error::ParentExited));
    assert_eq!(table.credentials(live), Ok(CHILD));
    assert_eq!(table.credentials(zombie), Err(Error::AlreadyExited));
    let records = [INIT, live, zombie].map(|id| table.slots[table.index(id).unwrap()].unwrap());
    assert_eq!(records[0].outcome, Some(fault));
    assert_eq!((records[1].parent, records[1].outcome), (INIT, None));
    assert_eq!(
        (records[2].parent, records[2].outcome),
        (INIT, Some(ExitStatus::Exited(3)))
    );
    assert_eq!(table.last, zombie);
    assert!(!table.shutdown_complete());
}

#[test]
fn spawn_preflight_predicts_without_publishing_or_consuming_a_pid() {
    let mut table = ProcessTable::<2>::new(BOOT).unwrap();
    let predicted = table.preflight_spawn(INIT).unwrap();
    assert_eq!(table.preflight_spawn(INIT), Ok(predicted));
    assert_eq!(table.last, INIT);
    assert_eq!(table.credentials(predicted), Err(Error::Missing));
    assert!(table.slots[1].is_none());
    assert_eq!(table.preflight_spawn(predicted), Err(Error::Missing));
    assert_eq!(table.spawn_with_credentials(INIT, CHILD), Ok(predicted));
    assert_eq!(table.credentials(predicted), Ok(CHILD));
    assert_eq!(table.preflight_spawn(INIT), Err(Error::Full));
    table.exit(predicted, ExitStatus::Exited(0)).unwrap();
    assert_eq!(table.preflight_spawn(predicted), Err(Error::ParentExited));
    assert_eq!(table.last, predicted);
    table.reap(INIT, predicted).unwrap();
    let replacement = table.preflight_spawn(INIT).unwrap();
    assert!(replacement > predicted);
    assert_eq!(table.credentials(replacement), Err(Error::Missing));
    assert_eq!(table.spawn(INIT), Ok(replacement));
    assert_eq!(table.credentials(replacement), Ok(BOOT));
}

#[test]
fn spawn_preflight_reports_final_identity_and_never_wraps_after_exhaustion() {
    let mut table = ProcessTable::<2>::new(BOOT).unwrap();
    table.last = Pid::new(i64::MAX as u64 - 1).unwrap();
    let final_pid = Pid::new(i64::MAX as u64).unwrap();
    assert_eq!(table.preflight_spawn(INIT), Ok(final_pid));
    assert_eq!(table.last.get(), i64::MAX as u64 - 1);
    assert!(table.slots[1].is_none());
    assert_eq!(table.spawn(INIT), Ok(final_pid));
    table.exit(final_pid, ExitStatus::Exited(0)).unwrap();
    table.reap(INIT, final_pid).unwrap();
    assert_eq!(table.preflight_spawn(INIT), Err(Error::IdExhausted));
    assert_eq!(table.spawn(INIT), Err(Error::IdExhausted));
    assert_eq!(table.last, final_pid);
    assert!(table.slots[1].is_none());
}
