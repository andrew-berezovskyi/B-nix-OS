use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

use super::*;

const RESULT: u32 = 0x5a3c_817e;
const W_X: Permissions = Permissions {
    writable: true,
    executable: true,
};
const RIGHTS: u64 = WRITABLE | NX | (1 << 2);
static ARMED_ADDRESS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn with_frame_budget<T>(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    budget: usize,
    action: impl FnOnce(&mut FrameAllocator<'_>) -> T,
) -> T {
    let baseline = frames.available();
    assert!(baseline > budget);
    let mut head = 0;
    while frames.available() > budget {
        let frame = frames.allocate().unwrap();
        // SAFETY: These exclusively owned allocator frames retain their direct
        // mappings. The list holds them outside the tested operation's budget.
        unsafe { write_volatile(tables.entry(frame, 0), head) };
        head = frame;
    }
    let result = action(frames);
    assert_eq!(frames.available(), budget);
    while head != 0 {
        // SAFETY: Each list node remains allocated with an initialized link.
        let next = unsafe { read_volatile(tables.entry(head, 0)) };
        frames.free(head).unwrap();
        head = next;
    }
    assert_eq!(frames.available(), baseline);
    result
}

fn expect_entry(tables: &Tables, page: u64, permissions: Permissions) {
    let (_, entry) = tables.lookup(page).expect("mapped page");
    assert_eq!(entry & RIGHTS, permissions.leaf(0).unwrap() & RIGHTS);
}

fn check_layout(tables: &Tables) {
    for (section, permissions) in [
        (addr_of!(__kernel_start), RO),
        (addr_of!(__text_start), RX),
        (addr_of!(__rodata_start), RO),
        (addr_of!(__data_start), RW),
    ] {
        let address = section.addr() as u64;
        expect_entry(tables, address, permissions);
        let physical = tables.lookup(address).unwrap().1 & ADDRESS;
        assert_eq!(
            tables.lookup(tables.direct(physical).unwrap()),
            Err(Error::NotMapped)
        );
    }
    assert_eq!(tables.lookup(0), Err(Error::NotMapped));
    assert_eq!(tables.lookup(tables.hhdm), Err(Error::NotMapped));
    assert_eq!(
        tables.lookup(HEAP_START - FRAME_BYTES),
        Err(Error::NotMapped)
    );
    assert_eq!(tables.lookup(HEAP_END), Err(Error::NotMapped));
    for page in (HEAP_START..HEAP_END).step_by(FRAME_BYTES as usize) {
        expect_entry(tables, page, RW);
        let physical = tables.lookup(page).unwrap().1 & ADDRESS;
        assert_eq!(
            tables.lookup(tables.direct(physical).unwrap()),
            Err(Error::NotMapped)
        );
    }
}

fn write_code() {
    let address = with_exposed_provenance_mut::<u8>(WINDOW as usize);
    let immediate = RESULT.to_le_bytes();
    // SAFETY: The caller has mapped the window page RW/NX and owns it.
    // The bytes represent only MOV EAX, imm32 followed by RET.
    unsafe {
        for (offset, byte) in [
            0xb8,
            immediate[0],
            immediate[1],
            immediate[2],
            immediate[3],
            0xc3,
        ]
        .into_iter()
        .enumerate()
        {
            write_volatile(address.add(offset), byte);
        }
    }
}

/// # Safety
/// The first bytes of WINDOW must contain the test routine from write_code.
/// Tests either execute the routine or deliberately fault on instruction fetch.
unsafe fn execute() -> u32 {
    let result: u32;
    // SAFETY: The caller establishes the known leaf routine and its expected
    // execute permission. The call stays in Ring 0 and has no arguments.
    unsafe { asm!("call {}", in(reg) WINDOW, lateout("eax") result, clobber_abi("C")) };
    result
}

pub fn run(case: &str, tables: &mut Tables, frames: &mut FrameAllocator<'_>) {
    check_layout(tables);
    let available = frames.available();
    assert_eq!(tables.map(0, RW, frames), Err(Error::OutsideWindow));
    assert_eq!(
        tables.map(WINDOW + 1, RW, frames),
        Err(Error::InvalidAddress)
    );
    assert_eq!(tables.map(WINDOW, W_X, frames), Err(Error::WriteExecute));
    let frame = tables.map(WINDOW, RW, frames).unwrap();
    let direct = tables.direct(frame).unwrap();
    assert_eq!(tables.lookup(direct), Err(Error::NotMapped));
    assert_eq!(tables.map(WINDOW, RW, frames), Err(Error::AlreadyMapped));
    assert_eq!(tables.protect(WINDOW, W_X), Err(Error::WriteExecute));
    expect_entry(tables, WINDOW, RW);

    let pointer = with_exposed_provenance_mut::<u64>(WINDOW as usize);
    // SAFETY: The test owns this initialized, aligned RW window mapping.
    unsafe {
        assert_eq!(read_volatile(pointer), 0);
        write_volatile(pointer, 0x8123_4567_89ab_cdef);
        assert_eq!(read_volatile(pointer), 0x8123_4567_89ab_cdef);
    }
    write_code();
    tables.protect(WINDOW, RX).unwrap();
    expect_entry(tables, WINDOW, RX);
    // SAFETY: The test routine was initialized under RW and now has only RX.
    assert_eq!(unsafe { execute() }, RESULT);

    let fault_address = match case {
        "paging" => {
            tables.protect(WINDOW, RW).unwrap();
            // SAFETY: The window has just been upgraded to RW with local TLB invalidation.
            unsafe { write_volatile(pointer, 42) };
            let sibling = WINDOW + FRAME_BYTES;
            tables.map(sibling, RO, frames).unwrap();
            tables.unmap(WINDOW, frames).unwrap();
            expect_entry(tables, sibling, RO);
            expect_entry(tables, direct, RW);
            assert_eq!(tables.unmap(WINDOW, frames), Err(Error::NotMapped));
            assert_eq!(tables.protect(WINDOW, RX), Err(Error::NotMapped));
            tables.unmap(sibling, frames).unwrap();
            assert_eq!(frames.available(), available);
            tables.map(WINDOW, RW, frames).unwrap();
            // SAFETY: A new zeroed mapping replaced the removed mapping.
            assert_eq!(unsafe { read_volatile(pointer) }, 0);
            tables.unmap(WINDOW, frames).unwrap();
            assert_eq!(frames.available(), available);

            // Leave two frames free to fail during table creation, then four to
            // fail partway through the same range mapping used by heap startup.
            let spare: [u64; 4] = core::array::from_fn(|_| frames.allocate().unwrap());
            while frames.allocate().is_some() {}
            for &frame in &spare[..2] {
                frames.free(frame).unwrap();
            }
            assert_eq!(tables.map(WINDOW, RW, frames), Err(Error::OutOfFrames));
            assert_eq!(frames.available(), 2);
            assert_eq!(tables.lookup(WINDOW), Err(Error::NotMapped));
            for &frame in &spare[2..] {
                frames.free(frame).unwrap();
            }
            assert_eq!(
                tables.map_owned_range(WINDOW, WINDOW + 2 * FRAME_BYTES, frames),
                Err(Error::OutOfFrames)
            );
            assert_eq!(frames.available(), 4);
            assert_eq!(tables.lookup(WINDOW), Err(Error::NotMapped));
            assert_eq!(tables.lookup(WINDOW + FRAME_BYTES), Err(Error::NotMapped));
            arch::serial::line(format_args!(
                "BNIX_VMM_OPS_OK mapped=1 protected=1 unmapped=1 wx_rejected=1 oom_rollback=1 range_rollback=1"
            ));
            return;
        }
        "paging-nx" => {
            tables.protect(WINDOW, RO).unwrap();
            WINDOW
        }
        "paging-wp" => WINDOW,
        "paging-unmap" => {
            // SAFETY: The RX mapping is still readable. This access warms the
            // data TLB before unmap revokes access.
            let _ = unsafe { read_volatile(pointer) };
            tables.unmap(WINDOW, frames).unwrap();
            WINDOW
        }
        "paging-alias" => direct,
        _ => panic!("unknown paging test {case}"),
    };
    ARMED_ADDRESS.store(fault_address, Ordering::Release);
    arch::serial::line(format_args!(
        "BNIX_VMM_ARMED case={case} addr={fault_address:#x}"
    ));

    // SAFETY: These isolated VM cases deliberately access the exact revoked
    // mapping after arming the #PF verifier. No unrelated memory is touched.
    unsafe {
        match case {
            "paging-nx" => {
                let _ = execute();
            }
            "paging-unmap" => {
                let _ = read_volatile(pointer);
            }
            _ => asm!("mov byte ptr [{}], 0", in(reg) fault_address, options(nostack)),
        }
    }
    panic!("paging test access completed without a page fault");
}

pub fn accept_fault(code: u64, ip: u64, address: u64) -> bool {
    let Some(case) = option_env!("BNIX_PAGING_TEST") else {
        return false;
    };
    let expected = match case {
        "paging-nx" if ip == WINDOW => 0x11, // Present, instruction fetch.
        "paging-wp" => 0x03,                 // Present, supervisor write.
        "paging-unmap" => 0x00,              // Not present, supervisor read.
        "paging-alias" => 0x02,              // Not present, supervisor write.
        _ => return false,
    };
    if address != 0 && address == ARMED_ADDRESS.load(Ordering::Acquire) && code == expected {
        arch::serial::line(format_args!(
            "BNIX_VMM_FAULT_OK case={case} error={code:#x} addr={address:#x}"
        ));
        return true;
    }
    false
}
