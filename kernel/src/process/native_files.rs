//! Scheduler-owned file requests from native processes.

use bnix_abi::{
    FIRST_FILE_DESCRIPTOR, MAX_FILE_READ_BYTES, MAX_FILE_WRITE_BYTES, file_access, file_create,
    file_remove, syscall,
};
use bnix_initramfs::Archive;
use bnix_vfs::{Descriptors, Error as FileError, Seek, initramfs::ArchiveFile};
use core::convert::Infallible;

use super::{
    AddressSpace, BAD_ADDRESS, BAD_ARGUMENT, BAD_HANDLE, Error, Frame, IO_ERROR, spawn_input,
};

const MISSING_FILE: i64 = -2;
const TABLE_FULL: i64 = -24;
pub(super) const READ_ONLY_FS: i64 = -30;

pub(super) type Files<'a> = Descriptors<ArchiveFile<'a>, 8>;

pub(super) enum Request {
    Open {
        path: spawn_input::SpawnInput,
        access: OpenAccess,
    },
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
    Write {
        slot: usize,
        bytes: [u8; MAX_FILE_WRITE_BYTES],
        length: usize,
    },
    Rename {
        slot: usize,
        destination: spawn_input::SpawnInput,
    },
    Remove {
        path: spawn_input::SpawnInput,
        kind: RemoveKind,
    },
    Create {
        path: spawn_input::SpawnInput,
        kind: CreateKind,
        mode: u16,
    },
}

#[derive(Clone, Copy)]
pub(super) enum RemoveKind {
    Unlink,
    Rmdir,
}

#[derive(Clone, Copy)]
pub(super) enum CreateKind {
    File,
    Directory,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum OpenAccess {
    ReadOnly,
    WriteOnly,
    ReadWrite,
}

pub(super) fn capture(space: &AddressSpace<'_>, frame: &Frame) -> Result<Request, i64> {
    if frame.rax == syscall::FILE_OPEN {
        let access = match frame.rdx {
            file_access::READ_ONLY => OpenAccess::ReadOnly,
            file_access::WRITE_ONLY => OpenAccess::WriteOnly,
            file_access::READ_WRITE => OpenAccess::ReadWrite,
            _ => return Err(BAD_ARGUMENT),
        };
        let path = spawn_input::capture(space, frame.rdi, frame.rsi, 0, 0)?;
        return Ok(Request::Open { path, access });
    }
    if frame.rax == syscall::FILE_REMOVE {
        let kind = match frame.rdx {
            file_remove::UNLINK => RemoveKind::Unlink,
            file_remove::RMDIR => RemoveKind::Rmdir,
            _ => return Err(BAD_ARGUMENT),
        };
        let path = spawn_input::capture(space, frame.rdi, frame.rsi, 0, 0)?;
        return Ok(Request::Remove { path, kind });
    }
    if frame.rax == syscall::FILE_CREATE {
        if frame.rdx & !(file_create::MODE_MASK | file_create::DIRECTORY) != 0 {
            return Err(BAD_ARGUMENT);
        }
        let mode = (frame.rdx & file_create::MODE_MASK) as u16;
        let kind = if frame.rdx & file_create::DIRECTORY != 0 {
            CreateKind::Directory
        } else {
            CreateKind::File
        };
        let path = spawn_input::capture(space, frame.rdi, frame.rsi, 0, 0)?;
        return Ok(Request::Create { path, kind, mode });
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
        syscall::FILE_RENAME => {
            let destination = spawn_input::capture(space, frame.rsi, frame.rdx, 0, 0)?;
            Ok(Request::Rename { slot, destination })
        }
        syscall::FILE_WRITE if frame.rdx <= MAX_FILE_WRITE_BYTES as u64 => {
            let length = frame.rdx as usize;
            let mut bytes = [0; MAX_FILE_WRITE_BYTES];
            space
                .copy_from_user(frame.rsi, &mut bytes[..length])
                .map_err(user_error)?;
            Ok(Request::Write {
                slot,
                bytes,
                length,
            })
        }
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
    fn open_with_access(&mut self, path: &str, access: OpenAccess) -> Result<usize, i64> {
        if access != OpenAccess::ReadOnly {
            return Err(READ_ONLY_FS);
        }
        self.open(path)
    }
    /// On error preserve the descriptor position. A successful result counts
    /// exactly the bytes copied into the bounded output buffer.
    fn read(&mut self, slot: usize, output: &mut [u8]) -> Result<usize, i64>;
    fn seek(&mut self, slot: usize, position: Seek) -> Result<u64, i64>;
    fn close(&mut self, slot: usize) -> Result<(), i64>;
    /// Only an admitted writable descriptor may commit the captured source.
    /// On uncertainty, the owner must refuse further mutations until recovery.
    fn write(&mut self, _slot: usize, _input: &[u8]) -> Result<usize, i64> {
        Err(BAD_HANDLE)
    }
    /// Rename requires a live descriptor and permission on its parent
    /// directory, independently of the descriptor's read/write access.
    fn rename(&mut self, slot: usize, _destination: &str) -> Result<(), i64> {
        self.seek(slot, Seek::Current(0))?;
        Err(READ_ONLY_FS)
    }
    fn remove_entry(&mut self, _path: &str, _kind: RemoveKind) -> Result<(), i64> {
        Err(READ_ONLY_FS)
    }
    fn create_entry(&mut self, _path: &str, _kind: CreateKind, _mode: u16) -> Result<(), i64> {
        Err(READ_ONLY_FS)
    }
}

/// A scoped service receives the live issuing identity and its immutable
/// effective credentials from the scheduler, never a caller-supplied owner
/// or UID/GID. Terminal process cleanup retires its descriptor set.
pub(super) trait ExternalService {
    fn serve(
        &mut self,
        owner: bnix_lifecycle::Pid,
        credentials: bnix_lifecycle::Credentials,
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
        Request::Open { path, access } => {
            let slot = files.open_with_access(path.path(), access)?;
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
        Request::Rename { slot, destination } => files.rename(slot, destination.path()).map(|()| 0),
        Request::Remove { path, kind } => files.remove_entry(path.path(), kind).map(|()| 0),
        Request::Create { path, kind, mode } => {
            files.create_entry(path.path(), kind, mode).map(|()| 0)
        }
        Request::Write {
            slot,
            bytes,
            length,
        } => {
            let count = files.write(slot, &bytes[..length])?;
            if count > length {
                return Err(IO_ERROR);
            }
            Ok(count as i64)
        }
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
