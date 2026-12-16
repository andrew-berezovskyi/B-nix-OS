use super::*;
use crate::surface::{Format, Limits};

const LIMITS: Limits = Limits {
    width: 8,
    height: 5,
    pitch: 32,
    backing_bytes: 160,
};
const REGION: Region = Region {
    x: 5,
    y: 3,
    width: 3,
    height: 2,
};
const EXAMPLE: [u8; 36] = [
    b'B', b'N', b'X', b'G', 1, 0, 4, 0, 36, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 5, 0, 0, 0, 3, 0, 0,
    0, 3, 0, 0, 0, 2, 0, 0, 0,
];

fn surface() -> Surface {
    Surface::new(8, 5, 32, Format::Rgba8888, 160, LIMITS, 160).unwrap()
}

#[test]
fn round_trips_known_bytes_and_preserves_unused_output() {
    let damage = Damage::decode(&EXAMPLE, surface(), 1).unwrap();
    assert_eq!(damage.regions(), &[REGION]);
    let mut output = [0xff; 40];
    assert_eq!(damage.encode(&mut output), Ok(EXAMPLE.as_slice()));
    assert_eq!(output[36..], [0xff; 4]);
    assert_eq!(damage.encode(&mut [0; 35]), Err(DamageError::Output));
}

#[test]
fn rejects_empty_or_outside_damage_without_clipping() {
    for region in [
        Region { width: 0, ..REGION },
        Region { x: 6, ..REGION },
        Region { y: 4, ..REGION },
        Region {
            x: u32::MAX,
            width: u32::MAX,
            ..REGION
        },
    ] {
        assert_eq!(
            Damage::new(&[region], surface(), 1).err(),
            Some(DamageError::Bounds)
        );
    }
    let mut frame = EXAMPLE;
    frame[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        Damage::decode(&frame, surface(), 1).err(),
        Some(DamageError::Bounds)
    );
}

#[test]
fn enforces_caller_and_absolute_rectangle_budgets() {
    assert_eq!(
        Damage::new(&[], surface(), MAX_RECTS).err(),
        Some(DamageError::Count)
    );
    assert_eq!(
        Damage::decode(&EXAMPLE, surface(), 0).err(),
        Some(DamageError::Count)
    );
    assert_eq!(
        Damage::new(&[REGION; MAX_RECTS + 1], surface(), usize::MAX).err(),
        Some(DamageError::Count)
    );
    let damage = Damage::new(&[REGION; MAX_RECTS], surface(), MAX_RECTS).unwrap();
    let mut output = [0; MAX_DAMAGE_FRAME_BYTES];
    assert_eq!(
        damage.encode(&mut output).unwrap().len(),
        MAX_DAMAGE_FRAME_BYTES
    );
    assert_eq!(
        Damage::decode(&output, surface(), MAX_RECTS)
            .unwrap()
            .regions(),
        &[REGION; MAX_RECTS]
    );
}

#[test]
fn rejects_count_mismatch_reserved_and_wrong_opcode() {
    let mut frame = EXAMPLE;
    frame[16] = 2;
    assert_eq!(
        Damage::decode(&frame, surface(), 2).err(),
        Some(DamageError::Frame(Error::Length))
    );
    frame[16] = 1;
    frame[18] = 1;
    assert_eq!(
        Damage::decode(&frame, surface(), 2).err(),
        Some(DamageError::Frame(Error::Reserved))
    );
    frame[18] = 0;
    frame[6] = 3;
    assert_eq!(
        Damage::decode(&frame, surface(), 2).err(),
        Some(DamageError::Frame(Error::UnknownOpcode))
    );
}
