use core::ptr::with_exposed_provenance_mut;
use core::slice::from_raw_parts_mut;

use bnix_memory::{Extent, FrameAllocator, Plan};

use crate::{arch::serial, boot};

pub(crate) mod frame_access;
pub(crate) mod heap;
pub mod paging;

/// # Safety
/// Call once on the BSP before any use of the usable ranges. Preserve the
/// allocator's HHDM mapping for the lifetime of its storage.
pub unsafe fn init(info: &boot::Info) -> (FrameAllocator<'static>, u64) {
    let plan =
        Plan::new(info.physical_regions()).unwrap_or_else(|error| panic!("PMM map: {error:?}"));
    let metadata = plan.metadata();
    let address = info
        .hhdm
        .checked_add(metadata.base)
        .expect("metadata in HHDM");
    // SAFETY: The validated Limine usable span is writable through the HHDM.
    // The BSP owns the selected pages exclusively. They contain no live data,
    // are removed from the allocator, and remain mapped during this stage.
    // Zero is valid for all fields of Extent and for every bitmap word.
    let (extents, bitmap) = unsafe {
        let base = with_exposed_provenance_mut::<u8>(address as usize);
        base.write_bytes(0, metadata.bytes as usize);
        (
            from_raw_parts_mut(base.cast::<Extent>(), metadata.extent_slots),
            from_raw_parts_mut(
                base.add(metadata.bitmap_offset).cast::<u64>(),
                metadata.bitmap_words,
            ),
        )
    };
    let frames = plan
        .initialize(extents, bitmap)
        .unwrap_or_else(|error| panic!("PMM storage: {error:?}"));
    serial::line(format_args!(
        "BNIX_PMM_READY frames={} metadata_base={:#x} metadata_bytes={}",
        frames.capacity(),
        metadata.base,
        metadata.bytes
    ));
    (frames, metadata.base)
}

#[cfg(feature = "vm-test")]
pub fn self_test(mut frames: FrameAllocator<'_>, hhdm: u64, metadata_base: u64) {
    use bnix_memory::{FRAME_BYTES, FreeError};
    use core::ptr::{read_volatile, write_volatile};

    const HIGH: u64 = (1 << 32) + FRAME_BYTES;
    let capacity = frames.available();
    assert_eq!(frames.free(0), Err(FreeError::Unmanaged));
    assert_eq!(frames.free(1), Err(FreeError::Unaligned));
    assert_eq!(frames.free(metadata_base), Err(FreeError::Unmanaged));
    let first = frames.allocate().expect("initial frame");
    frames.free(first).expect("first free");
    assert_eq!(frames.free(first), Err(FreeError::AlreadyFree));

    let mut slots = [None; 64];
    let mut random = 0xabcd_1234_u32;
    for _ in 0..10_000 {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        let index = random as usize % slots.len();
        if let Some(old) = slots[index].take() {
            frames.free(old).expect("live frame");
        }
        let frame = frames.allocate().expect("randomized allocation");
        assert!(frame.is_multiple_of(FRAME_BYTES));
        assert!(!slots.contains(&Some(frame)));
        slots[index] = Some(frame);
    }
    for frame in slots.into_iter().flatten() {
        frames.free(frame).expect("still-live frame");
    }
    assert_eq!(frames.available(), capacity);
    serial::line(format_args!(
        "BNIX_PMM_CYCLES count=10000 available={capacity}"
    ));
    serial::line(format_args!("BNIX_PMM_DOUBLE_FREE rejected"));

    if let Some(high) = frames.allocate_at_or_above(HIGH) {
        let low = frames.allocate().expect("independent low frame");
        assert!(high >= HIGH && low < 1 << 32);
        let high_ptr = with_exposed_provenance_mut::<u64>((hhdm + high) as usize);
        let low_ptr = with_exposed_provenance_mut::<u64>((hhdm + low) as usize);
        let high_pattern = 0xface_4bad_f00d_cafe;
        let low_pattern = 0x1928_3746_a5b4_c3d2;
        // SAFETY: Both frames are exclusively allocated, mapped by Limine, and
        // page-aligned. Writes initialize the words before volatile reads.
        unsafe {
            write_volatile(high_ptr, high_pattern);
            write_volatile(low_ptr, low_pattern);
            assert_eq!(read_volatile(high_ptr), high_pattern);
            assert_eq!(read_volatile(low_ptr), low_pattern);
        }
        frames.free(low).expect("release low frame");
        frames.free(high).expect("release high frame");
        serial::line(format_args!(
            "BNIX_PMM_HIGH phys={high:#x} readback={high_pattern:#x}"
        ));
    }

    assert_eq!(frames.available(), capacity);
    let mut last = 0;
    for _ in 0..capacity {
        let frame = frames.allocate().expect("frame before exhaustion");
        assert!(frame > last && frame.is_multiple_of(FRAME_BYTES));
        last = frame;
    }
    assert_eq!(frames.available(), 0);
    assert_eq!(frames.allocate(), None);
    assert_eq!(frames.allocate_at_or_above(HIGH), None);
    frames.free(last).expect("free after exhaustion");
    assert_eq!(frames.allocate(), Some(last));
    assert_eq!(frames.allocate(), None);
    serial::line(format_args!("BNIX_PMM_OOM frames={capacity} recovered=1"));
}
