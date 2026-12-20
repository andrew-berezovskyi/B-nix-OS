use super::*;

const DIRECTORY: RootDirectory = RootDirectory {
    inode: NonZeroU64::MIN,
    uid: 1001,
    gid: 2002,
    mode: 0o710,
};

#[test]
fn round_trip_binds_geometry_location_permissions_and_logical_order() {
    let geometry = Geometry::new(4096, 200).unwrap();
    let mut bytes = [0; 4096];
    let leaves = [Extent { start: 54, end: 70 }, Extent { start: 7, end: 21 }];
    let index = [Extent { start: 75, end: 95 }];
    encode(geometry, 5, DIRECTORY, &leaves, &index, &mut bytes).unwrap();
    let parsed = Root::parse(geometry, 5, &bytes).unwrap();
    assert_eq!(parsed.directory, DIRECTORY);
    assert!(parsed.directory_extents().eq(leaves));
    assert!(parsed.index_extents().eq(index));
    assert_eq!(
        Root::parse(geometry, 6, &bytes).err(),
        Some(Error::Location)
    );
    assert_eq!(
        Root::parse(Geometry::new(4096, 201).unwrap(), 5, &bytes).err(),
        Some(Error::Geometry)
    );
    assert!(parsed.directory.searchable(Credentials {
        uid: 1001,
        gid: 9000
    }));
    assert!(parsed.directory.searchable(Credentials {
        uid: 9000,
        gid: 2002
    }));
    assert!(!parsed.directory.searchable(Credentials { uid: 0, gid: 0 }));
    let directory = RootDirectory {
        mode: 0o010,
        ..DIRECTORY
    };
    assert!(!directory.searchable(Credentials {
        uid: 1001,
        gid: 2002
    }));
}

#[test]
fn leaves_and_inode_index_cannot_overlap_each_other_or_the_root() {
    let geometry = Geometry::new(512, 64).unwrap();
    let mut output = [0x9e; 512];
    let leaves = [Extent { start: 8, end: 12 }];
    assert_eq!(
        encode(
            geometry,
            5,
            DIRECTORY,
            &leaves,
            &[Extent { start: 11, end: 16 }],
            &mut output
        ),
        Err(Error::Extent)
    );
    assert_eq!(
        encode(
            geometry,
            5,
            DIRECTORY,
            &[Extent { start: 5, end: 6 }],
            &[],
            &mut output
        ),
        Err(Error::Extent)
    );
    assert_eq!(
        encode(
            geometry,
            5,
            DIRECTORY,
            &[Extent { start: 1, end: 3 }],
            &[],
            &mut output
        ),
        Err(Error::Extent)
    );
    assert_eq!(
        encode(
            geometry,
            5,
            RootDirectory {
                mode: 0o4710,
                ..DIRECTORY
            },
            &[],
            &[],
            &mut output
        ),
        Err(Error::Mode)
    );
    assert_eq!(output, [0x9e; 512]);
}

