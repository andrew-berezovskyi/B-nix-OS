//! Private ordinary init-retirement negative test with real deadline ownership.

use super::{native_sleep::fields, native_sleep::unique_line, *};

const INVALID: &str = "native-sleep: invalid delays and legacy refused";
const RETIRE: &str = "native-sleep-cancel: init retiring without reap";
const TERMINAL: &str = "BNIX_BOOT_SLEEP_INIT_TERMINAL ";
const OWNER_PREFIX: &str = "BNIX_BOOT_SLEEP_CANCEL_OWNER";
const OWNER: &str =
    "BNIX_BOOT_SLEEP_CANCEL_OWNER spawned=1 reaped=0 owners_drained=1 roots_live=0 deadlines=0";
const EXPECTED_ERROR: &str =
    r#"native init: Memory(Control("boot init exited before reaping every child"))"#;

pub(crate) fn native_sleep_cancel() -> Result {
    let stock = image(Profile::Normal)?;
    let stock_bytes = fs::read(&stock)?;
    let stock_kernel = fs::read(Profile::Normal.output().join("iso/boot/bnix-kernel"))?;
    let stock_archive = fs::read(Profile::Normal.output().join("initramfs.bnix"))?;
    for marker in [
        TERMINAL.trim_end(),
        OWNER_PREFIX,
        "BNIX_BOOT_SLEEP_CANCEL_RESOURCES",
    ] {
        if stock_kernel
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
        {
            return Err("private cancellation trace present in stock kernel".into());
        }
    }
    if stock_archive
        .windows(RETIRE.len())
        .any(|window| window == RETIRE.as_bytes())
    {
        return Err("private cancellation fixture present in stock archive".into());
    }
    let profile = Profile::NativeSleepCancel;
    let iso = image(profile)?;
    let output = profile.output();
    for cpu in ["qemu64", "max"] {
        let id = format!("native-sleep-cancel-{cpu}");
        let vars = copy_vars(&output, &id)?;
        let mut command = qemu(&iso, &vars, 256, 1, true, cpu);
        let serial_path = output.join(format!("{id}.serial.log"));
        let mut guest = command
            .args(["-serial", "stdio"])
            .stdin(Stdio::null())
            .stdout(File::create(&serial_path)?)
            .stderr(File::create(output.join(format!("{id}.qemu.log")))?)
            .spawn()?;
        let started = Instant::now();
        let result = (|| {
            loop {
                if let Some(status) = guest.try_wait()? {
                    return Err(format!(
                        "ordinary cancellation guest exited unexpectedly ({status})"
                    )
                    .into());
                }
                let bytes = fs::read(&serial_path)?;
                let log = String::from_utf8_lossy(&bytes);
                if log.contains("BNIX_EXCEPTION ") || log.lines().any(|line| line == READY) {
                    return Err("unexpected successful boot or hardware exception".into());
                }
                if log.split_inclusive('\n').any(|line| {
                    line.ends_with('\n') && line.trim_end_matches(['\r', '\n']) == EXPECTED_ERROR
                }) {
                    return Ok(());
                }
                if started.elapsed() >= TIMEOUT {
                    return Err("missing expected ordinary init retirement failure".into());
                }
                thread::sleep(Duration::from_millis(50));
            }
        })();
        let _ = guest.kill();
        guest.wait()?;
        let result = result.and_then(|()| {
            let log = fs::read_to_string(&serial_path)?;
            super::super::native_topology_verdict(&log, 1)?;
            ap_timer_verdict(&log, 1, true)?;
            frozen_tables_verdict(&log, INIT_STARTED)?;
            verdict(&log, cpu == "max")
        });
        let report = format!(
            "{} {id} host stopped expected negative guest {:.2?}\n",
            if result.is_ok() { "PASS" } else { "FAIL" },
            started.elapsed()
        );
        fs::write(output.join(format!("{id}.result.txt")), &report)?;
        print!("{report}");
        result.map_err(|error: Box<dyn std::error::Error>| {
            format!("{id}: {error}; see {}", serial_path.display())
        })?;
    }
    if fs::read(&stock)? != stock_bytes {
        return Err("private cancellation guest altered stock ISO".into());
    }
    Ok(())
}

