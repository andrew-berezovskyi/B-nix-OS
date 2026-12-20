//! Disposable hardware park/wake proof for the BSP-to-AP mailbox.

use super::{apic, paging, serial};
use crate::boot::mp::Boot;
use core::arch::global_asm;
use core::hint::spin_loop;
use core::mem::size_of;
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};

pub(crate) const ENABLED: bool = match option_env!("BNIX_AP_WAKE_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};
pub(super) const ROUNDS: u8 = 2;
const MAX_ROUNDS: u8 = 4;
const FAILED: u8 = u8::MAX;
const WAIT_SPINS: usize = 20_000_000;
const REQUEST_SPINS: usize = 250_000_000;

struct Mailbox {
    payload: AtomicU64,
    top: AtomicU64,
    bytes: AtomicU64,
    rounds: AtomicU8,
    published: AtomicU8,
    armed: AtomicU8,
    sent: AtomicU8,
    interrupt: AtomicU8,
    ack: AtomicU8,
}

impl Mailbox {
    const fn new() -> Self {
        Self {
            payload: AtomicU64::new(0),
            top: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            rounds: AtomicU8::new(0),
            published: AtomicU8::new(0),
            armed: AtomicU8::new(0),
            sent: AtomicU8::new(0),
            interrupt: AtomicU8::new(0),
            ack: AtomicU8::new(0),
        }
    }
}

static MAIL: [Mailbox; u8::MAX as usize] = [const { Mailbox::new() }; u8::MAX as usize];

global_asm!(include_str!("ap_wake.S"));

unsafe extern "C" {
    fn bnix_ap_wake_sleep();
    pub(crate) fn bnix_ap_wake_gate();
    static bnix_ap_wake_resume: u8;
}

fn payload(id: u32, generation: u8) -> u64 {
    0xb409_cafe_1200_0000 | (u64::from(id) << 8) | u64::from(generation)
}

fn wait(cell: &AtomicU8, generation: u8, bound: usize) -> Result<(), &'static str> {
    for _ in 0..bound {
        match cell.load(Ordering::Acquire) {
            observed if observed == generation => return Ok(()),
            FAILED => return Err("AP wake target rejected the generation"),
            _ => spin_loop(),
        }
    }
    Err("AP wake generation timed out")
}

pub(crate) fn run_bsp(boot: &Boot) -> Result<(), &'static str> {
    if boot.cpus().len() < 2 {
        return Err("AP wake requires at least one AP");
    }
    apic::with_bsp_lapic(boot, |lapic| {
        for (slot, &id) in boot.cpus().iter().enumerate() {
            if slot == boot.bsp() {
                continue;
            }
            for generation in 1..=ROUNDS {
                send_generation(lapic, id, generation)?;
            }
        }
        Ok(())
    })?;
    let cpus = boot.cpus().len();
    let aps = cpus - 1;
    let rounds = ROUNDS;
    let total = aps * usize::from(rounds);
    serial::line(format_args!(
        "BNIX_AP_WAKE_OK cpus={cpus} aps={aps} rounds={rounds} requests={total} wakes={total} acks={total} if=masked"
    ));
    Ok(())
}

pub(super) fn send_generation(
    lapic: &apic::Lapic,
    id: u32,
    generation: u8,
) -> Result<(), &'static str> {
    send_generation_during(lapic, id, generation, || Ok(()))
}

pub(super) fn send_generation_during(
    lapic: &apic::Lapic,
    id: u32,
    generation: u8,
    during: impl FnOnce() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    send_generation_armed(lapic, id, generation, || Ok(()), during)
}

pub(super) fn send_generation_armed(
    lapic: &apic::Lapic,
    id: u32,
    generation: u8,
    when_armed: impl FnOnce() -> Result<(), &'static str>,
    during: impl FnOnce() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mailbox = &MAIL[id as usize];
    if !(1..=MAX_ROUNDS).contains(&generation)
        || mailbox.published.load(Ordering::Acquire) != generation - 1
        || mailbox.ack.load(Ordering::Acquire) != generation - 1
        || (generation > 1 && mailbox.rounds.load(Ordering::Acquire) < generation)
    {
        return Err("AP wake generation is stale or unauthorized");
    }
    mailbox
        .payload
        .store(payload(id, generation), Ordering::Relaxed);
    mailbox.published.store(generation, Ordering::Release);
    wait(&mailbox.armed, generation, WAIT_SPINS)?;
    when_armed()?;
    lapic.send(id)?;
    mailbox.sent.store(generation, Ordering::Release);
    during()?;
    wait(&mailbox.ack, generation, WAIT_SPINS)
}

pub(crate) fn run_ap(id: u32, stack_top: u64, stack_bytes: u64) {
    run_jobs(id, stack_top, stack_bytes, ROUNDS, |_| Ok(()));
}

