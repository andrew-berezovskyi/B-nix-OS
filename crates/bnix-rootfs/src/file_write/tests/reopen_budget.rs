use super::*;

fn check(mut disk: LargeDisk, current: usize, previous: usize, range: bool, required: usize) {
    let original = disk.sectors.clone();
    let mut source = PatternSource::default();
    let scratch = StreamScratch {
        nodes: &mut [Node::default(); 1],
        jobs: &mut [],
        current_claims: &mut [EMPTY; 8][..current],
        previous_claims: &mut [EMPTY; 7][..previous],
        root: &mut [0; BYTES],
        leaf: &mut [0; BYTES],
        index: &mut [0; BYTES],
        inode: &mut [0; BYTES],
        new_index: &mut [0; BYTES],
        transfer: &mut [0; BYTES],
        stage: &mut [0; 2 * BYTES],
    };
    let write = if range {
        write_at_streaming_range
    } else {
        write_at_streaming
    };
    let result = write(
        &mut disk,
        stream_request(BYTES as u64, 1),
        &mut source,
        &[],
        scratch,
        2,
        NonZeroU32::MIN,
    );
    if current < required {
        assert_eq!(
            result,
            Err(StreamError::File(Error::Inventory(
                inventory::Error::Budget
            )))
        );
        assert!(source.calls.is_empty() && disk.actions.is_empty());
        assert_eq!(disk.sectors, original);
        return;
    }
    assert!(matches!(result, Ok(Outcome::Committed { bytes: 1, .. })));
    let recovered = recover(&mut disk, &mut [0; BYTES]).unwrap();
    assert_eq!(recovered.checkpoint.generation, id(9));
    let summary = inventory::scan(
        &mut disk,
        recovered.checkpoint,
        Some(recovered.other.unwrap()),
        inventory::Scratch {
            nodes: &mut [Node::default(); 1],
            jobs: &mut [],
            claims: &mut [EMPTY; 8][..current],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            inode: &mut [0; BYTES],
        },
        2,
    )
    .unwrap();
    assert_eq!(summary.extent_count, required);
}

#[test]
fn first_payload_needs_a_data_claim_and_distinct_published_roots() {
    for mirrored in [false, true] {
        for current in [5, 6] {
            let mut disk = large_fragmented_fixture(40, &[], 0, &[]);
            if mirrored {
                Checkpoint {
                    volume: VOLUME,
                    generation: id(7),
                    root_lba: 3,
                    root_checksum: root_checksum(&disk.sectors[3]),
                }
                .encode(disk.geometry(), &mut disk.sectors[0])
                .unwrap();
            }
            check(disk, current, 5 - usize::from(mirrored), false, 6);
        }
    }
}

#[test]
fn interior_patch_needs_two_extra_claims_but_full_replacement_can_shrink() {
    for current in [7, 8] {
        let disk = large_fragmented_fixture(40, &[Extent { start: 20, end: 23 }], 1536, &[]);
        check(disk, current, 6, true, 8);
    }
    let disk = large_fragmented_fixture(40, &[one_block(20), one_block(23)], 1024, &[]);
    check(disk, 7, 7, false, 6);
}

#[test]
fn buffered_rewrite_refuses_before_reading_preserved_payload_on_mirrored_roots() {
    let mut device = disk(0o660);
    inode::encode(
        device.geometry(),
        6,
        inode::Metadata {
            inode: id(9),
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o660,
        },
        &[Extent { start: 20, end: 22 }],
        &mut device.sectors[6],
    )
    .unwrap();
    device.sectors[0] = device.sectors[1];
    let original = device.sectors;
    // The old tree fits five claims. Its replacement needs two root
    // locations even though the payload still occupies one run.
    let mut payload = [0x59; 600];
    let outcome = write_at(
        &mut device,
        request(15, b"one"),
        &[],
        Scratch {
            nodes: &mut [Node::default(); 1],
            jobs: &mut [],
            current_claims: &mut [EMPTY; 5],
            previous_claims: &mut [EMPTY; 5],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            index: &mut [0; BYTES],
            inode: &mut [0; BYTES],
            new_index: &mut [0; BYTES],
            transfer: &mut [0; BYTES],
            stage: &mut [0; 2 * BYTES],
            payload: &mut payload,
        },
        2,
        NonZeroU32::MIN,
    );
    assert_eq!(outcome, Err(Error::Inventory(inventory::Error::Budget)));
    assert_eq!(payload, [0x59; 600]);
    assert!(device.reads.iter().all(|lba| !(20..22).contains(lba)));
    assert!(device.actions.is_empty());
    assert_eq!(device.sectors, original);
}
