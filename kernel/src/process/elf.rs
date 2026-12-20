//! Static ELF64 image initialization and the native entry stack.

use core::fmt;

use bnix_memory::FRAME_BYTES;
#[cfg(feature = "vm-test")]
use bnix_memory::FrameAllocator;

use super::native_scheduler::Task;
#[cfg(feature = "vm-test")]
use super::{Outcome, run_address_space};
use crate::memory::{
    frame_access::FrameAccess,
    paging::{Error, Permissions, Tables, space::AddressSpace},
};

pub(crate) const STACK_TOP: u64 = 0x0000_7fff_ffff_f000;
const STACK_BOTTOM: u64 = STACK_TOP - 4 * FRAME_BYTES;
pub(crate) const STACK_GUARD: u64 = STACK_BOTTOM - FRAME_BYTES;
const MAX_STRINGS: usize = 32;
const MAX_STRING_BYTES: usize = 8192;
const RW: Permissions = Permissions {
    writable: true,
    executable: false,
};

const _: () = assert!(FRAME_BYTES == bnix_elf::PAGE);

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum LoadError {
    Format(bnix_elf::Error),
    Arguments,
    Memory(Error),
}

impl From<Error> for LoadError {
    fn from(error: Error) -> Self {
        Self::Memory(error)
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(error) => write!(output, "ELF format: {error:?}"),
            Self::Arguments => output.write_str("invalid initial argument or environment vector"),
            Self::Memory(error) => write!(output, "ELF process memory: {error:?}"),
        }
    }
}

#[must_use]
pub(super) struct Loaded<'kernel> {
    space: AddressSpace<'kernel>,
    entry: u64,
    stack: u64,
}

impl<'kernel> Loaded<'kernel> {
    pub(super) fn into_native_task(self) -> Task<'kernel> {
        Task::new(self.space, self.entry, self.stack)
    }

    #[cfg(feature = "vm-test")]
    pub(super) fn run(self, frames: &mut FrameAllocator<'_>) -> Result<Outcome, Error> {
        run_address_space(self.space, self.entry, self.stack, frames)
    }
}

pub(super) fn load<'kernel>(
    kernel: &'kernel Tables,
    frames: &mut impl FrameAccess,
    file: &[u8],
    args: &[&[u8]],
    env: &[&[u8]],
) -> Result<Loaded<'kernel>, LoadError> {
    let image = bnix_elf::Image::parse(file, STACK_GUARD).map_err(LoadError::Format)?;
    validate_arguments(args, env)?;
    let mut space = AddressSpace::new(kernel, frames)?;
    match initialize(&mut space, frames, &image, args, env) {
        Ok(stack) => Ok(Loaded {
            space,
            entry: image.entry(),
            stack,
        }),
        Err(error) => {
            space.destroy(frames);
            Err(error.into())
        }
    }
}

/// Load a native ELF for the isolated AP fixture. The BSP keeps the address space.
#[cfg(feature = "vm-test")]
pub(crate) fn load_ap_probe<'kernel>(
    kernel: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    file: &[u8],
    args: &[&[u8]],
) -> Result<(AddressSpace<'kernel>, u64, u64), LoadError> {
    let loaded = load(kernel, frames, file, args, &[])?;
    Ok((loaded.space, loaded.entry, loaded.stack))
}

fn initialize(
    space: &mut AddressSpace<'_>,
    frames: &mut impl FrameAccess,
    image: &bnix_elf::Image<'_>,
    args: &[&[u8]],
    env: &[&[u8]],
) -> Result<u64, Error> {
    for segment in image.segments() {
        for page in segment.pages().step_by(FRAME_BYTES as usize) {
            space.map(page, RW, frames)?;
        }
        // map zeroes every fresh frame. Only the file-backed portion is copied,
        // so the BSS and bytes before/after the segment retain their zeroes.
        space.copy_to_user(segment.start, segment.bytes)?;
        if !segment.writable {
            let rights = Permissions {
                writable: false,
                executable: segment.executable,
            };
            for page in segment.pages().step_by(FRAME_BYTES as usize) {
                space.protect(page, rights)?;
            }
        }
    }
    for page in (STACK_BOTTOM..STACK_TOP).step_by(FRAME_BYTES as usize) {
        space.map(page, RW, frames)?;
    }
    stack_vector(space, image.entry(), args, env)
}

fn validate_arguments(args: &[&[u8]], env: &[&[u8]]) -> Result<(), LoadError> {
    if args.len() > MAX_STRINGS || env.len() > MAX_STRINGS {
        return Err(LoadError::Arguments);
    }
    let mut remaining = MAX_STRING_BYTES;
    for string in args.iter().chain(env) {
        if string.len() >= remaining || string.contains(&0) {
            return Err(LoadError::Arguments);
        }
        remaining -= string.len() + 1;
    }
    Ok(())
}

fn stack_vector(
    space: &mut AddressSpace<'_>,
    entry: u64,
    args: &[&[u8]],
    env: &[&[u8]],
) -> Result<u64, Error> {
    let mut words = [0_u64; 1 + 2 * (MAX_STRINGS + 1) + 6];
    words[0] = args.len() as u64;
    let mut cursor = STACK_TOP;
    let mut index = 1;
    for group in [args, env] {
        for string in group {
            cursor -= string.len() as u64 + 1;
            space.copy_to_user(cursor, string)?;
            // Zero-initialized stack storage supplies the terminator.
            words[index] = cursor;
            index += 1;
        }
        index += 1; // NULL terminates the pointer vector.
    }
    words[index..index + 6].copy_from_slice(&[6, FRAME_BYTES, 9, entry, 0, 0]);
    let encoded = words.map(u64::to_le_bytes);
    let bytes = encoded[..index + 6].as_flattened();
    let stack = (cursor - bytes.len() as u64) & !15;
    if stack < STACK_BOTTOM {
        return Err(Error::InvalidAddress);
    }
    space.copy_to_user(stack, bytes)?;
    Ok(stack)
}

#[cfg(feature = "vm-test")]
pub(crate) mod test;
