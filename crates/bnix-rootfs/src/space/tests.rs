use super::*;

fn blocks(count: u64) -> NonZeroU64 {
    NonZeroU64::new(count).unwrap()
}

#[test]
fn preserves_shared_snapshot_ranges_and_open_pins() {
    let geometry = Geometry::new(512, 20).unwrap();
    let current = [Extent { start: 2, end: 5 }, Extent { start: 14, end: 18 }];
    let previous = [Extent { start: 4, end: 9 }];
    let pinned = [Extent { start: 9, end: 10 }];
    assert_eq!(
        find_free(geometry, blocks(3), &current, &previous, &pinned),
        Ok(Extent { start: 10, end: 13 })
    );
    assert_eq!(
        find_free(geometry, blocks(3), &current, &previous, &[]),
        Ok(Extent { start: 9, end: 12 })
    );
    assert_eq!(
        find_free(geometry, blocks(5), &current, &previous, &[]),
        Ok(Extent { start: 9, end: 14 })
    );
}

#[test]
fn fails_closed_on_invalid_or_unordered_extent_lists() {
    let geometry = Geometry::new(512, 20).unwrap();
    for extent in [
        Extent { start: 1, end: 3 },
        Extent { start: 3, end: 3 },
        Extent { start: 9, end: 21 },
    ] {
        assert_eq!(
            find_free(geometry, blocks(1), &[], &[], &[extent]),
            Err(Error::InvalidExtent)
        );
    }
    let invalid = [Extent { start: 4, end: 7 }, Extent { start: 6, end: 9 }];
    assert_eq!(
        find_free(geometry, blocks(1), &invalid, &[], &[]),
        Err(Error::UnorderedExtents)
    );
}

#[test]
fn exact_fit_and_exhaustion_use_checked_volume_bounds() {
    const LARGE_FILE_BLOCKS: u64 = 32 * 1024 * 1024 / 512;
    let geometry = Geometry::new(512, LARGE_FILE_BLOCKS + 16).unwrap();
    let protected = [Extent { start: 2, end: 12 }];
    let pinned = [Extent { start: 12, end: 16 }];
    assert_eq!(
        find_free(
            geometry,
            blocks(LARGE_FILE_BLOCKS),
            &protected,
            &[],
            &pinned
        ),
        Ok(Extent {
            start: 16,
            end: geometry.block_count()
        })
    );
    assert_eq!(
        find_free(
            geometry,
            blocks(LARGE_FILE_BLOCKS + 1),
            &protected,
            &[],
            &pinned
        ),
        Err(Error::NoSpace)
    );
    assert_eq!(
        find_free(geometry, blocks(u64::MAX), &[], &[], &[]),
        Err(Error::NoSpace)
    );
}