fn verdict(log: &str, expect_smap: bool) -> Result {
    if expect_smap {
        unique_line(log, "BNIX_USER_PROTECTIONS smep=1 smap=1")?;
    }
    let mut parks = Vec::new();
    let mut wakes = Vec::new();
    let mut summaries = Vec::new();
    let mut resources = Vec::new();
    let mut panics = Vec::new();
    let mut terminals = Vec::new();
    for (position, line) in log.lines().enumerate() {
        if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP_PARK ") {
            let [pid, at, deadline] = fields(rest, ["pid", "at", "deadline"])?;
            parks.push((
                position,
                pid,
                deadline.checked_sub(at).ok_or("wrapped deadline")?,
                deadline,
            ));
        } else if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP_WAKE ") {
            let [pid, at] = fields(rest, ["pid", "at"])?;
            wakes.push((position, pid, at));
        } else if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP ") {
            let [parked, woke, cancelled, idle] =
                fields(rest, ["parked", "woke", "cancelled", "idle_ticks"])?;
            summaries.push((position, parked, woke, cancelled, idle));
        } else if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP_CANCEL_RESOURCES ") {
            let [
                frames_before,
                frames_after,
                live_before,
                live_after,
                allocations_before,
                allocations_after,
            ] = fields(
                rest,
                [
                    "frames_before",
                    "frames_after",
                    "live_before",
                    "live_after",
                    "allocations_before",
                    "allocations_after",
                ],
            )?;
            resources.push((
                position,
                frames_before,
                frames_after,
                live_before,
                live_after,
                allocations_before,
                allocations_after,
            ));
        } else if let Some(rest) = line.strip_prefix(TERMINAL) {
            let [status, root_retired, credentials_revoked, at] = fields(
                rest,
                ["status", "root_retired", "credentials_revoked", "at"],
            )?;
            terminals.push((position, status, root_retired, credentials_revoked, at));
        } else if line.starts_with("BNIX_PANIC ") {
            panics.push(position);
        }
    }
    let (
        Some((parent_pos, parent_pid, parent_delay, parent_deadline)),
        Some((child_pos, child_pid, child_delay, child_deadline)),
    ) = (
        parks.iter().find(|park| park.1 == 1),
        parks.iter().find(|park| park.1 > 1),
    )
    else {
        return Err("expected parent and child actual deadline memberships".into());
    };
    let [(wake_pos, wake_pid, at)] = wakes.as_slice() else {
        return Err("canceled child must never receive a scheduler wake".into());
    };
    let [(summary_pos, parked, woke, cancelled, idle)] = summaries.as_slice() else {
        return Err("missing exact cancellation conservation".into());
    };
    let [
        (
            resources_pos,
            frames_before,
            frames_after,
            live_before,
            live_after,
            alloc_before,
            alloc_after,
        ),
    ] = resources.as_slice()
    else {
        return Err("missing exact error-path resource conservation".into());
    };
    let [panic_pos] = panics.as_slice() else {
        return Err("expected a single ordinary init retirement panic".into());
    };
    let init = unique_line(log, INIT_STARTED)?;
    let invalid = unique_line(log, INVALID)?;
    let retire = unique_line(log, RETIRE)?;
    let [(terminal, status, root_retired, credentials_revoked, terminal_at)] = terminals.as_slice()
    else {
        return Err("missing unique initial process terminal evidence".into());
    };
    if log.matches(OWNER_PREFIX).count() != 1 {
        return Err("expected exactly one sleep cancellation owner report".into());
    }
    let owner = unique_line(log, OWNER)?;
    let error = unique_line(log, EXPECTED_ERROR)?;
    if parks.len() != 2
        || (*parent_pid, *parent_delay, *child_delay) != (1, 8, 32)
        || *child_pid <= 1
        || *wake_pid != *parent_pid
        || *at < *parent_deadline
        || *at >= *child_deadline
        || (*status, *root_retired, *credentials_revoked) != (0, 1, 1)
        || *terminal_at < *at
        || *terminal_at >= *child_deadline
        || init >= *parent_pos
        || *parent_pos >= *wake_pos
        || (*parked, *woke, *cancelled) != (2, 1, 1)
        || *idle == 0
        || *frames_before == 0
        || frames_before != frames_after
        || (*live_before, *live_after, *alloc_before, *alloc_after) != (0, 0, 0, 0)
        || ![
            init,
            invalid,
            *child_pos,
            *wake_pos,
            retire,
            *terminal,
            owner,
            *summary_pos,
            *resources_pos,
            *panic_pos,
            error,
        ]
        .windows(2)
        .all(|pair| pair[0] < pair[1])
        || [
            "BNIX_BOOT_OK",
            "BNIX_INIT_READY",
            "BNIX_EXCEPTION ",
            "BNIX_BOOT_LIFECYCLE",
            "native-sleep: 32 ticks returned",
            "native-sleep: one tick returned",
            "native-sleep: child reaped",
        ]
        .iter()
        .any(|forbidden| log.contains(forbidden))
    {
        return Err(
            "ordinary cancellation order, generation, resource or failure evidence differs".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_requires_real_retirement_without_child_wake_or_success() {
        let log = concat!(
            "BNIX_USER_PROTECTIONS smep=1 smap=1\n",
            "init: native userspace started\n",
            "BNIX_BOOT_SLEEP_PARK pid=1 at=40 deadline=48\n",
            "native-sleep: invalid delays and legacy refused\n",
            "BNIX_BOOT_SLEEP_PARK pid=2 at=41 deadline=73\n",
            "BNIX_BOOT_SLEEP_WAKE pid=1 at=48\n",
            "native-sleep-cancel: init retiring without reap\n",
            "BNIX_BOOT_SLEEP_INIT_TERMINAL status=0 root_retired=1 credentials_revoked=1 at=49\n",
            "BNIX_BOOT_SLEEP_CANCEL_OWNER spawned=1 reaped=0 owners_drained=1 roots_live=0 deadlines=0\n",
            "BNIX_BOOT_SLEEP parked=2 woke=1 cancelled=1 idle_ticks=7\n",
            "BNIX_BOOT_SLEEP_CANCEL_RESOURCES frames_before=52000 frames_after=52000 live_before=0 live_after=0 allocations_before=0 allocations_after=0\n",
            "BNIX_PANIC panicked at kernel/src/main.rs:1:1:\n",
            "native init: Memory(Control(\"boot init exited before reaping every child\"))\n",
        );
        assert!(verdict(log, true).is_ok());
        let conflict = OWNER.replace("owners_drained=1", "owners_drained=0");
        assert!(verdict(&format!("{log}{conflict}\n"), true).is_err());
        assert!(verdict(&log.replace(OWNER, &format!("{conflict}\n{OWNER}")), true).is_err());
        for (old, new) in [
            ("at=48\n", "at=47\n"),
            ("cancelled=1", "cancelled=0"),
            ("frames_after=52000", "frames_after=51999"),
            ("roots_live=0", "roots_live=1"),
            ("reaped=0", "reaped=1"),
            ("credentials_revoked=1", "credentials_revoked=0"),
            (EXPECTED_ERROR, "unrelated panic"),
        ] {
            assert!(verdict(&log.replace(old, new), true).is_err(), "{old}");
        }
        assert!(verdict(&format!("{log}BNIX_BOOT_SLEEP_WAKE pid=2 at=73\n"), true).is_err());
        assert!(verdict(&format!("{log}BNIX_BOOT_OK\n"), true).is_err());
    }
}
