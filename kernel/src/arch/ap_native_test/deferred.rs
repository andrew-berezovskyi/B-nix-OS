//! One real AP syscall parked and executed by the sole BSP resource owner.

use core::{
    ptr,
    sync::atomic::{AtomicPtr, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

use super::{
    AddressSpace, Boot, Error, FrameAllocator, Outcome, Tables, WAIT, ap_wake, apic, cpu,
    load_ap_probe, mp, paging, serial, syscall, user,
};
use crate::process::ap_native_scheduler::{self, DeferredSlice, DeferredWrite};

const PAYLOAD: &[u8] = b"ap-deferred-write-ok\n";
const GENERATIONS: u8 = 2;
static TARGET: AtomicUsize = AtomicUsize::new(usize::MAX);
static LAPIC: AtomicU32 = AtomicU32::new(u32::MAX);
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
static USER_ROOT: AtomicU64 = AtomicU64::new(0);
static SPACE: AtomicPtr<AddressSpace<'static>> = AtomicPtr::new(ptr::null_mut());
static CONTINUATION: AtomicPtr<user::UserContinuation> = AtomicPtr::new(ptr::null_mut());
static PUBLISHED: AtomicU8 = AtomicU8::new(0);
static ACK: AtomicU8 = AtomicU8::new(0);
static ACK_ROOT: AtomicU64 = AtomicU64::new(0);
static HANDLE: AtomicU64 = AtomicU64::new(0);
static ADDRESS: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);
static EXIT: AtomicU32 = AtomicU32::new(u32::MAX);
static TLS: AtomicU8 = AtomicU8::new(0);

pub(super) fn run_ap(slot: usize, lapic: u32, root: u64, rsp0: u64, top: u64, bytes: u64) {
    if !(0..WAIT).any(|_| {
        let ready = TARGET.load(Ordering::Acquire) != usize::MAX;
        if !ready {
            core::hint::spin_loop();
        }
        ready
    }) || TARGET.load(Ordering::Relaxed) != slot
    {
        return;
    }
    assert_eq!(LAPIC.load(Ordering::Relaxed), lapic);
    assert_eq!(KERNEL_ROOT.load(Ordering::Relaxed), root);
    assert!(mp::registered_ap(slot, lapic));
    assert!(paging::interrupts_disabled());
    let features = cpu::detect().expect("AP deferred feature policy");
    user::init_extended_state(features.fsgsbase);
    TLS.store(u8::from(features.fsgsbase), Ordering::Release);
    ap_wake::run_jobs(lapic, top, bytes, GENERATIONS, |generation| {
        if TARGET.load(Ordering::Acquire) != slot
            || !mp::registered_ap(slot, lapic)
            || paging::root() != root
            || !paging::interrupts_disabled()
            || ACK.load(Ordering::Acquire) != generation - 1
            || PUBLISHED
                .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err("AP deferred owner/generation mismatch");
        }
        let space_ptr = SPACE.load(Ordering::Acquire);
        let continuation_ptr = CONTINUATION.load(Ordering::Acquire);
        if space_ptr.is_null() || continuation_ptr.is_null() {
            return Err("AP deferred loan absent");
        }
        // SAFETY: The BSP owns both values on its live stack and exclusively
        // lends them for the claimed generation. No BSP accesses until both
        // the release acknowledgement and hardware wake acknowledgement.
        // A timeout aborts while the BSP still retains the allocated root.
        let (space, continuation) = unsafe { (&*space_ptr, &mut *continuation_ptr) };
        let user_root = USER_ROOT.load(Ordering::Relaxed);
        let (ip, sp) = continuation.ip_sp();
        if space.root() != user_root || user_root == root || !space.valid_return(ip, sp) {
            return Err("AP deferred loan root/return mismatch");
        }
        let outcome = syscall::with_ap_entry(slot, lapic, rsp0, bytes, || {
            let result = ap_native_scheduler::run_deferred(space, continuation);
            assert!(syscall::ap_entry_idle());
            result
        })?
        .map_err(|_| "AP deferred scheduler failed")?;
        match (generation, outcome) {
            (1, DeferredSlice::Parked(request)) => {
                let (ip, sp) = continuation.ip_sp();
                if !space.valid_return(ip, sp) {
                    return Err("AP parked invalid return");
                }
                HANDLE.store(request.handle, Ordering::Relaxed);
                ADDRESS.store(request.address, Ordering::Relaxed);
                COUNT.store(request.count, Ordering::Relaxed);
            }
            (2, DeferredSlice::Terminal(Outcome::Exited(37))) => EXIT.store(37, Ordering::Relaxed),
            _ => return Err("AP deferred slice did not park then exit"),
        }
        if paging::root() != root
            || !paging::interrupts_disabled()
            || syscall::ap_native_slot().is_some()
        {
            return Err("AP deferred private entry not restored");
        }
        // Both borrows are dead before publishing the release.
        SPACE.store(ptr::null_mut(), Ordering::Relaxed);
        CONTINUATION.store(ptr::null_mut(), Ordering::Relaxed);
        ACK_ROOT.store(user_root, Ordering::Relaxed);
        ACK.store(generation, Ordering::Release);
        Ok(())
    });
}

