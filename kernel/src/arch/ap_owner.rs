//! VM proof of IRQ-locked scheduler grants claimed by a nominated AP.

use super::irq_lock::IrqLock;
use crate::{
    boot::mp::Boot,
    process::scheduler::{
        ThreadId,
        ownership::{Disposition, Error, Migration, Owners, Run},
    },
};
use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

pub(crate) const ENABLED: bool = match option_env!("BNIX_AP_OWNERS_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};
const SPINS: usize = 20_000_000;
const READY_SPINS: usize = 250_000_000;
const OK: u8 = 1;
const FAILED: u8 = 2;

struct Batch {
    owners: Owners<2, 8, 2>,
    grants: [Migration; 2],
    right_id: u32,
    right_slot: usize,
    wrong_slot: usize,
}

static SHARED: IrqLock<Option<Batch>> = IrqLock::new(None);
static WRONG_ID: AtomicU32 = AtomicU32::new(u32::MAX);
static ANNOUNCED: AtomicBool = AtomicBool::new(false);
static WRONG: AtomicU8 = AtomicU8::new(0);
static RETURNED: AtomicBool = AtomicBool::new(false);
static RELEASE_ACK: AtomicBool = AtomicBool::new(false);

fn task(index: usize) -> ThreadId {
    ThreadId::new(index as u64 + 1).expect("fixture task index is nonzero")
}

pub(super) fn publish(boot: &Boot, right_id: u32) -> Result<bool, &'static str> {
    let cpus = boot.cpus();
    let bsp = boot.bsp();
    let right_slot = cpus
        .iter()
        .position(|&id| id == right_id)
        .ok_or("grant target missing")?;
    let wrong_ap = cpus
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != bsp && slot != right_slot);
    let wrong_slot = wrong_ap.map_or(bsp, |(slot, _)| slot);
    let mut owners = Owners::new().map_err(|_| "invalid owner topology")?;
    let affinity = (1 << bsp) | (1 << right_slot);
    for index in 0..2 {
        owners
            .register(task(index), affinity, bsp)
            .map_err(|_| "owner registration failed")?;
    }
    let first = owners
        .begin_migration(task(0), bsp, right_slot)
        .map_err(|_| "first grant failed")?;
    let second = owners
        .begin_migration(task(1), bsp, right_slot)
        .map_err(|_| "second grant failed")?;
    if owners
        .dispatch(bsp)
        .map_err(|_| "BSP owner dispatch failed")?
        .is_some()
    {
        return Err("source still dispatches granted job");
    }
    {
        let mut owner = SHARED
            .lock_bounded(SPINS)
            .ok_or("owner publication lock busy")?;
        if owner.is_some() {
            return Err("owner batch already published");
        }
        *owner = Some(Batch {
            owners,
            grants: [first, second],
            right_id,
            right_slot,
            wrong_slot,
        });
    }
    if let Some((_, &id)) = wrong_ap {
        WRONG_ID.store(id, Ordering::Relaxed);
    }
    ANNOUNCED.store(true, Ordering::Release);
    if wrong_ap.is_none() {
        try_wrong()?;
        WRONG.store(OK, Ordering::Release);
    }
    let accepted = (0..SPINS).find_map(|_| match WRONG.load(Ordering::Acquire) {
        0 => {
            spin_loop();
            None
        }
        state => Some(state),
    });
    if accepted != Some(OK) {
        return Err("wrong CPU grant check failed");
    }
    Ok(wrong_ap.is_some())
}

pub(super) fn observe_wrong_actor(id: u32) {
    if wait(READY_SPINS, &ANNOUNCED) && WRONG_ID.load(Ordering::Relaxed) == id {
        let ok = try_wrong().is_ok();
        WRONG.store(if ok { OK } else { FAILED }, Ordering::Release);
    }
}

fn try_wrong() -> Result<(), &'static str> {
    let mut owner = SHARED.lock_bounded(SPINS).ok_or("owner check lock busy")?;
    let Batch {
        owners,
        grants,
        wrong_slot,
        ..
    } = owner.as_mut().ok_or("owner batch absent")?;
    if grants
        .iter()
        .any(|grant| owners.accept(*wrong_slot, grant) != Err(Error::NotOwner))
        || owners
            .dispatch(*wrong_slot)
            .map_err(|_| "wrong CPU dispatch failed")?
            .is_some()
    {
        return Err("wrong CPU acquired native work");
    }
    Ok(())
}

pub(super) fn claim(id: u32, index: usize) -> Result<Run, &'static str> {
    let mut owner = SHARED.lock_bounded(SPINS).ok_or("owner claim lock busy")?;
    let Batch {
        owners,
        grants,
        right_id,
        right_slot,
        ..
    } = owner.as_mut().ok_or("owner batch absent")?;
    if id != *right_id {
        return Err("native run attempted by wrong AP");
    }
    owners
        .accept(*right_slot, &grants[index])
        .map_err(|_| "AP grant acceptance failed")?;
    if owners.accept(*right_slot, &grants[index]) != Err(Error::StaleGrant) {
        return Err("duplicate AP grant was accepted");
    }
    let run = owners
        .dispatch(*right_slot)
        .map_err(|_| "AP dispatch failed")?
        .ok_or("grant has no dispatch")?;
    if run.thread() != task(index)
        || owners
            .dispatch(*right_slot)
            .map_err(|_| "duplicate dispatch check failed")?
            .is_some()
    {
        return Err("wrong or duplicate native work dispatched");
    }
    Ok(run)
}

pub(super) fn retire(id: u32, run: &Run) -> Result<(), &'static str> {
    let mut owner = SHARED
        .lock_bounded(SPINS)
        .ok_or("owner retirement lock busy")?;
    let Batch {
        owners,
        right_id,
        right_slot,
        ..
    } = owner.as_mut().ok_or("owner batch absent")?;
    if id != *right_id {
        return Err("native return attempted by wrong AP");
    }
    owners
        .finish(*right_slot, run, Disposition::Retired)
        .map_err(|_| "AP retirement failed")
}

fn wait(bound: usize, flag: &AtomicBool) -> bool {
    (0..bound).any(|_| {
        let ready = flag.load(Ordering::Acquire);
        if !ready {
            spin_loop();
        }
        ready
    })
}

pub(super) fn await_ack_permission() -> bool {
    RETURNED.store(true, Ordering::Release);
    wait(SPINS, &RELEASE_ACK)
}

pub(super) fn await_retirement() -> bool {
    wait(SPINS, &RETURNED)
}

pub(super) fn permit_ack() {
    RELEASE_ACK.store(true, Ordering::Release);
}
