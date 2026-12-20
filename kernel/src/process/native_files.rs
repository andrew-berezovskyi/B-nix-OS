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
    let mut files = ArchiveFiles { table, archive };
    serve_with(&mut files, space, request)
}

/// Native file operations are resolved by the scheduler-selected owner. The
/// shared user-copy path advances or rolls back that owner's cursor only.
pub(super) trait FileOperations {
    fn open(&mut self, path: &str) -> Result<usize, i64>;
    /// On error preserve the descriptor position. A successful result counts
    /// exactly the bytes copied into the bounded output buffer.
    fn read(&mut self, slot: usize, output: &mut [u8]) -> Result<usize, i64>;
    fn seek(&mut self, slot: usize, position: Seek) -> Result<u64, i64>;
    fn close(&mut self, slot: usize) -> Result<(), i64>;
}

/// A scoped service receives identities selected by the scheduler, never a
/// caller-supplied owner. Terminal process cleanup retires its descriptor set.
pub(super) trait ExternalService {
    fn serve(
        &mut self,
        owner: bnix_lifecycle::Pid,
        space: &mut AddressSpace<'_>,
        request: Request,
    ) -> i64;
    fn retire(&mut self, owner: bnix_lifecycle::Pid) -> Result<(), Error>;
}

pub(super) struct ArchiveFiles<'a, 'archive> {
    pub(super) table: &'a mut Files<'archive>,
    pub(super) archive: &'a Archive<'archive>,
}

impl FileOperations for ArchiveFiles<'_, '_> {
    fn open(&mut self, path: &str) -> Result<usize, i64> {
        let file = ArchiveFile::open(self.archive, path).ok_or(MISSING_FILE)?;
        self.table.insert(file).map_err(|_| TABLE_FULL)
    }

    fn read(&mut self, slot: usize, output: &mut [u8]) -> Result<usize, i64> {
        self.table.read(slot, output).map_err(file_error)
    }

    fn seek(&mut self, slot: usize, position: Seek) -> Result<u64, i64> {
        self.table.seek(slot, position).map_err(file_error)
    }

    fn close(&mut self, slot: usize) -> Result<(), i64> {
        self.table.close(slot).map(|_| ()).ok_or(BAD_HANDLE)
    }
}

pub(super) fn serve_with(
    files: &mut impl FileOperations,
    space: &mut AddressSpace<'_>,
    request: Request,
) -> i64 {
    execute(files, space, request).unwrap_or_else(|error| error)
}

fn execute(
    files: &mut impl FileOperations,
    space: &mut AddressSpace<'_>,
    request: Request,
) -> Result<i64, i64> {
    match request {
        Request::Open(path) => {
            let slot = files.open(path.path())?;
            Ok((FIRST_FILE_DESCRIPTOR + slot as u64) as i64)
        }
        Request::Read {
            slot,
            address,
            length,
        } => {
            let before = files.seek(slot, Seek::Current(0))?;
            let mut bytes = [0; MAX_FILE_READ_BYTES];
            let count = files.read(slot, &mut bytes[..length])?;
            if count > length {
                files
                    .seek(slot, Seek::Absolute(before))
                    .expect("live file cursor rollback");
                return Err(IO_ERROR);
            }
            if let Err(error) = space.copy_to_user(address, &bytes[..count]) {
                files
                    .seek(slot, Seek::Absolute(before))
                    .expect("live file cursor rollback");
                return Err(user_error(error));
            }
            Ok(count as i64)
        }
        Request::Seek { slot, position } => {
            let before = files.seek(slot, Seek::Current(0))?;
            let after = files.seek(slot, position)?;
            i64::try_from(after).map_err(|_| {
                files
                    .seek(slot, Seek::Absolute(before))
                    .expect("live file cursor rollback");
                BAD_ARGUMENT
            })
        }
        Request::Close(slot) => files.close(slot).map(|()| 0),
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
