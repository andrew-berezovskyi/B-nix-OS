//! Ordinary writable tag 0x40 and 0x42 mount and range-planning evidence.

use super::native_large_fixed_range::{GUARD, RW_MARKER, RW_RESULT, guard_delta};
use super::{DEVICE_RELEASE, INIT_STARTED, LOGICAL_RELEASE, MISSING, RW_OWNER_PREFIX, Result};
use super::{NESTED_FIXED_RANGE_MUTATION, NESTED_FIXED_RANGE_PUBLISHED};

const LOAN: &str = "BNIX_STORAGE_PLANNER_LOAN";
const SHAPE: &str = " nodes=29 jobs=29 current_claims=845 previous_claims=845 node_capacity=29 job_capacity=29 current_capacity=845 previous_capacity=845 same_storage=1 restored=1 poisoned=0 ";

/// Select by the runner's expected outcome, never by guest-provided text.
pub(super) fn verdict(log: &str, expected: &str) -> Result {
    match expected {
        NESTED_FIXED_RANGE_PUBLISHED => check(log, NESTED_FIXED_RANGE_MUTATION.success, 1024),
        RW_RESULT => check(log, RW_MARKER, 65536),
        _ if log.contains(LOAN) => {
            Err("unexpected planner loan outside writable fixed-range service".into())
        }
        _ => Ok(()),
    }
}

fn balanced(line: &str) -> Option<(u64, u64)> {
    let counters = line.strip_prefix(LOAN)?.strip_prefix(SHAPE)?;
    let mut fields = counters.split(' ');
    let mut read = |key: &str| fields.next()?.strip_prefix(key)?.parse::<u64>().ok();
    let before = read("live_before=")?;
    let after = read("live_after=")?;
    let count = read("allocations_before=")?;
    let remaining = read("allocations_after=")?;
    (before == after && count == remaining && fields.next().is_none()).then_some((before, count))
}

