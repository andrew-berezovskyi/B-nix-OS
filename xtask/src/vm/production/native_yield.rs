//! Ordinary private cooperative yield acceptance with actual dispatch evidence.

use super::{native_sleep::unique_line, *};

const ALONE: &str = "native-yield: init alone returned";
const PEER: &str = "native-yield: init with peer returned";
const ENTER: &str = "native-yield: child entered";
const RETURNED: &str = "native-yield: child returned";
const REAP: &str = "native-yield: child reaped status=23";
const YIELD: &str = "BNIX_BOOT_YIELD pid=";
const DISPATCH: &str = "BNIX_BOOT_YIELD_DISPATCH pid=";

pub(crate) fn native_yield() -> Result {
    let stock = image(Profile::Normal)?;
    let stock_bytes = fs::read(&stock)?;
    let kernel = fs::read(Profile::Normal.output().join("iso/boot/bnix-kernel"))?;
    let archive = fs::read(Profile::Normal.output().join("initramfs.bnix"))?;
    for marker in [YIELD, DISPATCH] {
        if kernel
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
        {
            return Err("private yield trace present in stock kernel".into());
        }
    }
    for marker in [ALONE, PEER, ENTER, RETURNED, REAP, "yield-child"] {
        if archive
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
        {
            return Err("private yield fixture present in stock archive".into());
        }
    }
    let profile = Profile::NativeYield;
    let iso = image(profile)?;
    let output = profile.output();
    for cpu in ["qemu64", "max"] {
        let id = format!("native-yield-{cpu}");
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
    if fs::read(&stock)? != stock_bytes {
        return Err("private yield guest altered stock ISO".into());
    }
    Ok(())
}

fn verdict(log: &str, expect_smap: bool) -> Result {
    heap_owner_verdict(log)?;
    if expect_smap {
        unique_line(log, "BNIX_USER_PROTECTIONS smep=1 smap=1")?;
    }
    let mut pending = None;
    let mut yields = Vec::new();
    for (position, line) in log.lines().enumerate() {
        if let Some(pid) = line.strip_prefix(DISPATCH) {
            let pid = pid.parse::<u64>()?;
            if pid == 0 {
                return Err("invalid dispatched pid".into());
            }
            let Some((yield_pos, from)) = pending.take() else {
                return Err("dispatch trace has no preceding yield".into());
            };
            yields.push((yield_pos, from, position, pid));
        } else if let Some(pid) = line.strip_prefix(YIELD) {
            let pid = pid.parse::<u64>()?;
            if pending.is_some() || pid == 0 {
                return Err("invalid or unmatched yield trace".into());
            }
            pending = Some((position, pid));
        }
    }
    if pending.is_some() || yields.len() != 3 {
        return Err("expected exactly three yields and matched next dispatches".into());
    }
    let parents: Vec<_> = yields
        .iter()
        .filter(|yielded| yielded.1 == 1)
        .copied()
        .collect();
    let [alone_yield, parent_yield] = parents.as_slice() else {
        return Err("expected two initial supervisor yields".into());
    };
    let child_yield = yields
        .iter()
        .find(|yielded| yielded.1 > 1)
        .ok_or("missing child yield")?;
    let alone = unique_line(log, ALONE)?;
    let peer = unique_line(log, PEER)?;
    let entered = unique_line(log, ENTER)?;
    let returned = unique_line(log, RETURNED)?;
    let reaped = unique_line(log, REAP)?;
    let init = unique_line(log, INIT_STARTED)?;
    let lifecycle = unique_line(log, "BNIX_BOOT_LIFECYCLE spawned=1 reaped=1")?;
    let init_ready = unique_line(log, "BNIX_INIT_READY abi=1 exit=0 frames=restored")?;
    let boot = unique_line(log, READY)?;
    let mut schedulers = log.lines().enumerate().filter_map(|(position, line)| {
        line.strip_prefix("BNIX_BOOT_SCHEDULER tasks=2 preemptions=")
            .and_then(|rest| rest.strip_suffix(" frames=restored"))
            .and_then(|count| count.parse::<u64>().ok())
            .map(|_| position)
    });
    let scheduler = schedulers
        .next()
        .ok_or("missing scheduler frame recovery")?;
    let child = child_yield.1;
    if yields[0] != *alone_yield
        || alone_yield.3 != 1
        || ![
            init,
            alone_yield.0,
            alone_yield.2,
            alone,
            parent_yield.0,
            parent_yield.2,
            peer,
            reaped,
            lifecycle,
            scheduler,
            init_ready,
            boot,
        ]
        .windows(2)
        .all(|pair| pair[0] < pair[1])
        || ![
            alone,
            entered,
            child_yield.0,
            child_yield.2,
            returned,
            reaped,
        ]
        .windows(2)
        .all(|pair| pair[0] < pair[1])
        || yields
            .iter()
            .any(|yielded| ![1, child].contains(&yielded.3))
        || !yields[1..].iter().any(|yielded| yielded.1 != yielded.3)
        || schedulers.next().is_some()
        || log.contains("BNIX_BOOT_CONSOLE ")
        || log.contains("BNIX_BOOT_SLEEP ")
    {
        return Err("yield FIFO handoff, return or retirement evidence differs".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yield_requires_actual_next_dispatch_and_peer_progress() {
        let log = concat!(
            "BNIX_USER_PROTECTIONS smep=1 smap=1\n",
            "init: native userspace started\n",
            "BNIX_BOOT_YIELD pid=1\n",
            "BNIX_BOOT_YIELD_DISPATCH pid=1\n",
            "native-yield: init alone returned\n",
            "BNIX_BOOT_YIELD pid=1\n",
            "BNIX_BOOT_YIELD_DISPATCH pid=2\n",
            "native-yield: child entered\n",
            "BNIX_BOOT_YIELD pid=2\n",
            "BNIX_BOOT_YIELD_DISPATCH pid=1\n",
            "native-yield: init with peer returned\n",
            "native-yield: child returned\n",
            "native-yield: child reaped status=23\n",
            "BNIX_BOOT_HEAP_OWNER requested=8832 reserved=16384 live_before=0 live_held=16384 live_after=0 free_before=262144 free_after=262144 allocations_before=0 allocations_after=0 stable=1\n",
            "BNIX_BOOT_LIFECYCLE spawned=1 reaped=1\n",
            "BNIX_BOOT_SCHEDULER tasks=2 preemptions=0 frames=restored\n",
            "BNIX_INIT_READY abi=1 exit=0 frames=restored\n",
            "BNIX_BOOT_OK\n",
        );
        assert!(verdict(log, true).is_ok());
        let no_handoff = log
            .replace(
                "BNIX_BOOT_YIELD pid=1\nBNIX_BOOT_YIELD_DISPATCH pid=2",
                "BNIX_BOOT_YIELD pid=1\nBNIX_BOOT_YIELD_DISPATCH pid=1",
            )
            .replace(
                "BNIX_BOOT_YIELD pid=2\nBNIX_BOOT_YIELD_DISPATCH pid=1",
                "BNIX_BOOT_YIELD pid=2\nBNIX_BOOT_YIELD_DISPATCH pid=2",
            );
        assert!(verdict(&no_handoff, true).is_err());
        for (old, new) in [
            (
                "BNIX_BOOT_YIELD_DISPATCH pid=2\nnative-yield: child entered",
                "BNIX_BOOT_YIELD_DISPATCH pid=3\nnative-yield: child entered",
            ),
            ("BNIX_BOOT_YIELD pid=2", "BNIX_BOOT_YIELD pid=1"),
            (RETURNED, "child did not return"),
            ("reaped=1", "reaped=0"),
            ("frames=restored", "frames=lost"),
        ] {
            assert!(verdict(&log.replace(old, new), true).is_err(), "{old}");
        }
    }
}
