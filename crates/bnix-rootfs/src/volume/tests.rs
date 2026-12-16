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
