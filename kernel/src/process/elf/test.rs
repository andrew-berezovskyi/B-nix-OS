use alloc::vec::Vec;

use super::*;
use crate::arch;
use crate::memory::paging::test::with_frame_budget;

static PROBE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/elf-probe.elf"));
const ARGS: &[&[u8]] = &[b"bnix-elf-probe", b"m3"];
const ENV: &[&[u8]] = &[b"BNIX_STAGE=M3"];

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let loaded = load(tables, frames, PROBE, ARGS, ENV).unwrap();
    assert!(loaded.stack.is_multiple_of(16));
    assert!((STACK_BOTTOM..STACK_TOP).contains(&loaded.stack));
    assert_eq!(
        loaded.space.copy_from_user(STACK_GUARD, &mut [0]),
        Err(Error::NotMapped)
    );
    assert_eq!(loaded.run(frames).unwrap(), Outcome::Exited(0));
    assert_eq!(frames.available(), baseline);

    let ph = u64::from_le_bytes(PROBE[32..40].try_into().unwrap()) as usize;
    let start = u64::from_le_bytes(PROBE[ph + 16..ph + 24].try_into().unwrap());
    let mut buffer = Vec::from(PROBE);
    let mutations = [
        (4, 1, 1, bnix_elf::Error::Header),
        (5, 2, 1, bnix_elf::Error::Header),
        (16, 3, 2, bnix_elf::Error::Header),
        (32, u64::MAX, 8, bnix_elf::Error::HeaderTable),
        (ph, 3, 4, bnix_elf::Error::Unsupported),
        (ph + 4, 7, 4, bnix_elf::Error::Permissions),
        (ph + 32, u64::MAX, 8, bnix_elf::Error::FileRange),
        (ph + 16, STACK_GUARD, 8, bnix_elf::Error::Address),
        (ph + 56 + 16, start, 8, bnix_elf::Error::Overlap),
        (24, 0, 8, bnix_elf::Error::Entry),
    ];
    for (offset, value, size, error) in mutations {
        buffer.copy_from_slice(PROBE);
        buffer[offset..offset + size].copy_from_slice(&value.to_le_bytes()[..size]);
        assert_eq!(
            load(tables, frames, &buffer, ARGS, ENV).err(),
            Some(LoadError::Format(error))
        );
        assert_eq!(frames.available(), baseline);
    }
    assert_eq!(
        load(tables, frames, &PROBE[..32], ARGS, ENV).err(),
        Some(LoadError::Format(bnix_elf::Error::Header))
    );
    assert_eq!(
        load(tables, frames, PROBE, &[b"bad\0argument"], ENV).err(),
        Some(LoadError::Arguments)
    );
    assert_eq!(frames.available(), baseline);

    let image = bnix_elf::Image::parse(PROBE, STACK_GUARD).unwrap();
    let first = image.segments().next().unwrap().pages();
    assert!(image.segments().count() > 1);
    // The PML4, three lower tables, and the first segment fit exactly.
    // Loading a subsequent nonempty segment then fails after publication.
    let budget = 4 + ((first.end - first.start) / FRAME_BYTES) as usize;
    with_frame_budget(tables, frames, budget, |frames| {
        assert_eq!(
            load(tables, frames, PROBE, ARGS, ENV).err(),
            Some(LoadError::Memory(Error::OutOfFrames))
        );
    });
    assert_eq!(
        load(tables, frames, PROBE, ARGS, ENV)
            .unwrap()
            .run(frames)
            .unwrap(),
        Outcome::Exited(0)
    );
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_ELF_OK executions=2 malformed={} args=checked oom=rolled-back budget={budget} frames={baseline} restored={}",
        mutations.len() + 1,
        frames.available()
    ));
}
