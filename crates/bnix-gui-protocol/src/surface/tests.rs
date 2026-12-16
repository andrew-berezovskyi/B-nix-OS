use super::*;

const LIMITS: Limits = Limits {
    width: 4096,
    height: 4096,
    pitch: 32768,
    backing_bytes: 32 * 1024 * 1024,
};
const EXAMPLE: [u8; FRAME_BYTES] = [
    b'B', b'N', b'X', b'G', 1, 0, 3, 0, 40, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 9, 0, 0,
    0, 2, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0,
];

#[test]
fn checked_roundtrip_with_odd_pitch_and_no_final_padding() {
    let desc = Surface::decode(&EXAMPLE, LIMITS, 26).unwrap();
    assert_eq!(desc.dimensions(), (2, 3));
    assert_eq!(desc.pitch(), 9);
    assert_eq!(desc.format(), Format::Bgra8888);
    assert_eq!(desc.backing_bytes(), 26);
    assert_eq!(desc.encode(), EXAMPLE);
}

#[test]
fn validates_geometry_and_the_actual_backing_extent() {
    assert_eq!(
        Surface::decode(&EXAMPLE, LIMITS, 25),
        Err(SurfaceError::BackingExtent)
    );
    for (offset, byte, error) in [
        (16, 0, SurfaceError::Empty),
        (20, 0, SurfaceError::Empty),
        (24, 7, SurfaceError::Pitch),
        (28, 0, SurfaceError::Format),
        (28, 3, SurfaceError::Format),
        (32, 25, SurfaceError::BackingExtent),
    ] {
        let mut frame = EXAMPLE;
        frame[offset] = byte;
        assert_eq!(Surface::decode(&frame, LIMITS, 26), Err(error));
    }
}

#[test]
fn applies_caller_and_absolute_limits() {
    for limits in [
        Limits { width: 1, ..LIMITS },
        Limits {
            height: 2,
            ..LIMITS
        },
        Limits { pitch: 8, ..LIMITS },
        Limits {
            backing_bytes: 25,
            ..LIMITS
        },
    ] {
        assert_eq!(
            Surface::decode(&EXAMPLE, limits, 26),
            Err(SurfaceError::ResourceLimit)
        );
    }
    let unlimited = Limits {
        width: u32::MAX,
        height: u32::MAX,
        pitch: u32::MAX,
        backing_bytes: u64::MAX,
    };
    assert_eq!(
        Surface::new(u32::MAX, 1, 4, Format::Rgba8888, 4, unlimited, u64::MAX),
        Err(SurfaceError::ResourceLimit)
    );
    assert_eq!(
        Surface::new(
            1,
            1,
            4,
            Format::Rgba8888,
            MAX_BACKING_BYTES + 1,
            unlimited,
            u64::MAX
        ),
        Err(SurfaceError::ResourceLimit)
    );
}

#[test]
fn rejects_wrong_opcode_reserved_and_extra_bytes() {
    for len in 0..FRAME_BYTES {
        assert!(Surface::decode(&EXAMPLE[..len], LIMITS, 26).is_err());
    }
    let mut frame = EXAMPLE;
    frame[6] = 1;
    assert_eq!(
        Surface::decode(&frame, LIMITS, 26),
        Err(SurfaceError::Frame(Error::UnknownOpcode))
    );
    frame[6] = 3;
    frame[12] = 1;
    assert_eq!(
        Surface::decode(&frame, LIMITS, 26),
        Err(SurfaceError::Frame(Error::Reserved))
    );
    let mut extra = [0; FRAME_BYTES + 1];
    extra[..FRAME_BYTES].copy_from_slice(&EXAMPLE);
    extra[8] = extra.len() as u8;
    assert_eq!(
        Surface::decode(&extra, LIMITS, 26),
        Err(SurfaceError::Frame(Error::Length))
    );
}
