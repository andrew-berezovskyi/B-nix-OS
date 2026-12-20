//! Serialized native ownership of a writable shallow RootFS namespace.
//!
//! Open handles retain file identity and credentials, not a borrowed device
//! or a stale root. Each access resolves the current durable generation.
//! This owner refuses further I/O after an uncertain publication; closing
//! handles remains possible so the device can be recovered and remounted.

use bnix_gpt::Geometry;
use bnix_vfs::Seek;
use core::num::{NonZeroU32, NonZeroU64};

use crate::{
    Checkpoint,
    commit::WritableBlockDevice,
    directory,
    file::{Access, Credentials},
    file_write::{self, Outcome},
    inventory,
    mounted::{MountError, MountedVolume, ReadScratch},
    space::Extent,
    volume_read::{self, Limits, PathScratch, Reader},
};

const MAX_NAME: usize = 128;

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Mount(MountError<E>),
    Lookup(volume_read::Error<E>),
    Write(file_write::Error<E>),
    RecoveryRequired,
    Stale,
    InvalidPath,
    Access,
    DuplicateProcess,
    ProcessLimit,
    UnknownProcess,
    DescriptorLimit,
    InvalidDescriptor,
    Offset,
}

#[derive(Clone, Copy)]
struct Handle {
    name: [u8; MAX_NAME],
    name_len: u8,
    inode: NonZeroU64,
    access: Access,
    cursor: u64,
}

impl Handle {
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).expect("validated filename")
    }
}

struct Process<const FILES: usize> {
    id: NonZeroU64,
    credentials: Credentials,
    handles: [Option<Handle>; FILES],
}

pub struct LookupScratch<'a> {
    pub root: &'a mut [u8],
    pub path: PathScratch<'a>,
    pub limits: Limits,
}

pub struct WriteOptions<'a> {
    pub pinned: &'a [Extent],
    pub inventory_budget: u32,
    pub transfer: NonZeroU32,
}

/// The caller provides one exclusive writable partition and owns the complete
/// reservation list for any externally pinned snapshots. This owner exposes
/// existing shallow file reads, writes and cursor operations. Namespace edits
/// must coordinate their open-handle lifetimes before they are admitted.
pub struct WritableMount<'device, D, const PROCESSES: usize, const FILES: usize> {
    device: &'device mut D,
    geometry: Geometry,
    checkpoint: Checkpoint,
    healthy: bool,
    processes: [Option<Process<FILES>>; PROCESSES],
}

