//! VM verification of bounded, epoch-checked xAPIC range shootdowns.

mod state;

use core::arch::asm;
use core::hint::spin_loop;
use core::ptr::{read_volatile, with_exposed_provenance};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::apic;
use crate::{
    arch,
    boot::mp::Boot,
    memory::paging::{TLB_NEW, TLB_OLD, TLB_PAGE},
};
use state::{Epoch, Phase, Range, Slot};

pub(crate) const ENABLED: bool = match option_env!("BNIX_AP_TLB_RANGE_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};
const EPOCHS: u64 = 2;
const PAGES: usize = 2;
const WAIT: usize = 20_000_000;
const REQUEST_WAIT: usize = 250_000_000;

static ROOT: AtomicU64 = AtomicU64::new(0);
static SLOTS: [Slot; u8::MAX as usize] = [const { Slot::new() }; u8::MAX as usize];
static REJECTED: [AtomicBool; u8::MAX as usize] =
    [const { AtomicBool::new(false) }; u8::MAX as usize];

fn epoch(value: u64) -> Epoch {
    Epoch::new(value).expect("fixed fixture epoch")
}

fn range() -> Range {
    Range::new(TLB_PAGE, PAGES).expect("fixed kernel probe range")
}

fn wait(slot: &Slot, epoch: Epoch, phase: Phase, bound: usize) -> Result<(), &'static str> {
    for _ in 0..bound {
        if slot.at(epoch, phase) {
            return Ok(());
        }
        if slot.at(epoch, Phase::Failed) {
            return Err("range target rejected the shootdown");
        }
        spin_loop();
    }
    Err("range target timed out")
}

pub(crate) fn run_bsp(
    boot: &Boot,
    mut replace: impl FnMut() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let root = arch::paging::root();
    ROOT.store(root, Ordering::Release);
    let targets = || {
        boot.cpus()
            .iter()
            .enumerate()
            .filter_map(|(slot, &id)| (slot != boot.bsp()).then_some(id))
    };
    apic::with_bsp_lapic(boot, |lapic| {
        for generation in 1..=EPOCHS {
            let stamp = epoch(generation);
            for id in targets() {
                if !SLOTS[id as usize].publish(stamp) {
                    return Err("range epoch overlap");
                }
            }
            for id in targets() {
                wait(&SLOTS[id as usize], stamp, Phase::Warm, WAIT)?;
            }
            // Replace the whole range before releasing any target into its gate.
            // Both physical backings stay pinned across both requests.
            replace()?;
            for id in targets() {
                if !SLOTS[id as usize].arm(stamp) {
                    return Err("range target cannot arm");
                }
                lapic.send(id)?;
            }
            for id in targets() {
                wait(&SLOTS[id as usize], stamp, Phase::Ack, WAIT)?;
            }
        }
        Ok(())
    })?;
    if arch::paging::root() != root
        || targets().any(|id| !REJECTED[id as usize].load(Ordering::Acquire))
    {
        return Err("range root changed or stale epoch was not rejected");
    }
    Ok(())
}

pub(super) fn run_ap(id: u32) -> bool {
    let slot = &SLOTS[id as usize];
    let Ok(lapic) = apic::local_ap(id) else {
        return false;
    };
    if !apic::prepare_ap(&lapic) {
        return false;
    }
    for generation in 1..=EPOCHS {
        let stamp = epoch(generation);
        let result = ap_round(slot, stamp, id);
        if result.is_err() {
            slot.fail(stamp);
            return false;
        }
    }
    true
}

fn ap_round(slot: &Slot, stamp: Epoch, id: u32) -> Result<(), &'static str> {
    wait(slot, stamp, Phase::Published, REQUEST_WAIT)?;
    let root = ROOT.load(Ordering::Acquire);
    if !arch::paging::interrupts_disabled() || arch::paging::root() != root {
        return Err("range target is not on the published supervisor root");
    }
    if let Some(previous) = stamp.previous() {
        if slot.acknowledge(previous) {
            return Err("obsolete generation accepted");
        }
        REJECTED[id as usize].store(true, Ordering::Release);
    }
    if !matches_range(&range(), before(stamp)) || !slot.warm(stamp) {
        return Err("range target could not warm both translations");
    }
    for _ in 0..WAIT {
        // SAFETY: The target is on its verified kernel root, owns its stack,
        // and has enabled only the authorized fixed-vector interrupt gate.
        unsafe { asm!("sti", "nop", "cli") };
        if slot.at(stamp, Phase::Serviced) {
            if arch::paging::interrupts_disabled()
                && arch::paging::root() == root
                && slot.acknowledge(stamp)
            {
                return Ok(());
            }
            return Err("range target could not safely acknowledge");
        }
        if slot.at(stamp, Phase::Failed) {
            return Err("range gate rejected the request");
        }
        spin_loop();
    }
    Err("range interrupt timed out")
}

fn before(stamp: Epoch) -> [u64; PAGES] {
    if stamp.previous().is_some() {
        [TLB_NEW, TLB_OLD]
    } else {
        [TLB_OLD, TLB_NEW]
    }
}

fn matches_range(range: &Range, expected: [u64; PAGES]) -> bool {
    let mut matches = true;
    for (page, value) in range.pages().zip(expected) {
        // SAFETY: The root owner maps both supervisor probe pages and keeps
        // the old and replacement backing frames pinned until both epochs ACK.
        matches &= unsafe { read_volatile(with_exposed_provenance::<u64>(page as usize)) } == value;
    }
    matches
}

pub(super) fn handle_irq(id: u32, valid_gate: bool) {
    let slot = &SLOTS[id as usize];
    let Some(stamp) = slot.armed_epoch() else {
        return;
    };
    if !valid_gate || arch::paging::root() != ROOT.load(Ordering::Acquire) {
        slot.fail(stamp);
        return;
    }
    let probe = range();
    let [first, second] = before(stamp);
    let stale = matches_range(&probe, [first, second]);
    probe.pages().for_each(arch::paging::invalidate);
    let updated = matches_range(&probe, [second, first]);
    // Release the last translations too. The next access is either a newly
    // published epoch or no access at all before the owner reclaims the pages.
    probe.pages().for_each(arch::paging::invalidate);
    if stale && updated {
        slot.service(stamp);
    } else {
        slot.fail(stamp);
    }
}
