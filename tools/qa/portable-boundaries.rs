use bnix_gui_protocol::{
    damage::{Damage, DamageError, Region},
    surface::{Format, Limits, Surface, SurfaceError},
};
use bnix_virtio_block::{
    BlockConfig, SplitQueue,
    queue::{QueueError, SplitState, Used},
};

#[test]
fn read_wire_layout_has_guest_sector_units_and_exact_completion() {
    let config = BlockConfig::new(80, 4096, None).unwrap();
    let read = config.read(9..10).unwrap();
    assert_eq!(
        read.header(),
        [0, 0, 0, 0, 0, 0, 0, 0, 72, 0, 0, 0, 0, 0, 0, 0]
    );
    let mut queue = SplitState::<1>::new(
        SplitQueue::new(4, 4).unwrap(),
        [0x4000, 0x4080, 0x4100],
        0x1000..0x4200,
    )
    .unwrap();
    let expected = [
        [0, 16, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 1, 0, 1, 0],
        [0, 32, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 3, 0, 2, 0],
        [0, 48, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0],
    ];
    let submission = queue.submit(read, [0x1000, 0x2000, 0x3000]).unwrap();
    assert_eq!(submission.encoded, expected);
    let completion = queue
        .complete(
            1,
            Used {
                head: 0,
                written: 4097,
            },
            |head| {
                assert_eq!(head, 0);
                0
            },
        )
        .unwrap();
    assert_eq!(completion.result, Ok(()));
    assert_eq!(queue.next_used_slot(1), Err(QueueError::Empty));
}

#[test]
fn wire_surface_and_damage_fit_only_the_validated_extent() {
    let frame: [u8; 40] = [
        b'B', b'N', b'X', b'G', 1, 0, 3, 0, 40, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 11, 0,
        0, 0, 2, 0, 0, 0, 19, 0, 0, 0, 0, 0, 0, 0,
    ];
    let limits = Limits {
        width: 4,
        height: 4,
        pitch: 16,
        backing_bytes: 64,
    };
    assert_eq!(
        Surface::decode(&frame, limits, 18),
        Err(SurfaceError::BackingExtent)
    );
    let surface = Surface::decode(&frame, limits, 19).unwrap();
    assert_eq!(surface.format(), Format::Bgra8888);
    assert_eq!(surface.pitch(), 11);
    assert_eq!(surface.encode(), frame);

    let mut damage: [u8; 36] = [
        b'B', b'N', b'X', b'G', 1, 0, 4, 0, 36, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0,
        0, 0, 1, 0, 0, 0, 1, 0, 0, 0,
    ];
    let parsed = Damage::decode(&damage, surface, 1).unwrap();
    assert_eq!(
        parsed.regions(),
        &[Region {
            x: 1,
            y: 1,
            width: 1,
            height: 1
        }]
    );
    damage[28] = 2;
    assert!(matches!(
        Damage::decode(&damage, surface, 1),
        Err(DamageError::Bounds)
    ));
}
