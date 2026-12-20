//! Bounded ordinary native SYSCALL context on a registered AP.

use core::ptr::{self, null_mut};
use core::sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use bnix_memory::FrameAllocator;

use super::{ap_wake, apic, cpu, mp, paging, serial, syscall, user};
use crate::boot::mp::Boot;
use crate::memory::paging::{Error, Tables, space::AddressSpace};
use crate::process::{self, Outcome, elf::load_ap_probe};

pub(crate) const ENABLED: bool = matches!(option_env!("BNIX_AP_NATIVE_CONTEXT_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));
const WAIT: usize = 250_000_000;
const PATH: &str = "/bin/shell";
const ROUNDS: u8 = 2;
static DENIED: AtomicUsize = AtomicUsize::new(0);
static DENIED_WRITE: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn record_denial(call: u64) {
    assert!(syscall::ap_native_slot().is_some());
    DENIED.fetch_add(1, Ordering::Relaxed);
    if call == bnix_abi::syscall::WRITE {
        DENIED_WRITE.fetch_add(1, Ordering::Relaxed);
    }
}

struct Request {
    target: AtomicUsize,
    lapic: AtomicU32,
    kernel_root: AtomicU64,
    root: AtomicU64,
    entry: AtomicU64,
    stack: AtomicU64,
    space: AtomicPtr<AddressSpace<'static>>,
    generation: AtomicU8,
    acknowledged: AtomicU8,
    acknowledged_root: AtomicU64,
    status: AtomicU32,
}

static REQUEST: Request = Request {
    target: AtomicUsize::new(usize::MAX),
    lapic: AtomicU32::new(u32::MAX),
    kernel_root: AtomicU64::new(0),
    root: AtomicU64::new(0),
    entry: AtomicU64::new(0),
    stack: AtomicU64::new(0),
    space: AtomicPtr::new(null_mut()),
    generation: AtomicU8::new(0),
    acknowledged: AtomicU8::new(0),
    acknowledged_root: AtomicU64::new(0),
    status: AtomicU32::new(u32::MAX),
};

pub(super) fn run_ap(slot: usize, lapic: u32, root: u64, rsp0: u64, top: u64, bytes: u64) {
    if !(0..WAIT).any(|_| {
        let published = REQUEST.target.load(Ordering::Acquire) != usize::MAX;
        if !published {
            core::hint::spin_loop();
        }
        published
    }) || REQUEST.target.load(Ordering::Relaxed) != slot
        || REQUEST.lapic.load(Ordering::Relaxed) != lapic
        || REQUEST.kernel_root.load(Ordering::Relaxed) != root
        || !mp::registered_ap(slot, lapic)
        || !paging::interrupts_disabled()
    {
        return;
    }
    let features = cpu::detect().expect("registered AP legacy FP and SYSCALL policy");
    user::init_extended_state(features.fsgsbase);
    ap_wake::run_jobs(lapic, top, bytes, ROUNDS, |generation| {
        execute(slot, lapic, root, rsp0, bytes, generation)
    });
}

fn execute(
    slot: usize,
    lapic: u32,
    root: u64,
    rsp0: u64,
    bytes: u64,
    generation: u8,
) -> Result<(), &'static str> {
    if !mp::registered_ap(slot, lapic)
        || REQUEST.target.load(Ordering::Acquire) != slot
        || REQUEST.lapic.load(Ordering::Relaxed) != lapic
        || REQUEST.kernel_root.load(Ordering::Relaxed) != root
        || paging::root() != root
        || !paging::interrupts_disabled()
        || REQUEST.acknowledged.load(Ordering::Acquire) != generation - 1
        || REQUEST
            .generation
            .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
    {
        return Err("AP native context owner or generation mismatch");
    }
    let address = REQUEST.space.load(Ordering::Acquire);
    let user_root = REQUEST.root.load(Ordering::Relaxed);
    let entry = REQUEST.entry.load(Ordering::Relaxed);
    let stack = REQUEST.stack.load(Ordering::Relaxed);
    if address.is_null() || user_root == root {
        return Err("AP native context missing its retained user root");
    }
    // SAFETY: The BSP gives this registered AP the only access to the
    // address-space object after publication. The submitting stack scope
    // stays live, with its root and shared supervisor mappings pinned, until
    // the exact terminal and hardware acknowledgements. It performs no
    // mutation or access while this loan is outstanding. Timeout halts the
    // disposable VM in the submitting scope, without releasing the loan.
    let space = unsafe { &*address };
    if space.root() != user_root || !space.valid_return(entry, stack) {
        return Err("AP native context loan does not match the published root");
    }
    // A plausible aligned address inside the same stack and a shortened
    // extent must both fail before installing any alternate-GS or LSTAR owner.
    for (bad_top, bad_bytes) in [(rsp0 - 16, bytes), (rsp0, bytes - 16)] {
        assert!(
            syscall::with_ap_entry(slot, lapic, bad_top, bad_bytes, || {
                panic!("invalid AP entry stack reached its continuation")
            })
            .is_err()
        );
        assert!(syscall::ap_native_slot().is_none());
    }
    let outcome = syscall::with_ap_entry(slot, lapic, rsp0, bytes, || {
        process::run_ap_terminal(space, entry, stack)
    })?
    .map_err(|_| "ordinary native AP process failed")?;
    let Outcome::Exited(status) = outcome else {
        return Err("ordinary native AP process did not exit");
    };
    if paging::root() != root
        || !paging::interrupts_disabled()
        || syscall::ap_native_slot().is_some()
    {
        return Err("AP native context did not restore its private dispatcher");
    }
    // No borrow of the loan is used after the release. The wake transport
    // additionally acknowledges this generation after this function returns.
    REQUEST.status.store(status, Ordering::Relaxed);
    REQUEST
        .acknowledged_root
        .store(user_root, Ordering::Relaxed);
    REQUEST.space.store(null_mut(), Ordering::Release);
    REQUEST.acknowledged.store(generation, Ordering::Release);
    Ok(())
}

pub(crate) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
    archive: &bnix_initramfs::Archive<'_>,
) -> Result<(), Error> {
    if !paging::interrupts_disabled()
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(boot.bsp())
        || REQUEST.target.load(Ordering::Acquire) != usize::MAX
    {
        return Err(Error::Control(
            "ordinary AP context requires the verified BSP",
        ));
    }
    let (owner, &lapic) = boot
        .cpus()
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != boot.bsp())
        .ok_or(Error::Control("ordinary AP context requires an AP"))?;
    let file = archive
        .file(PATH)
        .ok_or(Error::Control("ordinary AP context missing shell ELF"))?;
    let kernel_root = paging::root();
    let baseline = frames.available();
    let load = |frames: &mut FrameAllocator<'_>, command| {
        load_ap_probe(tables, frames, file, &[PATH.as_bytes(), b"-c", command])
            .map_err(|_| Error::Control("ordinary AP context shell ELF rejected"))
    };
    let (first, first_ip, first_sp) = load(frames, b"echo ap-native-forbidden-output")?;
    let (second, second_ip, second_sp) = match load(frames, b"exit 29") {
        Ok(task) => task,
        Err(error) => {
            first.destroy(frames);
            return Err(error);
        }
    };
    let first_root = first.root();
    let second_root = second.root();
    let retained = frames.available();
    if first_root == second_root
        || first_root == kernel_root
        || second_root == kernel_root
        || retained >= baseline
        || !first.valid_return(first_ip, first_sp)
        || !second.valid_return(second_ip, second_sp)
    {
        first.destroy(frames);
        second.destroy(frames);
        return Err(Error::Control(
            "ordinary AP context requires independent validated roots",
        ));
    }
    REQUEST.lapic.store(lapic, Ordering::Relaxed);
    REQUEST.kernel_root.store(kernel_root, Ordering::Relaxed);
    REQUEST.target.store(owner, Ordering::Release);
    // Retain both roots through both generations. The address-space loan
    // never escapes this stack frame on failure: panic aborts, without unwind.
    apic::with_bsp_lapic(boot, |device| {
        for (generation, space, root, ip, sp, exit) in [
            (1, &first, first_root, first_ip, first_sp, 1),
            (2, &second, second_root, second_ip, second_sp, 29),
        ] {
            assert_eq!(REQUEST.acknowledged.load(Ordering::Acquire), generation - 1);
            assert!(REQUEST.space.load(Ordering::Acquire).is_null());
            REQUEST.root.store(root, Ordering::Relaxed);
            REQUEST.entry.store(ip, Ordering::Relaxed);
            REQUEST.stack.store(sp, Ordering::Relaxed);
            REQUEST.status.store(u32::MAX, Ordering::Relaxed);
            REQUEST.acknowledged_root.store(0, Ordering::Relaxed);
            REQUEST.space.store(
                ptr::from_ref(space)
                    .cast_mut()
                    .cast::<AddressSpace<'static>>(),
                Ordering::Release,
            );
            REQUEST.generation.store(generation, Ordering::Release);
            ap_wake::send_generation(device, lapic, generation)
                .expect("ordinary AP context loan timed out");
            assert_eq!(REQUEST.generation.load(Ordering::Acquire), 0);
            assert_eq!(REQUEST.acknowledged.load(Ordering::Acquire), generation);
            assert_eq!(REQUEST.acknowledged_root.load(Ordering::Acquire), root);
            assert_eq!(REQUEST.status.load(Ordering::Acquire), exit);
            assert_eq!(DENIED.load(Ordering::Acquire), 1);
            assert_eq!(DENIED_WRITE.load(Ordering::Acquire), 1);
            assert!(REQUEST.space.load(Ordering::Acquire).is_null());
            assert_eq!(paging::root(), kernel_root);
            assert_eq!(frames.available(), retained);
        }
        Ok(())
    })
    .expect("ordinary AP context transport failed");
    first.destroy(frames);
    second.destroy(frames);
    assert_eq!(frames.available(), baseline);
    assert!(paging::interrupts_disabled());
    let cpus = boot.cpus().len();
    serial::line(format_args!(
        "BNIX_AP_NATIVE_CONTEXT_OK cpus={cpus} aps=1 tasks=2 exits=2 generations=2 denied=1 frames=recovered irq=masked"
    ));
    Ok(())
}
