use bnix_memory::FrameAllocator;

use super::{Outcome, elf};
use crate::{arch, memory::paging::Tables};

pub(crate) fn run(kernel: &Tables, frames: &mut FrameAllocator<'_>, executable: &[u8]) {
    let baseline = frames.available();
    let cases: &[(&[u8], u32)] = &[
        (b"echo shell: native command executed", 0),
        (b"help", 0),
        (b"exit 37", 37),
        (b"unsupported", 127),
        (b"exit 256", 2),
    ];
    for &(command, expected) in cases {
        let args: &[&[u8]] = &[b"/bin/shell", b"-c", command];
        let loaded = elf::load(kernel, frames, executable, args, &[]).expect("load native shell");
        assert_eq!(
            loaded.run(frames).expect("run native shell"),
            Outcome::Exited(expected)
        );
        assert_eq!(frames.available(), baseline);
    }
    arch::serial::line(format_args!(
        "BNIX_SHELL_OK cases=5 statuses=0,0,37,127,2 frames={baseline} restored={}",
        frames.available()
    ));
}
