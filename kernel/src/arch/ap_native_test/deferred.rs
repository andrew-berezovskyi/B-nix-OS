//! One real AP syscall parked and executed by the sole BSP resource owner.

use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use super::{
    AddressSpace, Boot, Error, FrameAllocator, Outcome, Tables, WAIT, ap_wake, apic, cpu,
    load_ap_probe, mp, paging, serial, syscall, user,
};
use crate::process::ap_native_scheduler;

mod owner;
use owner::{Slot, Terminal};

const PAYLOAD: &[u8] = b"ap-deferred-write-ok\n";
const GENERATIONS: u8 = 2;
static TARGET: AtomicUsize = AtomicUsize::new(usize::MAX);
static LAPIC: AtomicU32 = AtomicU32::new(u32::MAX);
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
static TLS: AtomicU8 = AtomicU8::new(0);
static OWNER: Slot = Slot::new();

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
    let job = OWNER.current_job(slot).expect("missing owned AP task");
    ap_wake::run_jobs(lapic, top, bytes, GENERATIONS, |generation| {
        if !mp::registered_ap(slot, lapic)
            || paging::root() != root
            || !paging::interrupts_disabled()
            || syscall::ap_native_slot().is_some()
        {
            return Err("owned deferred AP owner mismatch");
        }
        OWNER.run_ap(job, generation, root, |space, continuation| {
            let outcome = syscall::with_ap_entry(slot, lapic, rsp0, bytes, || {
                let result = ap_native_scheduler::run_deferred(space, continuation);
                assert!(syscall::ap_entry_idle());
                result
            })?
            .map_err(|_| "AP deferred scheduler failed")?;
            if paging::root() != root
                || !paging::interrupts_disabled()
                || syscall::ap_native_slot().is_some()
            {
                return Err("AP deferred private entry not restored");
            }
            Ok(outcome)
        })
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
    let continuation = user::UserContinuation::new(ip, sp);
    let retained = frames.available();
    assert!(retained < baseline && space.root() != kernel_root && space.valid_return(ip, sp));
    let mode = env!("BNIX_AP_NATIVE_DEFERRED_WRITE_TEST");
    let cancelled = mode == "cancel";
    let (expected_handle, expected_result) = match mode {
        "valid" | "cancel" => (1, PAYLOAD.len() as i64),
        "bad-address" => (1, -14),
        "bad-handle" => (2, -9),
        _ => unreachable!(),
    };
    let mut result = None;
    let mut stale = 0;
    OWNER.with_owned(slot, space, continuation, |job| {
        LAPIC.store(lapic, Ordering::Relaxed);
        KERNEL_ROOT.store(kernel_root, Ordering::Relaxed);
        TARGET.store(slot, Ordering::Release);
        apic::with_bsp_lapic(boot, |device| {
            ap_wake::send_generation(device, lapic, 1).expect("owned deferred first wake failed");
            assert_eq!(frames.available(), retained);
            assert_eq!(paging::root(), kernel_root);
            assert!(paging::interrupts_disabled());
            let token = OWNER.parked_token(job);
            let service = |token| {
                OWNER.service(
                    token,
                    kernel_root,
                    expected_handle,
                    expected_result == -14,
                    PAYLOAD.len() as u64,
                )
            };
            // A foreign root cannot acquire the current request, even while
            // its legitimate token is live. A replay after service or cancel
            // must likewise fail before accessing the slot's data.
            assert_eq!(service(token.foreign_root()), None);
            assert_eq!(service(token.wrong_generation()), None);
            if cancelled {
                assert!(OWNER.cancel(token, PAYLOAD.len() as u64));
            } else {
                result = service(token);
                assert_eq!(result, Some(expected_result));
            }
            assert_eq!(service(token), None);
            stale += 1;
            assert!(!OWNER.cancel(token, PAYLOAD.len() as u64));
            assert_eq!(frames.available(), retained);
            ap_wake::send_generation(device, lapic, 2)
                .expect("owned deferred terminal wake failed");
            assert_eq!(frames.available(), retained);
            assert_eq!(paging::root(), kernel_root);
            assert!(paging::interrupts_disabled());
            assert_eq!(
                OWNER.retire(job, frames),
                if cancelled {
                    Terminal::Cancelled
                } else {
                    Terminal::Exited(37)
                }
            );
            // The actual old request token remains invalid after destruction.
            assert_eq!(service(token), None);
            stale += 1;
            Ok(())
        })
        .expect("owned deferred BSP LAPIC unavailable");
    });
    assert_eq!(frames.available(), baseline);
    assert!(paging::interrupts_disabled());
    let cpus = boot.cpus().len();
    let tls = TLS.load(Ordering::Acquire);
    if let Some(result) = result {
        let bytes = result.max(0);
        serial::line(format_args!(
            "BNIX_AP_DEFERRED_WRITE_OK cpus={cpus} aps=1 parked=1 requests=1 result={result} bytes={bytes} exit=37 generations=2 tls={tls} frames=recovered irq=masked"
        ));
    } else {
        assert!(cancelled);
    }
    let executed = usize::from(!cancelled);
    let cancelled = usize::from(cancelled);
    serial::line(format_args!(
        "BNIX_AP_DEFERRED_OWNER_OK cpus={cpus} aps=1 parked=1 executed={executed} cancelled={cancelled} resumed={executed} foreign=1 wrong_generation=1 stale={stale} retired=1 generations=2 frames=recovered irq=masked"
    ));
    Ok(())
}
