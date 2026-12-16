use super::*;

fn metadata(len_bytes: u64) -> Metadata {
    Metadata {
        inode: NonZeroU64::new(0x1_0000_0017).unwrap(),
        len_bytes,
        uid: 1001,
        gid: 2002,
        mode: 0o754,
    }
}

fn geometry() -> Geometry {
    Geometry::new(512, 131_072).unwrap()
}

#[test]
fn thirty_two_mib_in_fragmented_file_order_preserves_exact_wire_and_ownership() {
    let geometry = geometry();
    let extents = [
        Extent {
            start: 70_000,
            end: 102_768,
        },
        Extent {
            start: 2_000,
            end: 34_768,
        },
    ];
    let meta = metadata(32 * 1024 * 1024);
    let mut sector = [0x5a; 512];
    encode(geometry, 500, meta, &extents, &mut sector).unwrap();
    assert_eq!(&sector[..8], b"BNIXFIL0");
    assert_eq!(
        &sector[8..24],
        &[0x17, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0]
    );
    assert_eq!(
        &sector[24..40],
        &[0xe9, 3, 0, 0, 0xd2, 7, 0, 0, 0xec, 1, 2, 0, 0, 2, 0, 0]
    );
    assert_eq!(
        &sector[40..56],
        &[0, 0, 2, 0, 0, 0, 0, 0, 0xf4, 1, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        &sector[56..72],
        &[0x70, 0x11, 1, 0, 0, 0, 0, 0, 0x70, 0x91, 1, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        &sector[72..88],
        &[0xd0, 7, 0, 0, 0, 0, 0, 0, 0xd0, 0x87, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(&sector[88..92], &crc32(&sector[..88]).to_le_bytes());
    assert!(sector[92..].iter().all(|&byte| byte == 0));

    let inode = Inode::parse(geometry, 500, &sector).unwrap();
    assert_eq!(inode.metadata(), meta);
    assert_eq!(inode.extents().len(), 2);
    assert!(inode.extents().eq(extents));
}

#[test]
fn empty_and_partial_final_blocks_require_exact_coverage() {
    let geometry = geometry();
    let mut sector = [0; 512];
    let empty = Metadata {
        uid: 0,
        gid: u32::MAX,
        mode: 0,
        ..metadata(0)
    };
    encode(geometry, 2, empty, &[], &mut sector).unwrap();
    let inode = Inode::parse(geometry, 2, &sector).unwrap();
    assert_eq!(inode.metadata(), empty);
    assert_eq!(inode.extents().len(), 0);

    for (bytes, end, expected) in [
        (1, 4, Ok(())),
        (512, 4, Ok(())),
        (513, 5, Ok(())),
        (1, 5, Err(Error::Coverage)),
        (513, 4, Err(Error::Coverage)),
        (0, 4, Err(Error::Coverage)),
    ] {
        let extent = [Extent { start: 3, end }];
        let old = sector;
        assert_eq!(
            encode(geometry, 2, metadata(bytes), &extent, &mut sector),
            expected
        );
        if expected.is_ok() {
            assert_eq!(
                Inode::parse(geometry, 2, &sector)
                    .unwrap()
                    .metadata()
                    .len_bytes,
                bytes
            );
        } else {
            assert_eq!(sector, old);
        }
    }
    assert_eq!(
        encode(geometry, 2, metadata(1), &[], &mut sector),
        Err(Error::Coverage)
    );
}

#[test]
fn permits_maximum_byte_length_without_ceiling_or_partition_wrap() {
    let geometry = Geometry::new(512, u64::MAX).unwrap();
    let max_blocks = 1_u64 << 55;
    let extent = [Extent {
        start: u64::MAX - max_blocks,
        end: u64::MAX,
    }];
    let mut sector = [0; 512];
    encode(geometry, 2, metadata(u64::MAX), &extent, &mut sector).unwrap();
    let inode = Inode::parse(geometry, 2, &sector).unwrap();
    assert_eq!(inode.metadata().len_bytes, u64::MAX);
    assert!(inode.extents().eq(extent));

    let too_short = [Extent {
        start: extent[0].start + 1,
        end: u64::MAX,
    }];
    let old = sector;
    assert_eq!(
        encode(geometry, 2, metadata(u64::MAX), &too_short, &mut sector),
        Err(Error::Coverage)
    );
    assert_eq!(sector, old);
}

#[test]
fn encode_rejects_reserved_bounds_bad_modes_and_nonadjacent_overlap_atomically() {
    let geometry = geometry();
    let output = [0x59; 512];
    let mut sector = output;
    for extents in [
        [Extent { start: 1, end: 2 }],
        [Extent { start: 5, end: 5 }],
        [Extent { start: 8, end: 6 }],
        [Extent {
            start: 131_071,
            end: 131_073,
        }],
        [Extent { start: 4, end: 7 }],
    ] {
        assert_eq!(
            encode(geometry, 5, metadata(512), &extents, &mut sector),
            Err(Error::Extent)
        );
        assert_eq!(sector, output);
    }
    for inode_lba in [0, 1, 131_072, u64::MAX] {
        assert_eq!(
            encode(geometry, inode_lba, metadata(0), &[], &mut sector),
            Err(Error::Location)
        );
        assert_eq!(sector, output);
    }
    let overlapping = [
        Extent {
            start: 500,
            end: 502,
        },
        Extent { start: 10, end: 12 },
        Extent {
            start: 501,
            end: 503,
        },
    ];
    assert_eq!(
        encode(geometry, 5, metadata(6 * 512), &overlapping, &mut sector),
        Err(Error::Overlap)
    );
    assert_eq!(sector, output);
    for mode in [0o1000, 0o2000, 0o4000, 0x8000, u16::MAX] {
        let metadata = Metadata {
            mode,
            ..metadata(0)
        };
        assert_eq!(
            encode(geometry, 5, metadata, &[], &mut sector),
            Err(Error::Mode)
        );
        assert_eq!(sector, output);
    }
}

#[test]
fn occupied_bytes_and_wire_count_are_sector_bounded() {
    let geometry = Geometry::new(4096, 3_000).unwrap();
    let mut sector = [0xff; 4096];
    let extents = core::array::from_fn::<_, 252, _>(|index| {
        let start = 2000 - index as u64 * 2;
        Extent {
            start,
            end: start + 1,
        }
    });
    encode(geometry, 2, metadata(252 * 4096), &extents, &mut sector).unwrap();
    let inode = Inode::parse(geometry, 2, &sector).unwrap();
    assert!(inode.extents().eq(extents));
    let excess = [Extent { start: 5, end: 6 }; 253];
    let old = sector;
    assert_eq!(
        encode(geometry, 2, metadata(253 * 4096), &excess, &mut sector),
        Err(Error::TooManyExtents)
    );
    assert_eq!(sector, old);

    let mut wire = sector;
    wire[34..36].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(Inode::parse(geometry, 2, &wire), Err(Error::TooManyExtents));
    assert_eq!(
        Inode::parse(geometry, 2, &wire[..511]),
        Err(Error::SectorSize)
    );
}

#[test]
fn parse_rejects_misbinding_crc_padding_and_rechecks_validly_checksummed_fields() {
    let geometry = geometry();
    let extents = [
        Extent {
            start: 100,
            end: 101,
        },
        Extent { start: 80, end: 81 },
    ];
    let mut original = [0; 512];
    encode(geometry, 4, metadata(1023), &extents, &mut original).unwrap();
    assert_eq!(
        Inode::parse(Geometry::new(512, 131_073).unwrap(), 4, &original),
        Err(Error::Geometry)
    );
    assert_eq!(Inode::parse(geometry, 5, &original), Err(Error::Location));

    let mut broken = original;
    broken[24] ^= 1;
    assert_eq!(Inode::parse(geometry, 4, &broken), Err(Error::Checksum));
    broken = original;
    broken[511] = 1;
    assert_eq!(Inode::parse(geometry, 4, &broken), Err(Error::Header));

    let wire_end = HEADER + 2 * RECORD;
    for (offset, replacement, error) in [
        (8, &0_u64.to_le_bytes()[..], Error::Inode),
        (16, &0_u64.to_le_bytes()[..], Error::Coverage),
        (32, &0o1000_u16.to_le_bytes()[..], Error::Mode),
        (36, &4096_u32.to_le_bytes()[..], Error::Geometry),
        (48, &5_u64.to_le_bytes()[..], Error::Location),
        (HEADER, &1_u64.to_le_bytes()[..], Error::Extent),
        (HEADER + RECORD, &100_u64.to_le_bytes()[..], Error::Extent),
    ] {
        let mut wire = original;
        wire[offset..offset + replacement.len()].copy_from_slice(replacement);
        let checksum = crc32(&wire[..wire_end]);
        wire[wire_end..wire_end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
        assert_eq!(Inode::parse(geometry, 4, &wire), Err(error));
    }
    let mut wire = original;
    wire[HEADER + RECORD..HEADER + 2 * RECORD].copy_from_slice(&original[HEADER..HEADER + RECORD]);
    let checksum = crc32(&wire[..wire_end]);
    wire[wire_end..wire_end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(Inode::parse(geometry, 4, &wire), Err(Error::Overlap));
}
