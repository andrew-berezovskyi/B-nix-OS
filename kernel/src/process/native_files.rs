//! Scheduler-owned read-only file requests from native processes.

use bnix_abi::{FIRST_FILE_DESCRIPTOR, MAX_FILE_READ_BYTES, syscall};
use bnix_initramfs::Archive;
use bnix_vfs::{Descriptors, Error as FileError, Seek, initramfs::ArchiveFile};
use core::convert::Infallible;

use super::{
    AddressSpace, BAD_ADDRESS, BAD_ARGUMENT, BAD_HANDLE, Error, Frame, IO_ERROR, spawn_input,
};

const MISSING_FILE: i64 = -2;
const TABLE_FULL: i64 = -24;

pub(super) type Files<'a> = Descriptors<ArchiveFile<'a>, 8>;

pub(super) enum Request {
    Open(spawn_input::SpawnInput),
    Read {
        slot: usize,
        address: u64,
        length: usize,
    },
    Seek {
        slot: usize,
        position: Seek,
    },
    Close(usize),
}

pub(super) fn capture(space: &AddressSpace<'_>, frame: &Frame) -> Result<Request, i64> {
    if frame.rax == syscall::FILE_OPEN {
        if frame.rdx != 0 {
            return Err(BAD_ARGUMENT);
        }
        return spawn_input::capture(space, frame.rdi, frame.rsi, 0, 0).map(Request::Open);
    }
    let slot = frame
        .rdi
        .checked_sub(FIRST_FILE_DESCRIPTOR)
        .and_then(|slot| usize::try_from(slot).ok())
        .ok_or(BAD_HANDLE)?;
    match frame.rax {
        syscall::FILE_READ if frame.rdx <= MAX_FILE_READ_BYTES as u64 => {
            let length = frame.rdx as usize;
            space
                .validate_user_write(frame.rsi, length)
                .map_err(user_error)?;
            Ok(Request::Read {
                slot,
                address: frame.rsi,
                length,
            })
        }
        syscall::FILE_SEEK => {
            let position = match frame.rdx {
                0 if frame.rsi <= i64::MAX as u64 => Seek::Absolute(frame.rsi),
                1 => Seek::Current(frame.rsi.cast_signed()),
                2 => Seek::End(frame.rsi.cast_signed()),
                _ => return Err(BAD_ARGUMENT),
            };
            Ok(Request::Seek { slot, position })
        }
        syscall::FILE_CLOSE => Ok(Request::Close(slot)),
        _ => Err(BAD_ARGUMENT),
    }
}

pub(super) fn serve<'archive>(
    table: &mut Files<'archive>,
    space: &mut AddressSpace<'_>,
    archive: &Archive<'archive>,
    request: Request,
) -> i64 {
    execute(table, space, archive, request).unwrap_or_else(|error| error)
}

fn execute<'archive>(
    table: &mut Files<'archive>,
    space: &mut AddressSpace<'_>,
    archive: &Archive<'archive>,
    request: Request,
) -> Result<i64, i64> {
    match request {
        Request::Open(path) => {
            let file = ArchiveFile::open(archive, path.path()).ok_or(MISSING_FILE)?;
            let slot = table.insert(file).map_err(|_| TABLE_FULL)?;
            Ok((FIRST_FILE_DESCRIPTOR + slot as u64) as i64)
        }
        Request::Read {
            slot,
            address,
            length,
        } => {
            let before = table.seek(slot, Seek::Current(0)).map_err(file_error)?;
            let mut bytes = [0; MAX_FILE_READ_BYTES];
            let count = table.read(slot, &mut bytes[..length]).map_err(file_error)?;
            if let Err(error) = space.copy_to_user(address, &bytes[..count]) {
                table
                    .seek(slot, Seek::Absolute(before))
                    .expect("live file cursor rollback");
                return Err(user_error(error));
            }
            Ok(count as i64)
        }
        Request::Seek { slot, position } => {
            let before = table.seek(slot, Seek::Current(0)).map_err(file_error)?;
            let after = table.seek(slot, position).map_err(file_error)?;
            i64::try_from(after).map_err(|_| {
                table
                    .seek(slot, Seek::Absolute(before))
                    .expect("live file cursor rollback");
                BAD_ARGUMENT
            })
        }
        Request::Close(slot) => table.close(slot).map(|_| 0).ok_or(BAD_HANDLE),
    }
}

fn file_error(error: FileError<Infallible>) -> i64 {
    match error {
        FileError::InvalidDescriptor => BAD_HANDLE,
        FileError::OffsetOutOfRange => BAD_ARGUMENT,
        FileError::InvalidTransfer => IO_ERROR,
        FileError::Filesystem(never) => match never {},
    }
}

fn user_error(error: Error) -> i64 {
    match error {
        Error::InvalidAddress | Error::NotMapped | Error::AccessDenied => BAD_ADDRESS,
        other => panic!("native file user copy: {other:?}"),
    }
}
