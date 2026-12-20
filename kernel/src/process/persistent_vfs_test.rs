//! Real Ring 3 file requests against a scoped, mounted read-only VirtIO volume.

use bnix_abi::{FIRST_FILE_DESCRIPTOR, syscall};
use bnix_gpt::block::BlockDevice;
use bnix_lifecycle::{Credentials as ProcessCredentials, ExitStatus, INIT, Pid};
use bnix_rootfs::{
    file::Credentials,
    inode_index,
    mounted::{Error as MountError, MountedVolume, ReadScratch},
    space::Extent,
    volume_read::{self, Limits, PathScratch},
};
use bnix_vfs::{Error as FileError, Seek};
use core::{
    cell::Cell,
    num::{NonZeroU32, NonZeroU64},
};

use super::{
    native_files::{self, ExternalService, FileOperations},
    native_scheduler::{
        Task,
        processes::{Event, Processes},
    },
    *,
};

const DATA: u64 = 0x0060_0000;
const PROGRESS: u64 = DATA + 8;
const RELEASE: u64 = DATA + 16;
const CAPACITY: usize = 4;
const DENIED: i64 = -13;
const SECTOR: usize = 512;
const ALLOWED_CREDENTIALS: ProcessCredentials = ProcessCredentials { uid: 0, gid: 0 };
const DENIED_CREDENTIALS: ProcessCredentials = ProcessCredentials {
    uid: 1000,
    gid: 1000,
};

global_asm!(include_str!("persistent_vfs_test.S"), exit = const syscall::EXIT, data = const DATA,
    open = const syscall::FILE_OPEN, read = const syscall::FILE_READ, seek = const syscall::FILE_SEEK,
    close = const syscall::FILE_CLOSE, fd = const FIRST_FILE_DESCRIPTOR, denied = const DENIED,
    bad_address = const BAD_ADDRESS, bad_handle = const BAD_HANDLE);

unsafe extern "C" {
    static bnix_persistent_vfs_start: u8;
    static bnix_persistent_vfs_end: u8;
}

struct Service<'a, 'device, 'root, D> {
    volume: &'a mut MountedVolume<'device, 'root, D, 3, 1>,
    index: &'a mut [Option<inode_index::Entry>],
    reads: &'a Cell<usize>,
    denied: Pid,
    denied_calls: usize,
    retired: usize,
}

struct Operations<'a, 'device, 'root, D> {
    volume: &'a mut MountedVolume<'device, 'root, D, 3, 1>,
    index: &'a mut [Option<inode_index::Entry>],
    owner: NonZeroU64,
}

impl<D: BlockDevice> FileOperations for Operations<'_, '_, '_, D> {
    fn open(&mut self, path: &str) -> Result<usize, i64> {
        let path = path.strip_prefix('/').ok_or(BAD_ARGUMENT)?;
        self.volume
            .open(
                self.owner,
                path,
                PathScratch {
                    extents: &mut [Extent { start: 0, end: 0 }; 8],
                    index: self.index,
                    sector: &mut [0; SECTOR],
                    inode: &mut [0; SECTOR],
                },
                Limits {
                    directory_blocks: NonZeroU32::new(4).unwrap(),
                    index_blocks: NonZeroU32::new(38).unwrap(),
                    data_transfer: NonZeroU32::MIN,
                },
            )
            .map_err(mount_error)
    }

    fn read(&mut self, slot: usize, output: &mut [u8]) -> Result<usize, i64> {
        self.volume
            .read(
                self.owner,
                slot,
                output,
                ReadScratch {
                    inode: &mut [0; SECTOR],
                    sector: &mut [0; SECTOR],
                    limit: NonZeroU32::MIN,
                },
            )
            .map_err(mount_error)
    }

    fn seek(&mut self, slot: usize, position: Seek) -> Result<u64, i64> {
        self.volume
            .seek(self.owner, slot, position)
            .map_err(mount_error)
    }

    fn close(&mut self, slot: usize) -> Result<(), i64> {
        self.volume.close(self.owner, slot).map_err(mount_error)
    }
}

fn mount_error<E>(error: MountError<E>) -> i64 {
    match error {
        MountError::UnknownProcess
        | MountError::InvalidDescriptor
        | MountError::Descriptor(FileError::InvalidDescriptor) => BAD_HANDLE,
        MountError::DescriptorLimit => -24,
        MountError::Lookup(volume_read::Error::Denied) => DENIED,
        MountError::Lookup(volume_read::Error::Missing) => -2,
        MountError::Lookup(volume_read::Error::NotDirectory) => -20,
        MountError::Lookup(volume_read::Error::NotFile) => -21,
        MountError::Lookup(volume_read::Error::InvalidPath)
        | MountError::Descriptor(FileError::OffsetOutOfRange) => BAD_ARGUMENT,
        _ => IO_ERROR,
    }
}