impl<'device, D: WritableBlockDevice, const PROCESSES: usize, const FILES: usize>
    WritableMount<'device, D, PROCESSES, FILES>
{
    /// Reuse the read-only mount validation to admit both full inventories
    /// and confirm the selected checkpoint before acquiring writable ownership.
    pub fn mount(
        device: &'device mut D,
        volume: [u8; 16],
        root: &mut [u8],
        scratch: inventory::Scratch<'_>,
        budget: u32,
    ) -> Result<Self, Error<D::Error>> {
        let geometry = device.geometry();
        let checkpoint = {
            let verified = MountedVolume::<_, 1, 1>::mount(device, volume, root, scratch, budget)
                .map_err(Error::Mount)?;
            verified.checkpoint()
        };
        Ok(Self {
            device,
            geometry,
            checkpoint,
            healthy: true,
            processes: [const { None }; PROCESSES],
        })
    }

    pub fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }

    pub fn requires_recovery(&self) -> bool {
        !self.healthy
    }

    pub fn register(
        &mut self,
        id: NonZeroU64,
        credentials: Credentials,
    ) -> Result<(), Error<D::Error>> {
        self.check_healthy()?;
        if self
            .processes
            .iter()
            .flatten()
            .any(|process| process.id == id)
        {
            return Err(Error::DuplicateProcess);
        }
        let slot = self
            .processes
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::ProcessLimit)?;
        *slot = Some(Process {
            id,
            credentials,
            handles: [None; FILES],
        });
        Ok(())
    }

    pub fn remove(&mut self, id: NonZeroU64) -> Result<(), Error<D::Error>> {
        let index = self.process_index(id)?;
        self.processes[index] = None;
        Ok(())
    }

    pub fn open(
        &mut self,
        id: NonZeroU64,
        name: &str,
        access: Access,
        scratch: LookupScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_healthy()?;
        directory::validate_name(name).map_err(|_| Error::InvalidPath)?;
        if name.len() > MAX_NAME {
            return Err(Error::InvalidPath);
        }
        let index = self.process_index(id)?;
        let process = self.processes[index].as_ref().unwrap();
        let slot = process
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(Error::DescriptorLimit)?;
        let credentials = process.credentials;
        let mut reader = self.reader(scratch.root)?;
        let file = reader
            .open_path_access(name, credentials, access, scratch.path, scratch.limits)
            .map_err(Error::Lookup)?;
        let mut stored_name = [0; MAX_NAME];
        stored_name[..name.len()].copy_from_slice(name.as_bytes());
        self.processes[index].as_mut().unwrap().handles[slot] = Some(Handle {
            name: stored_name,
            name_len: name.len() as u8,
            inode: file.inode_id(),
            access,
            cursor: 0,
        });
        Ok(slot)
    }

    pub fn read(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        output: &mut [u8],
        scratch: LookupScratch<'_>,
        read: ReadScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_healthy()?;
        let (index, credentials, handle) = self.handle(id, descriptor)?;
        if !handle.access.permits_read() {
            return Err(Error::Access);
        }
        let mut reader = self.reader(scratch.root)?;
        let file = reader
            .open_path_access(
                handle.name(),
                credentials,
                handle.access,
                scratch.path,
                scratch.limits,
            )
            .map_err(Error::Lookup)?;
        if file.inode_id() != handle.inode {
            return Err(Error::Stale);
        }
        let count = reader
            .read_open(
                &file,
                handle.cursor,
                output,
                read.inode,
                read.sector,
                read.limit,
            )
            .map_err(Error::Lookup)?;
        let after = handle
            .cursor
            .checked_add(count as u64)
            .ok_or(Error::Offset)?;
        self.set_cursor(index, descriptor, after);
        Ok(count)
    }

    pub fn write(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        scratch: file_write::Scratch<'_>,
        options: WriteOptions<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_healthy()?;
        let (index, credentials, handle) = self.handle(id, descriptor)?;
        if !handle.access.permits_write() {
            return Err(Error::Access);
        }
        let after = handle
            .cursor
            .checked_add(u64::try_from(bytes.len()).map_err(|_| Error::Offset)?)
            .ok_or(Error::Offset)?;
        let result = file_write::write_at(
            self.device,
            file_write::Request {
                volume: self.checkpoint.volume,
                generation: self.checkpoint.generation,
                credentials,
                name: handle.name(),
                inode: handle.inode,
                offset: handle.cursor,
                bytes,
            },
            options.pinned,
            scratch,
            options.inventory_budget,
            options.transfer,
        );
        match result {
            Ok(Outcome::Unchanged { .. }) if bytes.is_empty() => Ok(0),
            Ok(Outcome::Committed {
                commit,
                bytes: count,
                ..
            }) if count == bytes.len()
                && commit.checkpoint.volume == self.checkpoint.volume
                && self.checkpoint.generation.get().checked_add(1)
                    == Some(commit.checkpoint.generation.get()) =>
            {
                self.checkpoint = commit.checkpoint;
                self.set_cursor(index, descriptor, after);
                Ok(count)
            }
            Ok(_) => {
                self.healthy = false;
                Err(Error::RecoveryRequired)
            }
            Err(error) => {
                if matches!(
                    error,
                    file_write::Error::Stale
                        | file_write::Error::Geometry
                        | file_write::Error::Recovery(_)
                        | file_write::Error::AlternateUnverified
                        | file_write::Error::RootChecksum
                        | file_write::Error::Inventory(_)
                        | file_write::Error::Stage(_)
                        | file_write::Error::UncertainStagedIdentity
                        | file_write::Error::UncertainGeometry
                        | file_write::Error::UncertainIndexWrite { .. }
                        | file_write::Error::UncertainIndexTransfer { .. }
                        | file_write::Error::Publish(_)
                ) {
                    self.healthy = false;
                }
                Err(Error::Write(error))
            }
        }
    }

    pub fn seek(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        position: Seek,
        scratch: LookupScratch<'_>,
    ) -> Result<u64, Error<D::Error>> {
        self.check_healthy()?;
        let (index, credentials, handle) = self.handle(id, descriptor)?;
        let after = match position {
            Seek::Absolute(offset) => Some(offset),
            Seek::Current(delta) => handle.cursor.checked_add_signed(delta),
            Seek::End(delta) => {
                let mut reader = self.reader(scratch.root)?;
                let file = reader
                    .open_path_access(
                        handle.name(),
                        credentials,
                        handle.access,
                        scratch.path,
                        scratch.limits,
                    )
                    .map_err(Error::Lookup)?;
                if file.inode_id() != handle.inode {
                    return Err(Error::Stale);
                }
                file.len_bytes().checked_add_signed(delta)
            }
        }
        .ok_or(Error::Offset)?;
        self.set_cursor(index, descriptor, after);
        Ok(after)
    }

    pub fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), Error<D::Error>> {
        let (index, _, _) = self.handle(id, descriptor)?;
        self.processes[index].as_mut().unwrap().handles[descriptor] = None;
        Ok(())
    }

    fn check_healthy(&mut self) -> Result<(), Error<D::Error>> {
        if !self.healthy || self.device.geometry() != self.geometry {
            self.healthy = false;
            return Err(Error::RecoveryRequired);
        }
        Ok(())
    }

    fn reader<'owner, 'root>(
        &'owner mut self,
        root: &'root mut [u8],
    ) -> Result<Reader<'owner, 'root, D>, Error<D::Error>> {
        let reader = match Reader::open(self.device, self.checkpoint.volume, root) {
            Ok(reader) => reader,
            Err(error) => {
                self.healthy = false;
                return Err(Error::Lookup(error));
            }
        };
        if reader.checkpoint() != self.checkpoint {
            self.healthy = false;
            return Err(Error::Stale);
        }
        Ok(reader)
    }

    fn process_index(&self, id: NonZeroU64) -> Result<usize, Error<D::Error>> {
        self.processes
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|process| process.id == id))
            .ok_or(Error::UnknownProcess)
    }

    fn handle(
        &self,
        id: NonZeroU64,
        descriptor: usize,
    ) -> Result<(usize, Credentials, Handle), Error<D::Error>> {
        let index = self.process_index(id)?;
        let process = self.processes[index].as_ref().unwrap();
        let handle = process
            .handles
            .get(descriptor)
            .copied()
            .flatten()
            .ok_or(Error::InvalidDescriptor)?;
        Ok((index, process.credentials, handle))
    }

    fn set_cursor(&mut self, index: usize, descriptor: usize, offset: u64) {
        self.processes[index].as_mut().unwrap().handles[descriptor]
            .as_mut()
            .unwrap()
            .cursor = offset;
    }
}

#[cfg(test)]
mod tests;
