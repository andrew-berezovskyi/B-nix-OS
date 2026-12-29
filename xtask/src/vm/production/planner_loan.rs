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

fn balanced(line: &str) -> bool {
    let Some(counters) = line.strip_prefix(LOAN).and_then(|s| s.strip_prefix(SHAPE)) else {
        return false;
    };
    let mut fields = counters.split(' ');
    let mut read = |key: &str| fields.next()?.strip_prefix(key)?.parse::<u64>().ok();
    matches!(
        (read("live_before="), read("live_after="), read("allocations_before="), read("allocations_after=")),
        (Some(a), Some(b), Some(c), Some(d)) if a == b && c == d && fields.next().is_none()
    )
}

fn check(log: &str, success: &str, bytes: i128) -> Result {
    // Use occurrence positions: the two healthy measurements can be identical.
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
    if !balanced(first) || !balanced(second) {
        return Err("planner loan shape, restoration or heap counters differ".into());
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
        Some(release),
        Some(owner),
        Some(device),
    ] = [
        position(INIT_STARTED),
        position(MISSING),
        position(success),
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
        && done < release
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
             {loan}\n{INIT_STARTED}\n{MISSING}\n{loan}\n{success}\n{LOGICAL_RELEASE} generation=13\n\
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
        for (a, b) in [(0, 1), (1, 2), (3, 4), (4, 5), (7, 8), (8, 9)] {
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
}
