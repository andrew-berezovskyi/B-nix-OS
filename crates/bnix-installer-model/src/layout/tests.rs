use super::*;

fn nonzero(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

fn target(sectors: u64) -> Fixture {
    Fixture::new(4, 1, sectors * FIXTURE_SECTOR_BYTES).unwrap()
}

fn request() -> Request {
    Request {
        esp_bytes: nonzero(513),
        root_bytes: nonzero(1025),
        alignment_lbas: nonzero(8),
        primary_reserved_lbas: 34,
        backup_reserved_lbas: 33,
    }
}

#[test]
fn rounds_sizes_aligns_starts_and_accepts_exact_end_of_usable_space() {
    let fixture = target(84);
    let layout = request().plan(fixture).unwrap();
    assert_eq!(
        layout,
        Layout {
            fixture,
            usable: 34..51,
            esp: 40..42,
            root: 48..51,
        }
    );
    assert_eq!(
        request().plan(target(83)),
        Err(Error::InsufficientCapacity {
            needed_end_lba: 51,
            usable_end_lba: 50,
        })
    );
}

#[test]
fn reserves_caller_supplied_metadata_on_both_sides() {
    let custom = Request {
        primary_reserved_lbas: 35,
        backup_reserved_lbas: 40,
        alignment_lbas: nonzero(3),
        ..request()
    };
    let fixture = target(85);
    assert_eq!(
        custom.plan(fixture).unwrap(),
        Layout {
            fixture,
            usable: 35..45,
            esp: 36..38,
            root: 39..42,
        }
    );
    for undersized in [
        Request {
            primary_reserved_lbas: 33,
            ..custom
        },
        Request {
            backup_reserved_lbas: 32,
            ..custom
        },
    ] {
        assert_eq!(undersized.plan(fixture), Err(Error::MetadataReservation));
    }
}

#[test]
fn rejects_tiny_and_overlapping_geometry() {
    for sectors in [1, 33, 66, 67] {
        assert_eq!(request().plan(target(sectors)), Err(Error::NoUsableSectors));
    }
    let oversized_reservation = Request {
        primary_reserved_lbas: u64::MAX,
        ..request()
    };
    assert_eq!(
        oversized_reservation.plan(target(84)),
        Err(Error::NoUsableSectors)
    );
    assert_eq!(
        request().plan(target(68)),
        Err(Error::InsufficientCapacity {
            needed_end_lba: 51,
            usable_end_lba: 35,
        })
    );
}

#[test]
fn checked_alignment_and_rounding_do_not_wrap() {
    for alignment in [u64::MAX, 1_u64 << 63] {
        let overflow = Request {
            alignment_lbas: nonzero(alignment),
            ..request()
        };
        assert_eq!(overflow.plan(target(84)), Err(Error::Overflow));
    }
    let max_fixture = target(u64::MAX / FIXTURE_SECTOR_BYTES);
    let huge_root = Request {
        root_bytes: nonzero(u64::MAX),
        ..request()
    };
    assert_eq!(
        huge_root.plan(max_fixture),
        Err(Error::InsufficientCapacity {
            needed_end_lba: 48 + u64::MAX.div_ceil(512),
            usable_end_lba: u64::MAX / 512 - 33,
        })
    );
}
