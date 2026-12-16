//! Pinned Limine MP revision 0 (xAPIC), consumed under the loader root.

use core::cell::UnsafeCell;
use core::mem::{offset_of, size_of};
use core::ptr;
use core::sync::atomic::{AtomicU64, Ordering};

use super::{Request, valid_pointer};

#[path = "mp_topology.rs"]
mod topology;

pub(crate) use topology::MAX_CPUS;

#[repr(C)]
struct MpRequest {
    request: Request<Response>,
    flags: u64,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Response {
    revision: u64,
    flags: u32,
    bsp_lapic_id: u32,
    count: u64,
    records: *const *const Record,
}

#[repr(C)]
struct Record {
    processor_id: u32,
    lapic_id: u32,
    reserved: u64,
    goto: AtomicU64,
    argument: UnsafeCell<u64>,
}

const _: () = {
    assert!(size_of::<MpRequest>() == 56);
    assert!(size_of::<Response>() == 32);
    assert!(size_of::<Record>() == 32);
    assert!(offset_of!(Record, goto) == 16);
    assert!(offset_of!(Record, argument) == 24);
};

#[used]
#[unsafe(link_section = ".limine_requests")]
static MP: MpRequest = MpRequest {
    request: Request::new([0x95a6_7b81_9a1b_857e, 0xa0b6_1b72_3b6a_73e0]),
    flags: 0,
};

pub(crate) struct Boot {
    count: usize,
    bsp: usize,
    ids: [u32; MAX_CPUS],
    records: [*const Record; MAX_CPUS],
}

impl Boot {
    /// Inspect the Limine CPU records while the BSP still uses the loader root.
    pub(crate) fn inspect() -> Result<Self, &'static str> {
        let response = MP.request.response()?;
        let count = usize::try_from(response.count).map_err(|_| "Limine MP count overflow")?;
        if response.revision != 0
            || !(1..=MAX_CPUS).contains(&count)
            || !valid_pointer(response.records, count)
        {
            return Err("invalid Limine MP response");
        }

        let mut records = [ptr::null(); MAX_CPUS];
        let mut ids = [0; MAX_CPUS];
        for (slot, record) in records[..count].iter_mut().enumerate() {
            // SAFETY: Limine owns the mapped array and each record. The protocol
            // guarantees that only the AP's goto polling can occur before release.
            *record = unsafe { response.records.add(slot).read() };
            if !valid_pointer(*record, 1) {
                return Err("invalid Limine MP record");
            }
            // SAFETY: The record is live under the Limine root.
            ids[slot] = unsafe { (**record).lapic_id };
        }
        let bsp = topology::bsp_slot(response.flags, response.bsp_lapic_id, &ids[..count])
            .map_err(|_| "invalid or unsupported Limine MP topology")?;
        Ok(Self {
            count,
            bsp,
            ids,
            records,
        })
    }

    pub(crate) fn cpus(&self) -> &[u32] {
        &self.ids[..self.count]
    }

    pub(crate) fn bsp(&self) -> usize {
        self.bsp
    }

    /// # Safety
    /// The BSP must retain the Limine root and own the sole publication to this
    /// non-BSP slot. Entry and argument must remain live through the transition.
    pub(crate) unsafe fn launch(
        &self,
        slot: usize,
        entry: unsafe extern "C" fn(),
        argument: u64,
    ) -> Result<(), &'static str> {
        if slot >= self.count || slot == self.bsp {
            return Err("invalid Limine AP slot");
        }
        // SAFETY: The caller upholds the loader mapping and single writer.
        let record = unsafe { &*self.records[slot] };
        if record.goto.load(Ordering::Relaxed) != 0 {
            return Err("Limine AP already released");
        }
        // SAFETY: The loader trampoline does not consume the argument until it
        // observes the non-null goto, which is published with release ordering.
        unsafe { record.argument.get().write(argument) };
        record.goto.store(entry as usize as u64, Ordering::Release);
        Ok(())
    }
}
