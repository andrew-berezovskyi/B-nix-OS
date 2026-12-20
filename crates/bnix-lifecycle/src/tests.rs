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
