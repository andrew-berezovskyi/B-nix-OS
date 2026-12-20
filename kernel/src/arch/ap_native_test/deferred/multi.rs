//! Two independently owned AP requests and a generation-safe slot reuse.

use bnix_lifecycle::{ExitStatus, INIT, ProcessTable};
use core::sync::atomic::{AtomicU8, Ordering};

use super::{
    AddressSpace, Boot, Error, FrameAllocator, OWNERS, Tables, Terminal, ap_wake, apic,
    load_ap_probe, paging, publish_targets, serial, user,
};

pub(super) const ENABLED: bool = matches!(
    env!("BNIX_AP_NATIVE_DEFERRED_WRITE_TEST").as_bytes(),
    b"multi"
);
const PAYLOAD_BYTES: u64 = 21;
static ENTRY_SCOPES: AtomicU8 = AtomicU8::new(0);

/// Both real APs must publish their private ordinary syscall-entry scopes
/// before either enters its first ELF. This bounds and witnesses overlapping
/// entry authority, independently of the later simultaneously parked requests.
pub(super) fn rendezvous_entry(index: usize) {
    assert!(index < 2);
    assert_eq!(
        ENTRY_SCOPES.fetch_or(1 << index, Ordering::AcqRel) & (1 << index),
        0
    );
    assert!(
        (0..super::WAIT).any(|_| {
            let both = ENTRY_SCOPES.load(Ordering::Acquire) == 3;
            if !both {
                core::hint::spin_loop();
            }
            both
        }),
        "multi AP ordinary entry rendezvous did not complete"
    );
}
// The fixture's BSP supplies this terminal status for a cancelled child.
// The cancelled AP never executes a user EXIT syscall.
const CANCELLED_STATUS: u32 = 125;

fn load<'kernel>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    payload: &[u8],
) -> Result<(AddressSpace<'kernel>, user::UserContinuation), Error> {
    let (space, ip, sp) = load_ap_probe(
        tables,
        frames,
        include_bytes!(concat!(
            env!("OUT_DIR"),
            "/ap-native-deferred-write-probe.elf"
        )),
        &[b"ap-native-deferred-write-probe", payload],
    )
    .map_err(|_| Error::Control("multi-AP deferred ELF rejected"))?;
    assert!(space.valid_return(ip, sp));
    Ok((space, user::UserContinuation::new(ip, sp)))
}

