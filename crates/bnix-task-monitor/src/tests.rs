extern crate std;

use self::std::vec::Vec;
use super::*;

pub(crate) fn pid(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

fn header(timestamp: u64, count: u16) -> Vec<u8> {
    let mut bytes = Vec::from(*b"BNXM\x01\x00\x20\x00");
    bytes.extend(count.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(timestamp.to_le_bytes());
    bytes
}

pub(crate) fn sample(timestamp: u64, values: &[(u32, u64, Option<u64>, Option<u64>)]) -> Vec<u8> {
    let mut bytes = header(timestamp, values.len() as u16);
    for &(pid, generation, runtime, resident) in values {
        bytes.extend(pid.to_le_bytes());
        bytes.push(u8::from(runtime.is_some()) | (u8::from(resident.is_some()) << 1));
        bytes.extend([0; 3]);
        bytes.extend(generation.to_le_bytes());
        bytes.extend(runtime.unwrap_or(0).to_le_bytes());
        bytes.extend(resident.unwrap_or(0).to_le_bytes());
    }
    bytes
}

#[test]
fn decodes_exact_wire_format_and_keeps_zero_distinct_from_unavailable() {
    let bytes = sample(87, &[(1, 4, Some(0), None), (3, 5, None, Some(4096))]);
    let snapshot = Snapshot::decode(&bytes).unwrap();
    assert_eq!(snapshot.timestamp_ns(), 87);
    assert_eq!(snapshot.processes().len(), 2);
    assert_eq!(snapshot.process(pid(1)).unwrap().runtime_ns, Some(0));
    assert_eq!(snapshot.process(pid(1)).unwrap().resident_bytes, None);
    assert_eq!(snapshot.process(pid(3)).unwrap().runtime_ns, None);
    assert_eq!(snapshot.process(pid(3)).unwrap().resident_bytes, Some(4096));
    assert_eq!(snapshot.process(pid(2)), None);
    assert_eq!(
        Snapshot::decode(&header(0, 0)).unwrap().processes().len(),
        0
    );
}

#[test]
fn rejects_bad_header_and_malformed_records_before_iteration() {
    let wire = sample(1, &[(3, 4, Some(8), None)]);
    assert_eq!(Snapshot::decode(&wire[..23]).err(), Some(Error::Length));
    assert_eq!(
        Snapshot::decode(&wire[..wire.len() - 1]).err(),
        Some(Error::Length)
    );
    assert_eq!(Snapshot::decode(&header(0, 257)).err(), Some(Error::Limit));
    for (offset, value, error) in [
        (1, b'A', Error::Magic),
        (4, 2, Error::Version),
        (6, 31, Error::Length),
        (10, 1, Error::Reserved),
        (24, 0, Error::Identity),
        (28, 4, Error::Reserved),
        (29, 1, Error::Reserved),
        (32, 0, Error::Identity),
        (48, 1, Error::AbsentPayload),
    ] {
        let mut bad = wire.clone();
        bad[offset] = value;
        assert_eq!(Snapshot::decode(&bad).err(), Some(error));
    }
    for list in [
        [(2, 1, None, None), (2, 2, None, None)],
        [(3, 2, None, None), (2, 1, None, None)],
    ] {
        assert_eq!(
            Snapshot::decode(&sample(0, &list)).err(),
            Some(Error::PidOrder)
        );
    }
}

#[test]
fn calculates_exact_cpu_deltas_including_multicore_and_wide_values() {
    let old = sample(100, &[(1, 1, Some(10), None), (2, 1, Some(0), None)]);
    let new = sample(101, &[(1, 1, Some(12), None), (2, 1, Some(u64::MAX), None)]);
    let prior = Snapshot::decode(&old).unwrap();
    let current = Snapshot::decode(&new).unwrap();
    assert_eq!(current.cpu_basis_points_since(&prior, pid(1)), Some(20_000));
    assert_eq!(
        current.cpu_basis_points_since(&prior, pid(2)),
        Some(u128::from(u64::MAX) * 10_000)
    );

    let new = sample(103, &[(1, 1, Some(11), None), (2, 1, Some(0), None)]);
    let current = Snapshot::decode(&new).unwrap();
    assert_eq!(current.cpu_basis_points_since(&prior, pid(1)), Some(3333));
    assert_eq!(current.cpu_basis_points_since(&prior, pid(2)), Some(0));
}

#[test]
fn suppresses_cpu_percent_for_incomparable_samples() {
    let old = sample(100, &[(1, 1, Some(20), None)]);
    let prior = Snapshot::decode(&old).unwrap();
    for (timestamp, generation, runtime) in [
        (100, 1, Some(25)),
        (99, 1, Some(25)),
        (102, 2, Some(25)),
        (102, 1, Some(19)),
        (102, 1, None),
    ] {
        let new = sample(timestamp, &[(1, generation, runtime, None)]);
        let current = Snapshot::decode(&new).unwrap();
        assert_eq!(current.cpu_basis_points_since(&prior, pid(1)), None);
    }
    let empty = header(102, 0);
    assert_eq!(
        Snapshot::decode(&empty)
            .unwrap()
            .cpu_basis_points_since(&prior, pid(1)),
        None
    );
}
