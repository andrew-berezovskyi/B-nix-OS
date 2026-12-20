//! Native sleep acceptance using the ordinary kernel and a private initramfs.

use super::*;

const INVALID: &str = "native-sleep: invalid delays and legacy refused";
const PEER: &str = "native-sleep: peer progressed";
const LONG_RETURN: &str = "native-sleep: 32 ticks returned";
const SHORT_RETURN: &str = "native-sleep: one tick returned";
const REAP: &str = "native-sleep: child reaped status=23";

pub(crate) fn native_sleep() -> Result {
    let ordinary_iso = image(Profile::Normal)?;
    let ordinary_bytes = fs::read(&ordinary_iso)?;
    let ordinary_kernel = fs::read(Profile::Normal.output().join("iso/boot/bnix-kernel"))?;
    let ordinary_archive = fs::read(Profile::Normal.output().join("initramfs.bnix"))?;
    for marker in [
        b"BNIX_BOOT_SLEEP_PARK".as_slice(),
        b"BNIX_BOOT_SLEEP_WAKE",
        b"BNIX_BOOT_SLEEP parked=",
    ] {
        if ordinary_kernel
            .windows(marker.len())
            .any(|window| window == marker)
        {
            return Err("private sleep trace present in the ordinary kernel".into());
        }
    }
    for marker in [INVALID, PEER, LONG_RETURN, SHORT_RETURN, REAP] {
        if ordinary_archive
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
        {
            return Err("private sleep fixture present in the ordinary initramfs".into());
        }
    }
    let profile = Profile::NativeSleep;
    let output = profile.output();
    let iso = image(profile)?;
    if fs::read(&ordinary_iso)? != ordinary_bytes {
        return Err("private sleep fixture altered the ordinary ISO".into());
    }
    for cpu in ["qemu64", "max"] {
        let id = format!("native-sleep-{cpu}");
        let vars = copy_vars(&output, &id)?;
        boot_case(
            qemu(&iso, &vars, 256, 1, true, cpu),
            &output,
            &id,
            &[],
            |log| {
                super::super::native_topology_verdict(log, 1)?;
                ap_timer_verdict(log, 1, true)?;
                frozen_tables_verdict(log, INIT_STARTED)?;
                verdict(log, cpu == "max")
            },
        )?;
    }
    if fs::read(&ordinary_iso)? != ordinary_bytes {
        return Err("native sleep guests altered the ordinary ISO".into());
    }
    Ok(())
}

pub(super) fn unique_line(log: &str, expected: &str) -> Result<usize> {
    let mut matches = log
        .lines()
        .enumerate()
        .filter(|(_, line)| *line == expected);
    let (position, _) = matches.next().ok_or("missing unique sleep evidence")?;
    if matches.next().is_some() {
        return Err("duplicate sleep evidence".into());
    }
    Ok(position)
}

pub(super) fn fields<const N: usize>(line: &str, names: [&str; N]) -> Result<[u64; N]> {
    let mut entries = line.split_ascii_whitespace();
    let mut values = [0; N];
    for (name, value) in names.into_iter().zip(&mut values) {
        *value = entries
            .next()
            .and_then(|entry| entry.split_once('='))
            .filter(|(key, _)| *key == name)
            .and_then(|(_, value)| value.parse().ok())
            .ok_or("invalid native sleep marker field")?;
    }
    if entries.next().is_some() {
        return Err("unexpected native sleep marker field".into());
    }
    Ok(values)
}