pub(super) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
) -> Result<(), Error> {
    let mut aps = boot
        .cpus()
        .iter()
        .copied()
        .enumerate()
        .filter(|&(slot, _)| slot != boot.bsp());
    let (first_slot, first_lapic) = aps
        .next()
        .ok_or(Error::Control("multi deferred requires two APs"))?;
    let (second_slot, second_lapic) = aps
        .next()
        .ok_or(Error::Control("multi deferred requires two APs"))?;
    let mut processes = ProcessTable::<3>::new().expect("multi deferred process table unavailable");
    let first_pid = processes.spawn(INIT).expect("first AP process identity");
    let second_pid = processes.spawn(INIT).expect("second AP process identity");
    assert_ne!(first_pid, second_pid);
    let kernel_root = paging::root();
    let baseline = frames.available();
    let (first_space, first_state) = load(tables, frames, b"A")?;
    let first_root = first_space.root();
    let first_retained = frames.available();
    let (second_space, second_state) = match load(tables, frames, b"B") {
        Ok(task) => task,
        Err(error) => {
            first_space.destroy(frames);
            return Err(error);
        }
    };
    assert_ne!(first_root, second_space.root());
    assert_ne!(first_root, kernel_root);
    assert_ne!(second_space.root(), kernel_root);
    let pair_retained = frames.available();
    assert!(pair_retained < first_retained && first_retained < baseline);
    let (first, second) = (&OWNERS[0], &OWNERS[1]);
    let mut stale = None;
    first.with_owned(
        first_slot,
        first_lapic,
        first_pid,
        first_space,
        first_state,
        |first_job| {
            second.with_owned(
                second_slot,
                second_lapic,
                second_pid,
                second_space,
                second_state,
                |second_job| {
                    publish_targets(&[first_slot, second_slot]);
                    apic::with_bsp_lapic(boot, |device| {
                        // Both APs receive actual wake IPIs before either request is
                        // serviced. Both independently park with their roots retained.
                        ap_wake::send_generation_during(device, first_lapic, 1, || {
                            ap_wake::send_generation(device, second_lapic, 1)
                        })
                        .expect("paired AP deferred first wakes failed");
                        assert_eq!(frames.available(), pair_retained);
                        assert_eq!(paging::root(), kernel_root);
                        assert!(paging::interrupts_disabled());
                        let first_token = first.parked_token(first_job);
                        let second_token = second.parked_token(second_job);
                        assert_eq!(processes.reap(INIT, first_pid), Ok(None));
                        assert_eq!(processes.reap(INIT, second_pid), Ok(None));
                        // Both roots and PIDs remain live while crossing tokens.
                        assert_eq!(first.service(second_token, 1, false, PAYLOAD_BYTES), None);
                        assert_eq!(second.service(first_token, 1, false, PAYLOAD_BYTES), None);
                        assert_eq!(
                            first.service(first_token, 1, false, PAYLOAD_BYTES),
                            Some(PAYLOAD_BYTES as i64)
                        );
                        assert!(second.cancel(second_token, PAYLOAD_BYTES));
                        stale = Some(first_token);
                        assert_eq!(frames.available(), pair_retained);
                        ap_wake::send_generation(device, second_lapic, 2)
                            .expect("cancelled AP retirement wake failed");
                        assert_eq!(second.retire(second_job, frames), Terminal::Cancelled);
                        assert_eq!(frames.available(), first_retained);
                        processes
                            .exit(second_pid, ExitStatus::Exited(CANCELLED_STATUS))
                            .expect("cancelled AP process lifecycle retirement");
                        assert_eq!(
                            processes.reap(INIT, second_pid),
                            Ok(Some(ExitStatus::Exited(CANCELLED_STATUS)))
                        );
                        assert_eq!(processes.reap(INIT, first_pid), Ok(None));
                        ap_wake::send_generation(device, first_lapic, 2)
                            .expect("first AP terminal wake failed");
                        assert_eq!(first.retire(first_job, frames), Terminal::Exited(37));
                        assert_eq!(frames.available(), baseline);
                        processes
                            .exit(first_pid, ExitStatus::Exited(37))
                            .expect("first AP process lifecycle retirement");
                        assert_eq!(
                            processes.reap(INIT, first_pid),
                            Ok(Some(ExitStatus::Exited(37)))
                        );
                        Ok(())
                    })
                    .expect("paired deferred BSP LAPIC unavailable");
                },
            );
        },
    );
    assert_eq!(frames.available(), baseline);
    assert_eq!(
        processes.reap(INIT, first_pid),
        Err(bnix_lifecycle::Error::Missing)
    );
    assert_eq!(
        processes.reap(INIT, second_pid),
        Err(bnix_lifecycle::Error::Missing)
    );
    let old_token = stale.expect("missing first AP's real retired request token");
    let third_pid = processes.spawn(INIT).expect("reused slot process identity");
    assert!(third_pid > first_pid && third_pid > second_pid);
    let (third_space, third_state) = load(tables, frames, b"C")?;
    // First-fit allocator should reuse the original root. Require this so a
    // stale-token rejection cannot be explained by the physical root alone.
    assert_eq!(third_space.root(), first_root);
    let third_retained = frames.available();
    first.with_owned(
        first_slot,
        first_lapic,
        third_pid,
        third_space,
        third_state,
        |third_job| {
            apic::with_bsp_lapic(boot, |device| {
                // The earlier AP exhausted its twice-authorized scope, and the
                // selected AP must reject a replay before its third real wake.
                assert!(ap_wake::send_generation(device, second_lapic, 3).is_err());
                assert!(ap_wake::send_generation(device, first_lapic, 2).is_err());
                ap_wake::send_generation(device, first_lapic, 3)
                    .expect("reused AP first wake failed");
                let third_token = first.parked_token(third_job);
                assert!(old_token.proves_reuse(third_token));
                assert_eq!(first.service(old_token, 1, false, PAYLOAD_BYTES), None);
                assert!(!first.cancel(old_token, PAYLOAD_BYTES));
                assert_eq!(frames.available(), third_retained);
                assert_eq!(processes.reap(INIT, third_pid), Ok(None));
                assert_eq!(
                    first.service(third_token, 1, false, PAYLOAD_BYTES),
                    Some(PAYLOAD_BYTES as i64)
                );
                ap_wake::send_generation(device, first_lapic, 4)
                    .expect("reused AP terminal wake failed");
                assert_eq!(first.retire(third_job, frames), Terminal::Exited(37));
                assert_eq!(frames.available(), baseline);
                processes
                    .exit(third_pid, ExitStatus::Exited(37))
                    .expect("reused AP process lifecycle retirement");
                assert_eq!(
                    processes.reap(INIT, third_pid),
                    Ok(Some(ExitStatus::Exited(37)))
                );
                assert_eq!(
                    processes.reap(INIT, third_pid),
                    Err(bnix_lifecycle::Error::Missing)
                );
                Ok(())
            })
            .expect("reused deferred BSP LAPIC unavailable");
        },
    );
    assert_eq!(frames.available(), baseline);
    assert_eq!(paging::root(), kernel_root);
    assert!(paging::interrupts_disabled());
    let cpus = boot.cpus().len();
    serial::line(format_args!(
        "BNIX_AP_DEFERRED_MULTI_OK cpus={cpus} aps=2 jobs=3 parked=3 overlap=2 scopes=2 serviced=2 cancelled=1 resumed=2 cross=2 stale=1 wake_denied=2 reaped=3 generations=6 frames=recovered irq=masked"
    ));
    Ok(())
}
