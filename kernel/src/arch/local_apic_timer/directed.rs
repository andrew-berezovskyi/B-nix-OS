//! One BSP-directed physical fixed-delivery command per grant to the selected
//! supervisor receiver. The only writable BSP registers are local SVR and
//! the two ICR halves. This module cannot program an external interrupt route.

use super::{Controller, ID, POLLS, Pulse, SOFTWARE_ENABLE, SVR, local_apic, mp, paging};
use crate::boot::mp::Boot;

const ICR_LOW: usize = 0x300;
const ICR_HIGH: usize = 0x310;
const BUSY: u32 = 1 << 12;

impl Controller {
    fn wait_command_idle(&self) -> bool {
        (0..POLLS).any(|_| {
            let idle = self.read(ICR_LOW) & BUSY == 0;
            if !idle {
                core::hint::spin_loop();
            }
            idle
        })
    }

    fn fixed_delivery(&self, id: u32, pulse: Pulse) -> bool {
        if !self.wait_command_idle() {
            return false;
        }
        let saved_high = self.read(ICR_HIGH);
        let previous = self.read(SVR);
        // A software-disabled local APIC masks its LVT sources. Do not
        // re-enable such a controller if the firmware left any source live.
        let Some(snapshot) = super::ParkedRegisters::capture(self) else {
            return false;
        };
        if previous & SOFTWARE_ENABLE == 0 {
            if !snapshot.all_masked(self) {
                return false;
            }
            self.write(SVR, previous | SOFTWARE_ENABLE);
        }
        let mut sent = false;
        if self.read(SVR) == (previous | SOFTWARE_ENABLE) && self.wait_command_idle() {
            // xAPIC physical destination, fixed delivery, edge-triggered,
            // no shorthand. A prior command must never be replayed.
            let high = id << 24;
            self.write(ICR_HIGH, high);
            let addressed = self.read(ICR_HIGH) >> 24 == id;
            if addressed {
                self.write(ICR_LOW, u32::from(pulse.vector()));
            }
            // Do not alter a pending destination or replay the old low word.
            // The software-enable restoration below runs even on timeout.
            if self.wait_command_idle() {
                self.write(ICR_HIGH, saved_high);
                sent = addressed;
            }
        }
        if previous & SOFTWARE_ENABLE == 0 {
            self.write(SVR, previous);
        }
        sent && self.read(ICR_HIGH) == saved_high
            && self.read(SVR) == previous
            && (previous & SOFTWARE_ENABLE != 0 || snapshot.all_masked(self))
            && paging::interrupts_disabled()
    }
}

/// A completed send only allows the recipient to inspect its own pending
/// vector. The BSP must separately observe a validated frame, EOI and park.
pub(in crate::arch) fn send(boot: &Boot, slot: usize, pulse: Pulse) -> Result<(), &'static str> {
    let observation = local_apic::observation().ok_or("directed wake lacks live APIC authority")?;
    let prior = match pulse {
        Pulse::Wake => Pulse::Rearm,
        Pulse::Repeat => Pulse::Wake,
        Pulse::AliasFirst => Pulse::Repeat,
        Pulse::AliasSecond => Pulse::AliasFirst,
        // The receiver can advance the reused gate only from masked retirement
        // of its exact predecessor. Its current arm must still be live; neither
        // the historical alias nor the original wake counts can stand alone.
        Pulse::Recall(_)
            if super::SLOTS
                .get(slot)
                .is_some_and(|owner| owner.receipt.armed() == Some(pulse)) =>
        {
            Pulse::AliasSecond
        }
        _ => return Err("only exact directed generations can issue a physical command"),
    };
    let sender = local_apic::detect(true)?;
    let ids = boot.cpus();
    let bsp = boot.bsp();
    let target = *ids.get(slot).ok_or("directed wake destination absent")?;
    if !paging::interrupts_disabled()
        || !paging::protections_enabled()
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(bsp)
        || observation.cpus != ids.len()
        || sender.physical() != observation.physical
        || sender.id() != ids[bsp]
        || !mp::directed_destination(bsp, slot)
        || target >= u32::from(u8::MAX)
        || target == sender.id()
        || super::counts(slot, prior) != (1, 1)
    {
        return Err("directed wake requires the registered BSP and selected secondary");
    }
    // Published hardware agreement and the exact final root authorize this
    // CPU-local strong-UC page. Acquire one dedicated send before any write.
    let controller = Controller;
    if controller.read(ID) >> 24 != sender.id()
        || !mp::claim_directed_send(slot, pulse)
        || !controller.fixed_delivery(target, pulse)
    {
        return Err("directed xAPIC command failed");
    }
    Ok(())
}
