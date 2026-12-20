//! Elapsed-time clock for the exclusive PC-compatible VirtIO VM fixture.

use super::{in8, out8, paging, serial};

const CONTROL: u16 = 0x61;
const PIT_COMMAND: u16 = 0x43;
const PIT_CHANNEL_2: u16 = 0x42;
const OUT: u8 = 1 << 5;
const CALIBRATION_DIVISOR: u16 = 11_932; // About 10 ms at 1.193182 MHz.
const CALIBRATION_POLLS: u32 = 1 << 20;
// The 250 ms fixture budget covers about four times the measured worst
// interrupted FLUSH delivery. Production needs its own clock policy.
mod samples;

pub(crate) struct Clock {
    budget: u64,
    last: u64,
}

impl Clock {
    pub(crate) fn calibrate() -> Result<Self, &'static str> {
        assert!(paging::interrupts_disabled());
        // Only the BSP fixture owns idle PIT channel 2. Preserve channel 0,
        // PIC masks, and an active speaker.
        if in8(CONTROL) & 3 != 0 {
            return Err("PIT channel 2 is not idle");
        }
        let first = sample()?;
        let second = sample()?;
        // The known QEMU CPU models use a continuous TSC on this BSP.
        let budget = samples::budget(first, second).map_err(|refusal| {
            // Print both raw observations only on refusal. No queue has been
            // notified and the PIT channel is already stopped.
            serial::line(format_args!(
                "BNIX_VIRTIO_FLUSH_CLOCK_REFUSED pit_divisor={CALIBRATION_DIVISOR} samples={first},{second} reason={}",
                refusal.reason()
            ));
            "PIT/TSC calibration inconsistent"
        })?;
        serial::line(format_args!(
            "BNIX_VIRTIO_FLUSH_CLOCK pit_divisor={CALIBRATION_DIVISOR} samples={first},{second} deadline_ticks={budget}"
        ));
        Ok(Self {
            budget,
            last: tsc().ok_or("TSC unavailable")?,
        })
    }

    pub(crate) fn deadline(&mut self) -> Result<u64, &'static str> {
        self.now()?
            .checked_add(self.budget)
            .ok_or("TSC deadline wraps")
    }

    pub(crate) fn expired(&mut self, deadline: u64) -> Result<bool, &'static str> {
        Ok(self.now()? >= deadline)
    }

    fn now(&mut self) -> Result<u64, &'static str> {
        // Calibration established TSC support on this pinned BSP.
        let current = read_tsc();
        if current < self.last {
            return Err("TSC ran backwards");
        }
        self.last = current;
        Ok(current)
    }
}

fn sample() -> Result<u64, &'static str> {
    // Mode 0 stops at terminal count. Restore gate low on every exit.
    out8(CONTROL, 0);
    out8(PIT_COMMAND, 0xb0);
    let [low, high] = CALIBRATION_DIVISOR.to_le_bytes();
    out8(PIT_CHANNEL_2, low);
    out8(PIT_CHANNEL_2, high);
    if in8(CONTROL) & OUT != 0 {
        return Err("PIT channel 2 did not arm");
    }
    let begin = tsc().ok_or("TSC unavailable")?;
    out8(CONTROL, 1);
    let result = (0..CALIBRATION_POLLS)
        .find(|_| in8(CONTROL) & OUT != 0)
        .ok_or("PIT channel 2 did not expire")
        .and_then(|_| tsc().ok_or("TSC unavailable"))
        .and_then(|end| end.checked_sub(begin).ok_or("TSC ran backwards"));
    out8(CONTROL, 0);
    result
}

pub(crate) fn tsc() -> Option<u64> {
    // SAFETY: CPUID leaf one is validated at boot.
    if unsafe { core::arch::x86_64::__cpuid(1) }.edx & (1 << 4) == 0 {
        return None;
    }
    Some(read_tsc())
}

fn read_tsc() -> u64 {
    // SAFETY: The callers check TSC support on this BSP and kernel boot
    // validates SSE2. LFENCE orders observations.
    unsafe {
        let (low, high): (u32, u32);
        core::arch::asm!("lfence", "rdtsc", "lfence", out("eax") low, out("edx") high,
            options(nostack, preserves_flags));
        u64::from(high) << 32 | u64::from(low)
    }
}