pub(super) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
) -> Result<(), Error> {
    if !paging::interrupts_disabled()
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(boot.bsp())
    {
        return Err(Error::Control("AP deferred probe needs verified BSP"));
    }
    let (slot, &lapic) = boot
        .cpus()
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != boot.bsp())
        .ok_or(Error::Control("AP deferred probe needs an AP"))?;
    let kernel_root = paging::root();
    let baseline = frames.available();
    let (space, ip, sp) = load_ap_probe(
        tables,
        frames,
        include_bytes!(concat!(
            env!("OUT_DIR"),
            "/ap-native-deferred-write-probe.elf"
        )),
        &[b"ap-native-deferred-write-probe"],
    )
    .map_err(|_| Error::Control("AP deferred ELF rejected"))?;
    let user_root = space.root();
    let mut continuation = user::UserContinuation::new(ip, sp);
    let retained = frames.available();
    assert!(retained < baseline && user_root != kernel_root && space.valid_return(ip, sp));
    LAPIC.store(lapic, Ordering::Relaxed);
    KERNEL_ROOT.store(kernel_root, Ordering::Relaxed);
    USER_ROOT.store(user_root, Ordering::Relaxed);
    TARGET.store(slot, Ordering::Release);
    let (expected_handle, expected_result) = match env!("BNIX_AP_NATIVE_DEFERRED_WRITE_TEST") {
        "valid" => (1, PAYLOAD.len() as i64),
        "bad-address" => (1, -14),
        "bad-handle" => (2, -9),
        _ => unreachable!(),
    };
    let mut result = i64::MIN;
    apic::with_bsp_lapic(boot, |device| {
        for generation in 1..=GENERATIONS {
            assert_eq!(ACK.load(Ordering::Acquire), generation - 1);
            assert!(SPACE.load(Ordering::Relaxed).is_null());
            assert!(CONTINUATION.load(Ordering::Relaxed).is_null());
            ACK_ROOT.store(0, Ordering::Relaxed);
            SPACE.store(
                ptr::from_ref(&space)
                    .cast_mut()
                    .cast::<AddressSpace<'static>>(),
                Ordering::Relaxed,
            );
            CONTINUATION.store(ptr::from_mut(&mut continuation), Ordering::Relaxed);
            PUBLISHED.store(generation, Ordering::Release);
            // A failure must halt with the borrowed objects and frames retained.
            ap_wake::send_generation(device, lapic, generation)
                .expect("AP deferred transport timed out");
            assert_eq!(ACK.load(Ordering::Acquire), generation);
            assert_eq!(PUBLISHED.load(Ordering::Relaxed), 0);
            assert_eq!(ACK_ROOT.load(Ordering::Relaxed), user_root);
            assert!(SPACE.load(Ordering::Relaxed).is_null());
            assert!(CONTINUATION.load(Ordering::Relaxed).is_null());
            assert_eq!(frames.available(), retained);
            assert_eq!(paging::root(), kernel_root);
            assert!(paging::interrupts_disabled());
            if generation == 1 {
                assert_eq!(EXIT.load(Ordering::Relaxed), u32::MAX);
                let (return_ip, return_sp) = continuation.ip_sp();
                assert!(space.valid_return(return_ip, return_sp));
                let request = DeferredWrite {
                    handle: HANDLE.load(Ordering::Relaxed),
                    address: ADDRESS.load(Ordering::Relaxed),
                    count: COUNT.load(Ordering::Relaxed),
                };
                assert_eq!(request.handle, expected_handle);
                assert_eq!(request.address == 0, expected_result == -14);
                assert_eq!(request.count, PAYLOAD.len() as u64);
                result = ap_native_scheduler::execute_deferred_write(&space, kernel_root, request)
                    .expect("BSP lost deferred WRITE ownership");
                assert_eq!(result, expected_result);
                continuation.set_syscall_result(result);
            }
        }
        Ok(())
    })
    .expect("AP deferred BSP LAPIC unavailable");
    assert_eq!(EXIT.load(Ordering::Acquire), 37);
    assert_eq!(frames.available(), retained);
    space.destroy(frames);
    assert_eq!(frames.available(), baseline);
    assert!(paging::interrupts_disabled());
    let cpus = boot.cpus().len();
    let bytes = result.max(0);
    let tls = TLS.load(Ordering::Acquire);
    serial::line(format_args!(
        "BNIX_AP_DEFERRED_WRITE_OK cpus={cpus} aps=1 parked=1 requests=1 result={result} bytes={bytes} exit=37 generations=2 tls={tls} frames=recovered irq=masked"
    ));
    Ok(())
}