#[test]
fn valid_checksums_do_not_authorize_bad_block_pointers() {
    let geometry = Geometry::new(512, 64).unwrap();
    let mut output = [0; 512];
    encode(
        geometry,
        5,
        DIRECTORY,
        &[Extent { start: 8, end: 12 }],
        &[],
        &mut output,
    )
    .unwrap();
    output[HEADER..HEADER + 8].copy_from_slice(&5_u64.to_le_bytes());
    assert_eq!(
        Root::parse(geometry, 5, &output).err(),
        Some(Error::Checksum)
    );
    let end = HEADER + RECORD;
    let checksum = crc32(&output[..end]);
    output[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(Root::parse(geometry, 5, &output).err(), Some(Error::Extent));
}

#[test]
fn relocate_one_index_page_preserves_logical_extent_order_and_capacity() {
    let geometry = Geometry::new(512, 200).unwrap();
    let mut old = [0; 512];
    let mut output = [0x29; 512];
    let leaves = [Extent { start: 81, end: 82 }, Extent { start: 8, end: 10 }];
    let indexes = [Extent { start: 30, end: 33 }, Extent { start: 20, end: 21 }];
    encode(geometry, 5, DIRECTORY, &leaves, &indexes, &mut old).unwrap();
    let root = Root::parse(geometry, 5, &old).unwrap();
    for (page, expected) in [
        (
            30,
            [
                Extent { start: 12, end: 13 },
                Extent { start: 31, end: 33 },
                indexes[1],
                Extent { start: 0, end: 0 },
            ],
        ),
        (
            31,
            [
                Extent { start: 30, end: 31 },
                Extent { start: 12, end: 13 },
                Extent { start: 32, end: 33 },
                indexes[1],
            ],
        ),
        (
            32,
            [
                Extent { start: 30, end: 32 },
                Extent { start: 12, end: 13 },
                indexes[1],
                Extent { start: 0, end: 0 },
            ],
        ),
    ] {
        root.encode_replaced_index_page(geometry, 6, page, 12, &mut output)
            .unwrap();
        let relocated = Root::parse(geometry, 6, &output).unwrap();
        assert_eq!(relocated.directory, DIRECTORY);
        assert!(relocated.directory_extents().eq(leaves));
        assert!(
            relocated
                .index_extents()
                .eq(expected.into_iter().filter(|extent| extent.start != 0))
        );
    }
    output.fill(0x29);
    for (old_page, new_page) in [(29, 12), (31, 20), (31, 8), (31, 6), (31, u64::MAX)] {
        assert_eq!(
            root.encode_replaced_index_page(geometry, 6, old_page, new_page, &mut output),
            Err(Error::Extent)
        );
        assert_eq!(output, [0x29; 512]);
    }

    // All record slots are occupied. Splitting an interior page may require
    // two extra descriptors; refuse before changing the caller's output.
    let leaves = core::array::from_fn::<_, 27, _>(|i| Extent {
        start: 10 + i as u64 * 2,
        end: 11 + i as u64 * 2,
    });
    encode(
        geometry,
        5,
        DIRECTORY,
        &leaves,
        &[Extent {
            start: 100,
            end: 103,
        }],
        &mut old,
    )
    .unwrap();
    let root = Root::parse(geometry, 5, &old).unwrap();
    assert_eq!(
        root.encode_replaced_index_page(geometry, 6, 101, 120, &mut output),
        Err(Error::Full)
    );
    assert_eq!(output, [0x29; 512]);
}

#[test]
fn relocate_two_directory_pages_preserves_logical_and_physical_ownership() {
    let geometry = Geometry::new(512, 200).unwrap();
    let mut original = [0; 512];
    let mut output = [0x29; 512];
    let leaves = [Extent { start: 10, end: 15 }, Extent { start: 8, end: 10 }];
    let index = [Extent { start: 75, end: 80 }];
    encode(geometry, 5, DIRECTORY, &leaves, &index, &mut original).unwrap();
    let root = Root::parse(geometry, 5, &original).unwrap();
    root.encode_replaced_directory_pages(
        geometry,
        6,
        PageReplacement {
            old_page: 13,
            new_page: 80,
        },
        Some(PageReplacement {
            old_page: 11,
            new_page: 81,
        }),
        &mut output,
    )
    .unwrap();
    let relocated = Root::parse(geometry, 6, &output).unwrap();
    assert!(relocated.directory_extents().eq([
        Extent { start: 10, end: 11 },
        Extent { start: 81, end: 82 },
        Extent { start: 12, end: 13 },
        Extent { start: 80, end: 81 },
        Extent { start: 14, end: 15 },
        leaves[1],
    ]));
    assert!(relocated.index_extents().eq(index));
    output.fill(0x29);
    for second in [
        PageReplacement {
            old_page: 13,
            new_page: 81,
        },
        PageReplacement {
            old_page: 11,
            new_page: 80,
        },
        PageReplacement {
            old_page: 11,
            new_page: 75,
        },
        PageReplacement {
            old_page: 50,
            new_page: 81,
        },
    ] {
        assert_eq!(
            root.encode_replaced_directory_pages(
                geometry,
                6,
                PageReplacement {
                    old_page: 13,
                    new_page: 80
                },
                Some(second),
                &mut output
            ),
            Err(Error::Extent)
        );
        assert_eq!(output, [0x29; 512]);
    }
    let mut leaves = core::array::from_fn::<_, 27, _>(|i| Extent {
        start: 10 + i as u64 * 2,
        end: 11 + i as u64 * 2,
    });
    leaves[0] = Extent { start: 90, end: 93 };
    encode(
        geometry,
        5,
        DIRECTORY,
        &leaves,
        &[Extent {
            start: 100,
            end: 101,
        }],
        &mut original,
    )
    .unwrap();
    let root = Root::parse(geometry, 5, &original).unwrap();
    assert_eq!(
        root.encode_replaced_directory_pages(
            geometry,
            6,
            PageReplacement {
                old_page: 91,
                new_page: 120
            },
            None,
            &mut output
        ),
        Err(Error::Full)
    );
    assert_eq!(output, [0x29; 512]);
}