pub(super) fn run_jobs(
    id: u32,
    stack_top: u64,
    stack_bytes: u64,
    rounds: u8,
    job: impl FnMut(u8) -> Result<(), &'static str>,
) {
    run_jobs_armed(id, stack_top, stack_bytes, rounds, |_| Ok(()), job);
}

pub(super) fn run_jobs_armed(
    id: u32,
    stack_top: u64,
    stack_bytes: u64,
    rounds: u8,
    arm: impl FnMut(u8) -> Result<(), &'static str>,
    job: impl FnMut(u8) -> Result<(), &'static str>,
) {
    let mailbox = &MAIL[id as usize];
    let result = run_generations(id, mailbox, stack_top, stack_bytes, rounds, arm, job);
    mailbox.rounds.store(0, Ordering::Release);
    if result.is_err() {
        mailbox.armed.store(FAILED, Ordering::Release);
        mailbox.ack.store(FAILED, Ordering::Release);
    }
}

fn run_generations(
    id: u32,
    mailbox: &Mailbox,
    top: u64,
    bytes: u64,
    rounds: u8,
    mut arm: impl FnMut(u8) -> Result<(), &'static str>,
    mut job: impl FnMut(u8) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let lapic = apic::local_ap(id)?;
    if !(1..=MAX_ROUNDS).contains(&rounds)
        || !apic::prepare_ap(&lapic)
        || !paging::interrupts_disabled()
    {
        return Err("AP wake cannot establish isolated interrupt ownership");
    }
    mailbox.top.store(top, Ordering::Relaxed);
    mailbox.bytes.store(bytes, Ordering::Relaxed);
    // The checked AP authorizes only this finite dispatch scope. Every
    // armed generation release publishes this immutable bound to its gate.
    mailbox.rounds.store(rounds, Ordering::Release);
    for generation in 1..=rounds {
        wait(&mailbox.published, generation, REQUEST_SPINS)?;
        arm(generation)?;
        mailbox.armed.store(generation, Ordering::Release);
        if generation == 1 {
            // Force the sender ahead of STI while IF is clear. The interrupt
            // must still wake at the HLT return RIP, even if already pending.
            wait(&mailbox.sent, generation, WAIT_SPINS)?;
            if !(0..WAIT_SPINS).any(|_| {
                let pending = lapic.probe_pending();
                if !pending {
                    spin_loop();
                }
                pending
            }) {
                return Err("AP wake never observed pending IPI while IF was clear");
            }
        }
        // SAFETY: The AP has a guarded supervisor stack, a private IDT and all
        // local IRQ sources masked except the authorized fixed-vector wake.
        // IF was clear; STI's shadow spans HLT, closing the sleep/send race.
        unsafe { bnix_ap_wake_sleep() };
        if mailbox.interrupt.load(Ordering::Acquire) != generation
            || !paging::interrupts_disabled()
            || mailbox.payload.load(Ordering::Relaxed) != payload(id, generation)
        {
            return Err("AP wake interrupt or acquired payload did not match");
        }
        job(generation)?;
        if !paging::interrupts_disabled() {
            return Err("AP wake job returned with interrupts enabled");
        }
        mailbox.ack.store(generation, Ordering::Release);
    }
    Ok(())
}

#[repr(C)]
struct HardwareFrame {
    ip: u64,
    cs: u64,
    flags: u64,
    sp: u64,
    ss: u64,
}

#[unsafe(no_mangle)]
extern "C" fn bnix_ap_wake_interrupt(frame: *const HardwareFrame) {
    // SAFETY: This DPL0 gate exists only under the authorized wake profile and
    // opens only after this AP verified its active kernel root, base, and PAT.
    let lapic = unsafe { apic::Lapic::new() };
    let completed = lapic.acknowledge_probe();
    let Some(mailbox) = MAIL.get(lapic.id() as usize) else {
        return;
    };
    let top = mailbox.top.load(Ordering::Relaxed);
    let bytes = mailbox.bytes.load(Ordering::Relaxed);
    let addr = frame.addr() as u64;
    let on_stack = top.checked_sub(bytes).is_some_and(|low| addr >= low)
        && addr
            .checked_add(size_of::<HardwareFrame>() as u64)
            .is_some_and(|end| end <= top);
    let generation = mailbox.armed.load(Ordering::Acquire);
    if completed
        && on_stack
        && (1..=mailbox.rounds.load(Ordering::Relaxed)).contains(&generation)
        && mailbox.interrupt.load(Ordering::Relaxed) == generation - 1
        && paging::interrupts_disabled()
    {
        // SAFETY: The complete CPU-built frame is in the current AP's
        // guarded supervisor stack and the gate supplied its original address.
        let frame = unsafe { &*frame };
        if frame.cs == 0x08
            && frame.flags & (1 << 9) != 0
            && frame.ip == core::ptr::addr_of!(bnix_ap_wake_resume).addr() as u64
        {
            mailbox.interrupt.store(generation, Ordering::Release);
            return;
        }
    }
    mailbox.interrupt.store(FAILED, Ordering::Release);
}
