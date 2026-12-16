use super::*;

const KEY_BYTES: [u8; FRAME_BYTES] = [
    b'B', b'N', b'X', b'G', 1, 0, 5, 0, 28, 0, 0, 0, 0, 0, 0, 0, 1, 1, 255, 9, 0, 0, 0, 0, 0, 0, 0,
    0,
];
const POINT: Point = Point { x: -2, y: 0x102 };

fn keyboard(action: KeyAction) -> Event {
    Event::Key {
        key: KeyCode::new(255).unwrap(),
        action,
        modifiers: Modifiers::new(Modifiers::SHIFT | Modifiers::META).unwrap(),
    }
}

fn button(pressed: bool, buttons: u8) -> Event {
    Event::Button {
        point: POINT,
        button: Button::Primary,
        pressed,
        buttons: Buttons::new(buttons).unwrap(),
    }
}

#[test]
fn round_trips_keyboard_and_signed_pointer_reference_bytes() {
    let key = keyboard(KeyAction::Press);
    assert_eq!(Event::decode(&KEY_BYTES), Ok(key));
    assert_eq!(key.encode(), Ok(KEY_BYTES));
    let pointer_bytes = [
        b'B', b'N', b'X', b'G', 1, 0, 5, 0, 28, 0, 0, 0, 0, 0, 0, 0, 3, 1, 1, 1, 0xfe, 0xff, 0xff,
        0xff, 2, 1, 0, 0,
    ];
    assert_eq!(Event::decode(&pointer_bytes), Ok(button(true, 1)));
    assert_eq!(button(true, 1).encode(), Ok(pointer_bytes));
    let motion = Event::Motion {
        point: POINT,
        buttons: Buttons::new(3).unwrap(),
    };
    assert_eq!(Event::decode(&motion.encode().unwrap()), Ok(motion));
}

#[test]
fn rejects_every_truncation_trailing_bytes_and_opcode_mismatch() {
    for length in 0..FRAME_BYTES {
        assert!(Event::decode(&KEY_BYTES[..length]).is_err());
    }
    let mut extra = [0; FRAME_BYTES + 1];
    extra[..FRAME_BYTES].copy_from_slice(&KEY_BYTES);
    assert_eq!(Event::decode(&extra), Err(InputError::Frame(Error::Length)));
    extra[8] = extra.len() as u8;
    assert_eq!(Event::decode(&extra), Err(InputError::Frame(Error::Length)));
    let mut wrong = KEY_BYTES;
    wrong[6] = 3;
    assert_eq!(
        Event::decode(&wrong),
        Err(InputError::Frame(Error::UnknownOpcode))
    );
}

#[test]
fn rejects_unknown_kind_actions_controls_masks_and_reserved_bytes() {
    for (index, value, error) in [
        (12, 1, InputError::Frame(Error::Reserved)),
        (16, 4, InputError::Kind),
        (17, 0, InputError::Action),
        (17, 4, InputError::Action),
        (18, 0, InputError::KeyCode),
        (19, 0x80, InputError::Mask),
        (24, 1, InputError::Frame(Error::Reserved)),
    ] {
        let mut invalid = KEY_BYTES;
        invalid[index] = value;
        assert_eq!(Event::decode(&invalid), Err(error));
    }
    let base = button(true, 1).encode().unwrap();
    for (index, value, error) in [
        (17, 3, InputError::Action),
        (18, 6, InputError::Button),
        (19, 0x20, InputError::Mask),
        (19, 0, InputError::Transition),
    ] {
        let mut invalid = base;
        invalid[index] = value;
        assert_eq!(Event::decode(&invalid), Err(error));
    }
    let mut motion = base;
    motion[16] = 2;
    assert_eq!(
        Event::decode(&motion),
        Err(InputError::Frame(Error::Reserved))
    );
    assert_eq!(button(false, 1).encode(), Err(InputError::Transition));
}

#[test]
fn enforces_continuous_key_and_button_transitions_without_mutating_on_failure() {
    let mut state = InputState::default();
    assert_eq!(
        state.apply(keyboard(KeyAction::Repeat)),
        Err(InputError::Transition)
    );
    assert_eq!(
        state.apply(keyboard(KeyAction::Release)),
        Err(InputError::Transition)
    );
    assert_eq!(state.apply(keyboard(KeyAction::Press)), Ok(()));
    assert_eq!(
        state.apply(keyboard(KeyAction::Press)),
        Err(InputError::Transition)
    );
    assert_eq!(state.apply(keyboard(KeyAction::Repeat)), Ok(()));
    assert_eq!(state.apply(keyboard(KeyAction::Release)), Ok(()));
    assert_eq!(
        state.apply(keyboard(KeyAction::Release)),
        Err(InputError::Transition)
    );

    let motion = Event::Motion {
        point: POINT,
        buttons: Buttons::new(1).unwrap(),
    };
    assert_eq!(state.apply(motion), Err(InputError::Transition));
    assert_eq!(state.apply(button(true, 3)), Err(InputError::Transition));
    assert_eq!(state.apply(button(true, 1)), Ok(()));
    assert_eq!(state.apply(button(true, 1)), Err(InputError::Transition));
    assert_eq!(state.apply(motion), Ok(()));
    assert_eq!(state.apply(button(false, 0)), Ok(()));
    assert_eq!(state.apply(motion), Err(InputError::Transition));
}