impl<D: BlockDevice> ExternalService for Service<'_, '_, '_, D> {
    fn serve(
        &mut self,
        owner: Pid,
        credentials: ProcessCredentials,
        space: &mut AddressSpace<'_>,
        request: native_files::Request,
    ) -> i64 {
        let expected = if owner == self.denied {
            DENIED_CREDENTIALS
        } else {
            ALLOWED_CREDENTIALS
        };
        assert_eq!(
            credentials, expected,
            "actual process credentials at dispatch"
        );
        let before = self.reads.get();
        let mut operations = Operations {
            volume: self.volume,
            index: self.index,
            owner: NonZeroU64::new(owner.get()).unwrap(),
        };
        let result = native_files::serve_with(&mut operations, space, request);
        if owner == self.denied {
            assert_eq!(result, DENIED);
            assert_eq!(
                self.reads.get(),
                before,
                "denied root lookup attempted device I/O"
            );
            self.denied_calls += 1;
        }
        result
    }

    fn retire(&mut self, owner: Pid) -> Result<(), Error> {
        let owner = NonZeroU64::new(owner.get()).unwrap();
        self.volume
            .remove(owner)
            .map_err(|_| Error::Control("persistent file owner missing at retirement"))?;
        if !matches!(
            self.volume.seek(owner, 0, Seek::Current(0)),
            Err(MountError::UnknownProcess)
        ) {
            return Err(Error::Control(
                "retired persistent descriptor remained live",
            ));
        }
        self.retired += 1;
        Ok(())
    }
}

fn task<'kernel>(tables: &'kernel Tables, frames: &mut FrameAllocator<'_>) -> Task<'kernel> {
    // SAFETY: Both immutable assembly labels delimit the same payload.
    let code = unsafe {
        payload(
            addr_of!(bnix_persistent_vfs_start),
            addr_of!(bnix_persistent_vfs_end),
        )
    };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

fn write(processes: &mut Processes<'_, CAPACITY>, id: Pid, address: u64, value: u64) {
    processes
        .space_mut(id)
        .unwrap()
        .copy_to_user(address, &value.to_le_bytes())
        .unwrap();
}

fn ready(processes: &Processes<'_, CAPACITY>, id: Pid) -> bool {
    let mut bytes = [0; 8];
    processes
        .space(id)
        .unwrap()
        .copy_from_user(PROGRESS, &mut bytes)
        .unwrap();
    u64::from_le_bytes(bytes) == 1
}

pub(crate) fn run<D: BlockDevice>(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    volume: &mut MountedVolume<'_, '_, D, 3, 1>,
    index: &mut [Option<inode_index::Entry>],
    reads: &Cell<usize>,
) {
    let baseline = frames.available();
    let mut processes = Processes::<CAPACITY>::new(task(tables, frames));
    let first = processes
        .spawn_with_credentials(INIT, task(tables, frames), frames, ALLOWED_CREDENTIALS)
        .unwrap();
    let second = processes
        .spawn_with_credentials(INIT, task(tables, frames), frames, ALLOWED_CREDENTIALS)
        .unwrap();
    let denied = processes
        .spawn_with_credentials(INIT, task(tables, frames), frames, DENIED_CREDENTIALS)
        .unwrap();
    let roots = [INIT, first, second, denied].map(|id| processes.space(id).unwrap().root());
    for (index, root) in roots.iter().enumerate() {
        assert!(!roots[..index].contains(root));
    }
    for (id, kind) in [(first, 1), (second, 2), (denied, 3)] {
        write(&mut processes, id, DATA, kind);
        // The checked mounted owner receives the actual admitted process
        // credentials, including for the deliberately denied third worker.
        let credentials = processes.credentials(id).unwrap();
        assert!(
            volume
                .register(
                    NonZeroU64::new(id.get()).unwrap(),
                    Credentials {
                        uid: credentials.uid,
                        gid: credentials.gid,
                    },
                )
                .is_ok()
        );
    }
    let mut service = Service {
        volume,
        index,
        reads,
        denied,
        denied_calls: 0,
        retired: 0,
    };
    let timer = arch::timer::PreemptionTimer::unmask();
    let mut phase = 0;
    let mut file_returns = 0;
    let mut denied_exited = false;
    for _ in 0..256 {
        match processes.step_with_external(frames, &mut service).unwrap() {
            Event::FileReturned => file_returns += 1,
            Event::Preempted(_) => {}
            Event::Terminal(id, notification) => {
                assert_eq!(notification.parent, INIT);
                assert!(processes.space(id).is_none());
                assert_eq!(
                    processes.reap(INIT, id),
                    Ok(Some(ExitStatus::Exited(0))),
                    "persistent worker {}",
                    id.get()
                );
                if id == denied {
                    assert!(!denied_exited);
                    denied_exited = true;
                } else if id == first && phase == 2 {
                    write(&mut processes, second, RELEASE, 2);
                    phase = 3;
                } else if id == second && phase == 3 {
                    phase = 4;
                } else {
                    panic!("unexpected persistent file process termination");
                }
            }
            _ => panic!("unexpected persistent file syscall outcome"),
        }
        if phase == 0 && ready(&processes, first) {
            write(&mut processes, second, RELEASE, 1);
            phase = 1;
        }
        if phase == 1 && ready(&processes, second) {
            write(&mut processes, first, RELEASE, 1);
            phase = 2;
        }
        if phase == 4 && denied_exited {
            break;
        }
    }
    assert_eq!(
        (phase, file_returns, service.denied_calls, service.retired),
        (4, 11, 1, 3)
    );
    assert!(denied_exited);
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_PERSISTENT_VFS_OK processes=3 roots=distinct file_returns={file_returns} fd_isolation=1 bad_destinations=2 denied=1 denied_reads=0 cursor=unchanged data=verified seek=verified eof=verified retired=3 frames=restored"
    ));
}
