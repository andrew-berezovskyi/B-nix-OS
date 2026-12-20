//! Bounded supervisor IPC transport across a registered BSP and AP.

use super::{ap_wake, apic, irq_lock::IrqLock, mp, paging, serial};
use crate::{
    boot::mp::Boot,
    process::ipc_slot::{IPC_ACCESS, IPC_BROKEN, IPC_SHORT, IpcMessage, IpcSlot},
};
use bnix_lifecycle::{Credentials, INIT, Pid, ProcessTable};
use core::hint::spin_loop;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

pub(crate) const ENABLED: bool =
    matches!(option_env!("BNIX_SMP_IPC_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));
const ROUNDS: u8 = 2;
const SPINS: usize = 20_000_000;
const BOOT_SPINS: usize = 250_000_000;
const MESSAGE: &[u8; 24] = b"bnix-smp-ipc: payload 01";

static TARGET: AtomicUsize = AtomicUsize::new(usize::MAX);
static ROOT: AtomicU64 = AtomicU64::new(0);
static ENDPOINT: IrqLock<Option<Endpoint>> = IrqLock::new(None);

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Stale,
    Native(i64),
    State,
}

struct Endpoint {
    generation: u8,
    slot: IpcSlot,
    waiting: bool,
    closed: bool,
}

impl Endpoint {
    fn current(slot: &mut Option<Self>, generation: u8) -> Result<&mut Self, Failure> {
        slot.as_mut()
            .filter(|endpoint| endpoint.generation == generation)
            .ok_or(Failure::Stale)
    }

    fn send(&mut self, sender: Pid, peer: u64) -> Result<usize, Failure> {
        if self.closed {
            return Err(Failure::Native(IPC_BROKEN));
        }
        let message = IpcMessage::from_slice(MESSAGE).ok_or(Failure::State)?;
        self.slot
            .send(sender, peer, message)
            .map_err(Failure::Native)
    }

    fn cancel_sender(&mut self, sender: Pid) -> Result<(), Failure> {
        if sender != self.slot.sender {
            return Err(Failure::Native(IPC_ACCESS));
        }
        if !self.waiting || self.closed || !self.is_empty()? {
            return Err(Failure::State);
        }
        self.closed = true;
        Ok(())
    }

    fn receive(&mut self, receiver: Pid, peer: u64, output: &mut [u8]) -> Result<usize, Failure> {
        let payload = self
            .slot
            .payload_for(receiver, peer)
            .map_err(Failure::Native)?;
        if !self.waiting {
            return Err(Failure::State);
        }
        if self.closed && payload.is_none() {
            self.waiting = false;
            return Err(Failure::Native(IPC_BROKEN));
        }
        let source = payload.ok_or(Failure::State)?;
        if output.len() < source.len() {
            return Err(Failure::Native(IPC_SHORT));
        }
        let written = source.len();
        output[..written].copy_from_slice(source);
        self.slot.consume();
        self.waiting = false;
        Ok(written)
    }

    fn is_empty(&self) -> Result<bool, Failure> {
        self.slot
            .payload_for(self.slot.receiver, self.slot.sender.get())
            .map(|message| message.is_none())
            .map_err(Failure::Native)
    }
}

pub(crate) fn run_bsp(boot: &Boot) -> Result<(), &'static str> {
    let bsp = boot.bsp();
    if mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(bsp)
        || !paging::interrupts_disabled()
    {
        return Err("SMP IPC requires the registered BSP with IF clear");
    }
    let (target, &lapic) = boot
        .cpus()
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != bsp)
        .ok_or("SMP IPC requires an AP")?;
    let mut identities = ProcessTable::<3>::new(Credentials {
        uid: 1000,
        gid: 1000,
    })
    .map_err(|_| "SMP IPC identity table")?;
    let receiver = identities
        .spawn(INIT)
        .map_err(|_| "SMP IPC receiver identity")?;
    let foreign = identities
        .spawn(INIT)
        .map_err(|_| "SMP IPC foreign identity")?;
    ROOT.store(paging::root(), Ordering::Relaxed);
    TARGET.store(target, Ordering::Release);
    apic::with_bsp_lapic(boot, |device| {
        for generation in 1..=ROUNDS {
            {
                let mut shared = ENDPOINT.try_lock().ok_or("SMP IPC endpoint lock held")?;
                if shared.is_some() {
                    return Err("SMP IPC endpoint from previous generation survived");
                }
                *shared = Some(Endpoint {
                    generation,
                    slot: IpcSlot::new(INIT, receiver),
                    waiting: false,
                    closed: false,
                });
            }
            ap_wake::send_generation_armed(
                device,
                lapic,
                generation,
                || publish(generation, receiver, foreign),
                || Ok(()),
            )?;
            let mut shared = ENDPOINT
                .try_lock()
                .ok_or("SMP IPC acknowledgement lock held")?;
            let endpoint = Endpoint::current(&mut shared, generation)
                .map_err(|_| "SMP IPC terminal generation")?;
            if endpoint.waiting
                || endpoint.closed != (generation == ROUNDS)
                || !endpoint.is_empty().map_err(|_| "SMP IPC terminal queue")?
                || !paging::interrupts_disabled()
                || paging::root() != ROOT.load(Ordering::Relaxed)
            {
                return Err("SMP IPC endpoint accounting changed");
            }
            *shared = None;
        }
        Ok(())
    })?;

    let cpus = boot.cpus().len();
    serial::line(format_args!(
        "BNIX_SMP_IPC_OK cpus={cpus} ap_slot={target} generations=2 wakes=2 delivered=1 cancelled=1 stale=2 denied=2 short=1 bytes=24 conserved=1"
    ));
    Ok(())
}

