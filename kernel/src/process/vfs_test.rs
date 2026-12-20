//! Two native workers exercise independently owned archive descriptors.
use super::{
    native_files::{ArchiveFiles, CreateKind, FileOperations, Files, READ_ONLY_FS, RemoveKind},
    native_scheduler::{
        Task,
        processes::{Event, Processes},
    },
    *,
};
use bnix_abi::{FIRST_FILE_DESCRIPTOR, syscall};
use bnix_initramfs::Archive;
use bnix_lifecycle::{ExitStatus, INIT, Pid};

const DATA: u64 = 0x0060_0000;
const PROGRESS: u64 = DATA + 8;
const RELEASE: u64 = DATA + 16;
const MOTD: &[u8] = b"B-nix OS archive file ready\n";
const FILE_RETURNS: usize = 16;
const CAPACITY: usize = 3;

global_asm!(include_str!("vfs_test.S"), exit = const syscall::EXIT, data=const DATA, open=const syscall::FILE_OPEN,
    read=const syscall::FILE_READ, seek=const syscall::FILE_SEEK, close=const syscall::FILE_CLOSE,
    fd=const FIRST_FILE_DESCRIPTOR, bad_address=const BAD_ADDRESS, bad_handle=const BAD_HANDLE,
    final_offset=const MOTD.len() - 1);

unsafe extern "C" {
    static bnix_vfs_test_start: u8;
    static bnix_vfs_test_end: u8;
}

fn task<'kernel>(tables: &'kernel Tables, frames: &mut FrameAllocator<'_>) -> Task<'kernel> {
    // SAFETY: The immutable assembly labels bound the position-independent payload.
    let code = unsafe { payload(addr_of!(bnix_vfs_test_start), addr_of!(bnix_vfs_test_end)) };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

fn write(processes: &mut Processes<'_, CAPACITY>, pid: Pid, address: u64, value: u64) {
    processes
        .space_mut(pid)
        .unwrap()
        .copy_to_user(address, &value.to_le_bytes())
        .unwrap();
}

fn ready(processes: &Processes<'_, CAPACITY>, pid: Pid) -> bool {
    let mut bytes = [0; 8];
    processes
        .space(pid)
        .unwrap()
        .copy_from_user(PROGRESS, &mut bytes)
        .unwrap();
    u64::from_le_bytes(bytes) == 1
}

pub(crate) fn run<'kernel>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    archive: &Archive<'kernel>,
) {
    assert_eq!(archive.file("/etc/motd"), Some(MOTD));
    // An immutable archive still validates the same live descriptor and must
    // preserve its cursor when rename is refused. This is independent of the
    // existing two-process Ring 3 VFS event counts below.
    let mut descriptors = Files::new();
    let mut files = ArchiveFiles {
        table: &mut descriptors,
        archive,
    };
    assert_eq!(
        files.create_entry("/etc/new", CreateKind::File, 0o640),
        Err(READ_ONLY_FS)
    );
    assert_eq!(
        files.create_entry("/etc/new", CreateKind::Directory, 0o750),
        Err(READ_ONLY_FS)
    );
    let descriptor = files.open("/etc/motd").unwrap();
    assert_eq!(files.seek(descriptor, bnix_vfs::Seek::Absolute(2)), Ok(2));
    assert_eq!(
        files.rename(descriptor, "/mnt/rootfs/motd"),
        Err(READ_ONLY_FS)
    );
    assert_eq!(files.seek(descriptor, bnix_vfs::Seek::Current(0)), Ok(2));
    files.close(descriptor).unwrap();
    assert_eq!(
        files.rename(descriptor, "/mnt/rootfs/motd"),
        Err(BAD_HANDLE)
    );
    assert_eq!(
        files.remove_entry("/etc/motd", RemoveKind::Unlink),
        Err(READ_ONLY_FS)
    );
    assert_eq!(
        files.remove_entry("/etc", RemoveKind::Rmdir),
        Err(READ_ONLY_FS)
    );
    assert_eq!(archive.file("/etc/motd"), Some(MOTD));
    let baseline = frames.available();
    let mut processes = Processes::<CAPACITY>::new(task(tables, frames));
    let first = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    let second = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    write(&mut processes, first, DATA, 1);
    write(&mut processes, second, DATA, 2);
    let roots = [INIT, first, second].map(|pid| processes.space(pid).unwrap().root());
    assert!(roots[0] != roots[1] && roots[0] != roots[2] && roots[1] != roots[2]);

    let timer = arch::timer::PreemptionTimer::unmask();
    let mut file_returns = 0;
    let mut phase = 0;
    for _ in 0..160 {
        match processes
            .step_with_archive(frames, tables, archive)
            .unwrap()
        {
            Event::FileReturned => file_returns += 1,
            Event::Preempted(_) => {}
            Event::Terminal(pid, notification) => {
                assert_eq!(pid, if phase == 2 { first } else { second });
                assert!(matches!(phase, 2 | 3));
                assert_eq!(notification.parent, INIT);
                assert!(processes.space(pid).is_none());
                assert_eq!(processes.reap(INIT, pid), Ok(Some(ExitStatus::Exited(0))));
                if phase == 3 {
                    phase = 4;
                    break;
                }
                // Only allow B's remaining read after A has closed and exited.
                write(&mut processes, second, RELEASE, 2);
                phase = 3;
            }
            _ => panic!("unexpected event during native VFS proof"),
        }
        if phase == 0 && ready(&processes, first) {
            // B probes A's live descriptor number before opening its own.
            write(&mut processes, second, RELEASE, 1);
            phase = 1;
        }
        if phase == 1 && ready(&processes, second) {
            write(&mut processes, first, RELEASE, 1);
            phase = 2;
        }
    }
    assert_eq!((phase, file_returns), (4, FILE_RETURNS));
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_VFS_OK processes=2 roots=distinct file_returns={file_returns} fd_isolation=1 bad_destinations=2 cursor=unchanged reads=verified seek=verified eof=verified close=verified frames=restored"
    ));
}
