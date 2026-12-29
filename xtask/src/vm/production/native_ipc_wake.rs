//! Exercise a parked short receive through the ordinary scheduler.
use super::*;

const TRACE: &str = "BNIX_IPC_WAKE ";
const PARK: &str = "BNIX_IPC_WAKE parked=2";
const RESUME: &str = "init: IPC sender resumed";
const COMMIT: &str = "BNIX_IPC_WAKE committed_sender=1 bytes=13";

pub(crate) fn native_ipc_wake() -> Result {
    let stock = image(Profile::Normal)?;
    let original = fs::read(&stock)?;
    let normal = Profile::Normal.output();
    for (path, marker) in [("iso/boot/bnix-kernel", TRACE), ("initramfs.bnix", RESUME)] {
        if fs::read(normal.join(path))?
            .windows(marker.len())
            .any(|w| w == marker.as_bytes())
        {
            return Err("private IPC wake probe leaked into stock image".into());
        }
    }
    let profile = Profile::NativeIpcWake;
    let iso = image(profile)?;
    let output = profile.output();
    for cpu in ["qemu64", "max"] {
        let id = format!("native-ipc-wake-{cpu}");
        let vars = copy_vars(&output, &id)?;
        boot_case(
            qemu(&iso, &vars, 256, 1, true, cpu),
            &output,
            &id,
            &COMMANDS,
            |log| {
                super::super::native_topology_verdict(log, 1)?;
                ap_timer_verdict(log, 1, true)?;
                frozen_tables_verdict(log, INIT_STARTED)?;
                no_device_registry_claim(log)?;
                ready_verdict(log, cpu == "max")?;
                wake_order(log)
            },
        )?;
    }
    if fs::read(stock)? != original {
        return Err("private IPC wake guest altered stock ISO".into());
    }
    Ok(())
}

fn wake_order(log: &str) -> Result {
    let expected = [
        INIT_STARTED,
        PARK,
        RESUME,
        COMMIT,
        IPC_DELIVERED,
        IPC_READY,
        BLOCKED,
    ];
    let events = log
        .lines()
        .filter(|line| line.starts_with(TRACE) || expected.contains(line));
    if !events.eq(expected) {
        return Err("missing, duplicate or out-of-order native IPC wake evidence".into());
    }
    Ok(())
}

#[test]
fn native_ipc_wake_requires_one_park_commit_and_retry() {
    let log = [
        INIT_STARTED,
        PARK,
        RESUME,
        COMMIT,
        IPC_DELIVERED,
        IPC_READY,
        BLOCKED,
    ]
    .join("\n");
    wake_order(&log).unwrap();
    for bad in [
        log.replace(PARK, ""),
        log.replace(COMMIT, ""),
        log.replace("parked=2", "parked=3"),
        log.replace("bytes=13", "bytes=4"),
        log.replace(PARK, &format!("{PARK}\n{PARK}")),
        log.replace(
            &format!("{COMMIT}\n{IPC_DELIVERED}"),
            &format!("{IPC_DELIVERED}\n{COMMIT}"),
        ),
    ] {
        assert!(wake_order(&bad).is_err());
    }
}