fn publish(generation: u8, receiver: Pid, foreign: Pid) -> Result<(), &'static str> {
    let mut shared = ENDPOINT.try_lock().ok_or("SMP IPC publishing lock held")?;
    if generation == ROUNDS && !matches!(Endpoint::current(&mut shared, 1), Err(Failure::Stale)) {
        return Err("SMP IPC accepted a stale sender generation");
    }
    let endpoint =
        Endpoint::current(&mut shared, generation).map_err(|_| "SMP IPC publishing generation")?;
    if !endpoint.waiting || endpoint.closed {
        return Err("SMP IPC AP was not registered before the IPI");
    }
    if generation == 1 {
        if endpoint.send(foreign, receiver.get()) != Err(Failure::Native(IPC_ACCESS))
            || !endpoint
                .is_empty()
                .map_err(|_| "SMP IPC unauthorized queue")?
            || endpoint.send(INIT, receiver.get()) != Ok(MESSAGE.len())
        {
            return Err("SMP IPC publication or denied sender failed");
        }
    } else {
        endpoint
            .cancel_sender(INIT)
            .map_err(|_| "SMP IPC could not cancel its waiter")?;
        if endpoint.send(INIT, receiver.get()) != Err(Failure::Native(IPC_BROKEN)) {
            return Err("SMP IPC accepted a message after close");
        }
    }
    Ok(())
}

pub(super) fn run_ap(slot: usize, lapic: u32, root: u64, top: u64, bytes: u64) {
    let mut target = usize::MAX;
    for _ in 0..BOOT_SPINS {
        target = TARGET.load(Ordering::Acquire);
        if target != usize::MAX {
            break;
        }
        spin_loop();
    }
    if target != slot {
        return;
    }
    let local = || {
        mp::registered_ap(slot, lapic)
            && paging::interrupts_disabled()
            && paging::root() == root
            && ROOT.load(Ordering::Relaxed) == root
    };
    ap_wake::run_jobs_armed(
        lapic,
        top,
        bytes,
        ROUNDS,
        |generation| {
            if !local() {
                return Err("SMP IPC has the wrong AP waiter owner");
            }
            let mut shared = ENDPOINT
                .lock_bounded(SPINS)
                .ok_or("SMP IPC AP arm lock timeout")?;
            let endpoint =
                Endpoint::current(&mut shared, generation).map_err(|_| "SMP IPC arm generation")?;
            if endpoint.waiting
                || endpoint.closed
                || !endpoint.is_empty().map_err(|_| "SMP IPC arm queue")?
            {
                return Err("SMP IPC waiter did not start empty");
            }
            endpoint.waiting = true;
            Ok(())
        },
        |generation| {
            if !local() {
                return Err("SMP IPC has the wrong acknowledged AP owner");
            }
            receive(generation)
        },
    );
}

fn receive(generation: u8) -> Result<(), &'static str> {
    let mut shared = ENDPOINT.try_lock().ok_or("SMP IPC receive lock held")?;
    if generation == ROUNDS && !matches!(Endpoint::current(&mut shared, 1), Err(Failure::Stale)) {
        return Err("SMP IPC accepted stale receiver generation");
    }
    let endpoint =
        Endpoint::current(&mut shared, generation).map_err(|_| "SMP IPC receive generation")?;
    let receiver = endpoint.slot.receiver;
    let mut output = [0xa5; MESSAGE.len()];
    if generation == 1 {
        if endpoint.receive(receiver, receiver.get(), &mut output)
            != Err(Failure::Native(IPC_ACCESS))
            || endpoint.receive(receiver, INIT.get(), &mut output[..MESSAGE.len() - 1])
                != Err(Failure::Native(IPC_SHORT))
            || output != [0xa5; MESSAGE.len()]
            || !endpoint.waiting
            || endpoint.receive(receiver, INIT.get(), &mut output) != Ok(MESSAGE.len())
            || &output != MESSAGE
        {
            return Err("SMP IPC copy or preservation failed");
        }
    } else if endpoint.receive(receiver, INIT.get(), &mut output)
        != Err(Failure::Native(IPC_BROKEN))
        || output != [0xa5; MESSAGE.len()]
    {
        return Err("SMP IPC cancellation touched the destination");
    }
    if endpoint.waiting || !endpoint.is_empty().map_err(|_| "SMP IPC receive queue")? {
        return Err("SMP IPC did not retire its wait and message slot");
    }
    Ok(())
}