fn verdict(log: &str, expect_smap: bool) -> Result {
    heap_owner_verdict(log)?;
    if expect_smap {
        unique_line(log, "BNIX_USER_PROTECTIONS smep=1 smap=1")?;
    }
    let mut parks = Vec::new();
    let mut wakes = Vec::new();
    let mut summaries = Vec::new();
    for (position, line) in log.lines().enumerate() {
        if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP_PARK ") {
            let [pid, at, deadline] = fields(rest, ["pid", "at", "deadline"])?;
            let delay = deadline.checked_sub(at).ok_or("sleep deadline wrapped")?;
            parks.push((position, pid, delay, deadline));
        } else if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP_WAKE ") {
            let [pid, at] = fields(rest, ["pid", "at"])?;
            wakes.push((position, pid, at));
        } else if let Some(rest) = line.strip_prefix("BNIX_BOOT_SLEEP ") {
            let [parked, woke, cancelled, idle_ticks] =
                fields(rest, ["parked", "woke", "cancelled", "idle_ticks"])?;
            summaries.push((position, parked, woke, cancelled, idle_ticks));
        }
    }
    let [init_park, long_park, short_park] = [
        parks.iter().find(|park| park.1 == 1 && park.2 == 8),
        parks.iter().find(|park| park.1 > 1 && park.2 == 32),
        parks.iter().find(|park| park.1 > 1 && park.2 == 1),
    ]
    .map(|park| park.copied());
    let (Some(init_park), Some(long_park), Some(short_park)) = (init_park, long_park, short_park)
    else {
        return Err("expected one init sleep and both child sleep boundaries".into());
    };
    let [
        (init_wake_pos, init_pid, init_wake),
        (long_wake_pos, long_pid, long_wake),
        (short_wake_pos, short_pid, short_wake),
    ] = wakes.as_slice()
    else {
        return Err("expected exactly three genuine sleep wakes".into());
    };
    let [(summary_pos, parked, woke, cancelled, idle_ticks)] = summaries.as_slice() else {
        return Err("missing unique sleep aggregate".into());
    };
    let invalid = unique_line(log, INVALID)?;
    let peer = unique_line(log, PEER)?;
    let long_return = unique_line(log, LONG_RETURN)?;
    let short_return = unique_line(log, SHORT_RETURN)?;
    let reaped = unique_line(log, REAP)?;
    let init_started = unique_line(log, INIT_STARTED)?;
    let lifecycle = unique_line(log, "BNIX_BOOT_LIFECYCLE spawned=1 reaped=1")?;
    let waited = unique_line(log, "BNIX_BOOT_WAIT parked=1")?;
    let init_ready = unique_line(log, "BNIX_INIT_READY abi=1 exit=0 frames=restored")?;
    let boot_ready = unique_line(log, READY)?;
    let mut schedulers = log.lines().enumerate().filter_map(|(position, line)| {
        line.strip_prefix("BNIX_BOOT_SCHEDULER tasks=2 preemptions=")
            .and_then(|rest| rest.strip_suffix(" frames=restored"))
            .and_then(|count| count.parse::<u64>().ok())
            .map(|_| position)
    });
    let scheduler = schedulers
        .next()
        .ok_or("missing sleep process frame recovery")?;
    if parks.len() != 3
        || long_park.1 != short_park.1
        || (*init_pid, *long_pid, *short_pid) != (1, long_park.1, long_park.1)
        || *init_wake < init_park.3
        || *long_wake < long_park.3
        || *short_wake < short_park.3
        || (*parked, *woke, *cancelled) != (3, 3, 0)
        || *idle_ticks == 0
        || schedulers.next().is_some()
        || init_started >= init_park.0
        || init_started >= invalid
        || init_park.0 >= *init_wake_pos
        || log.contains("BNIX_BOOT_CONSOLE ")
        || ![
            invalid,
            long_park.0,
            *init_wake_pos,
            peer,
            *long_wake_pos,
            long_return,
            short_park.0,
            *short_wake_pos,
            short_return,
            reaped,
            *summary_pos,
            lifecycle,
            scheduler,
            init_ready,
            boot_ready,
        ]
        .windows(2)
        .all(|pair| pair[0] < pair[1])
        || waited <= lifecycle
        || waited >= init_ready
    {
        return Err(
            "missing ordered real sleep, peer progress, deadline, idle or retirement evidence"
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_sleep_requires_real_deadlines_progress_and_cleanup() {
        let log = concat!(
            "BNIX_USER_PROTECTIONS smep=1 smap=1\n",
            "init: native userspace started\n",
            "BNIX_BOOT_SLEEP_PARK pid=1 at=40 deadline=48\n",
            "native-sleep: invalid delays and legacy refused\n",
            "BNIX_BOOT_SLEEP_PARK pid=2 at=41 deadline=73\n",
            "BNIX_BOOT_SLEEP_WAKE pid=1 at=48\n",
            "native-sleep: peer progressed\n",
            "BNIX_BOOT_SLEEP_WAKE pid=2 at=73\n",
            "native-sleep: 32 ticks returned\n",
            "BNIX_BOOT_SLEEP_PARK pid=2 at=73 deadline=74\n",
            "BNIX_BOOT_SLEEP_WAKE pid=2 at=74\n",
            "native-sleep: one tick returned\n",
            "native-sleep: child reaped status=23\n",
            "BNIX_BOOT_SLEEP parked=3 woke=3 cancelled=0 idle_ticks=30\n",
            "BNIX_BOOT_HEAP_OWNER requested=8896 reserved=16384 live_before=0 live_held=16384 live_after=0 free_before=262144 free_after=262144 allocations_before=0 allocations_after=0 stable=1\n",
            "BNIX_BOOT_LIFECYCLE spawned=1 reaped=1\n",
            "BNIX_BOOT_WAIT parked=1\n",
            "BNIX_BOOT_SCHEDULER tasks=2 preemptions=0 frames=restored\n",
            "BNIX_INIT_READY abi=1 exit=0 frames=restored\n",
            "BNIX_BOOT_OK\n",
        );
        assert!(verdict(log, true).is_ok());
        for (old, new) in [
            ("at=73\n", "at=72\n"),
            ("pid=2 at=74", "pid=3 at=74"),
            ("deadline=74", "deadline=73"),
            (PEER, "peer missing"),
            ("idle_ticks=30", "idle_ticks=0"),
            ("woke=3", "woke=2"),
            ("cancelled=0", "cancelled=1"),
            ("reaped=1", "reaped=0"),
            ("frames=restored", "frames=lost"),
        ] {
            assert!(verdict(&log.replace(old, new), true).is_err(), "{old}");
        }
        assert!(verdict(&log.replace(PEER, &format!("{PEER}\n{PEER}")), true).is_err());
    }
}