fn check(log: &str, success: &str, bytes: i128) -> Result {
    // The mounted backend outlives the one scheduler allocation. Compare
    // both snapshots against its independent lifetime report.
    let lines: Vec<_> = log.lines().collect();
    let mut loans = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains(LOAN));
    let (Some((mount, first)), Some((patch, second)), None) =
        (loans.next(), loans.next(), loans.next())
    else {
        return Err("expected exactly two fixed-range planner loans".into());
    };
    let heap = super::heap_owner_verdict(log)?;
    let count = heap
        .allocations_before
        .checked_add(1)
        .ok_or("scheduler allocation count overflow")?;
    if balanced(first) != Some((heap.before, heap.allocations_before))
        || balanced(second) != Some((heap.held, count))
    {
        return Err("planner loan shape, restoration or scheduler heap accounting differs".into());
    }
    let mut guards = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.starts_with(GUARD));
    let (Some((start, allocate)), Some((end, retire)), None) =
        (guards.next(), guards.next(), guards.next())
    else {
        return Err("expected exact fixed-range guard pair".into());
    };
    if guard_delta(allocate, "allocate") != Some((bytes, 4))
        || guard_delta(retire, "retire") != Some((-bytes, -4))
    {
        return Err("fixed-range guard accounting differs".into());
    }
    let position = |marker: &str| lines.iter().position(|&line| line == marker);
    let [
        Some(init),
        Some(command),
        Some(done),
        Some(heap_release),
        Some(release),
        Some(owner),
        Some(device),
    ] = [
        position(INIT_STARTED),
        position(MISSING),
        position(success),
        lines
            .iter()
            .position(|line| line.starts_with("BNIX_BOOT_HEAP_OWNER ")),
        lines
            .iter()
            .position(|line| line.starts_with(LOGICAL_RELEASE)),
        lines
            .iter()
            .position(|line| line.starts_with(RW_OWNER_PREFIX)),
        position(DEVICE_RELEASE),
    ]
    else {
        return Err("incomplete fixed-range planner lifecycle".into());
    };
    if !(start < mount
        && mount < init
        && init < command
        && command < patch
        && patch < done
        && done < heap_release
        && heap_release < release
        && release < owner
        && owner < end
        && end < device)
    {
        return Err("fixed-range planner loans outside mount and write phases".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{NESTED_FIXED_RANGE_REFUSED, NESTED_FIXED_RANGE_REOPENED, NESTED_PUBLISHED};
    use super::*;

    fn sample(success: &str, bytes: u64) -> String {
        let loan = format!(
            "{LOAN}{SHAPE}live_before=119808 live_after=119808 allocations_before=20 allocations_after=20"
        );
        let held = 1000 + bytes;
        format!(
            "{GUARD}phase=allocate live_before=1000 live_after={held} allocations_before=4 allocations_after=8\n\
             {loan}\n{INIT_STARTED}\n{MISSING}\n\
             {LOAN}{SHAPE}live_before=136192 live_after=136192 allocations_before=21 allocations_after=21\n{success}\n\
             BNIX_BOOT_HEAP_OWNER requested=10416 reserved=16384 live_before=119808 live_held=136192 live_after=119808 free_before=142336 free_after=142336 allocations_before=20 allocations_after=20 stable=1\n\
             BNIX_BOOT_LIFECYCLE spawned=1 reaped=1\n{LOGICAL_RELEASE} generation=13\n\
             {RW_OWNER_PREFIX}owners=1 retired=1\n\
             {GUARD}phase=retire live_before={held} live_after=1000 allocations_before=8 allocations_after=4\n\
             {DEVICE_RELEASE}\n"
        )
    }

    #[test]
    fn planner_loans_distinguish_profiles_and_reject_unsolicited_evidence() {
        for (marker, bytes, outcome) in [
            (
                NESTED_FIXED_RANGE_MUTATION.success,
                1024,
                NESTED_FIXED_RANGE_PUBLISHED,
            ),
            (RW_MARKER, 65536, RW_RESULT),
        ] {
            let log = sample(marker, bytes);
            verdict(&log, outcome).unwrap();
            assert!(verdict(&sample(marker, 4096), outcome).is_err());
            assert!(verdict("", outcome).is_err());
            for other in [
                "",
                NESTED_FIXED_RANGE_REFUSED,
                NESTED_FIXED_RANGE_REOPENED,
                NESTED_PUBLISHED,
            ] {
                verdict("no planner telemetry", other).unwrap();
                assert!(verdict(&log, other).is_err());
                assert!(verdict(LOAN, other).is_err());
            }
        }
    }

    #[test]
    fn planner_loans_require_exact_restored_storage_and_balanced_counters() {
        let log = sample(RW_MARKER, 65536);
        for (key, bad) in [
            ("nodes=29", "nodes=28"),
            ("jobs=29", "jobs=30"),
            ("current_claims=845", "current_claims=844"),
            ("previous_claims=845", "previous_claims=0"),
            ("node_capacity=29", "node_capacity=0"),
            ("job_capacity=29", "job_capacity=32"),
            ("current_capacity=845", "current_capacity=0"),
            ("previous_capacity=845", "previous_capacity=846"),
            ("same_storage=1", "same_storage=0"),
            ("restored=1", "restored=0"),
            ("poisoned=0", "poisoned=1"),
            ("live_after=119808", "live_after=119807"),
            ("allocations_after=20", "allocations_after=21"),
            ("allocations_after=20", "allocations_after=20 extra=1"),
            ("live_after=119808", "live_after=18446744073709551616"),
        ] {
            let changed = log.replacen(key, bad, 1);
            assert!(check(&changed, RW_MARKER, 65536).is_err(), "{bad}");
        }
    }

    #[test]
    fn planner_loans_require_mount_then_patch_inside_guard_lifetime() {
        let log = sample(RW_MARKER, 65536);
        let mut lines: Vec<_> = log.lines().collect();
        for (a, b) in [(0, 1), (1, 2), (3, 4), (4, 5), (5, 6), (9, 10), (10, 11)] {
            lines.swap(a, b);
            assert!(check(&lines.join("\n"), RW_MARKER, 65536).is_err());
            lines.swap(a, b);
        }
        for idx in [1, 4] {
            let mut altered = lines.clone();
            altered.remove(idx);
            assert!(check(&altered.join("\n"), RW_MARKER, 65536).is_err());
            altered.insert(idx, lines[idx]);
            altered.push(lines[idx]);
            assert!(check(&altered.join("\n"), RW_MARKER, 65536).is_err());
        }
    }

    #[test]
    fn balanced_loans_must_match_the_scheduler_reservation() {
        let log = sample(RW_MARKER, 65536);
        for changed in [
            log.replacen("119808", "119809", 2),
            log.replacen("136192", "136193", 2),
            log.replace(
                "allocations_before=21 allocations_after=21",
                "allocations_before=20 allocations_after=20",
            ),
            log.replace("reserved=16384", "reserved=262144")
                .replace("136192", "381952"),
        ] {
            assert!(check(&changed, RW_MARKER, 65536).is_err());
        }
    }
}
