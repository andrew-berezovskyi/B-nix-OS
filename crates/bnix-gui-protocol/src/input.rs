//! Experimental compositor-to-client input events.
//!
//! Delivery belongs to an authenticated compositor-owned endpoint. Frames
//! carry no receiver or process identity. A router must retire queued input
//! when focus, capture, or endpoint ownership changes.

use crate::{Error, HEADER_BYTES, decode_frame, frame_header};

const OPCODE: u16 = 5;
pub const FRAME_BYTES: usize = HEADER_BYTES + 12;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputError {
    Frame(Error),
    Kind,
    Action,
    KeyCode,
    Button,
    Mask,
    Transition,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeyCode(u8);

impl KeyCode {
    /// Index in the compositor's physical key table. Zero is reserved.
    pub const fn new(code: u8) -> Result<Self, InputError> {
        if code == 0 {
            return Err(InputError::KeyCode);
        }
        Ok(Self(code))
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const SHIFT: u8 = 1;
    pub const CONTROL: u8 = 2;
    pub const ALT: u8 = 4;
    pub const META: u8 = 8;

    pub const fn new(bits: u8) -> Result<Self, InputError> {
        if bits & !(Self::SHIFT | Self::CONTROL | Self::ALT | Self::META) != 0 {
            return Err(InputError::Mask);
        }
        Ok(Self(bits))
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum KeyAction {
    Press = 1,
    Release = 2,
    Repeat = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Button {
    Primary = 1,
    Secondary = 2,
    Middle = 3,
    Back = 4,
    Forward = 5,
}

impl Button {
    const fn bit(self) -> u8 {
        1 << (self as u8 - 1)
    }

    fn decode(code: u8) -> Result<Self, InputError> {
        match code {
            1 => Ok(Self::Primary),
            2 => Ok(Self::Secondary),
            3 => Ok(Self::Middle),
            4 => Ok(Self::Back),
            5 => Ok(Self::Forward),
            _ => Err(InputError::Button),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Buttons(u8);

impl Buttons {
    pub const fn new(bits: u8) -> Result<Self, InputError> {
        if bits & !0x1f != 0 {
            return Err(InputError::Mask);
        }
        Ok(Self(bits))
    }

    pub const fn contains(self, button: Button) -> bool {
        self.0 & button.bit() != 0
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

/// Client-local logical coordinates. Capture can deliver negative coordinates
/// or positions outside the client. The transport authorizes capture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Key {
        key: KeyCode,
        action: KeyAction,
        modifiers: Modifiers,
    },
    Motion {
        point: Point,
        buttons: Buttons,
    },
    Button {
        point: Point,
        button: Button,
        pressed: bool,
        buttons: Buttons,
    },
}

impl Event {
    pub fn decode(bytes: &[u8]) -> Result<Self, InputError> {
        let (opcode, payload) = decode_frame(bytes).map_err(InputError::Frame)?;
        if opcode != OPCODE {
            return Err(InputError::Frame(Error::UnknownOpcode));
        }
        let &[kind, action, code, mask, x0, x1, x2, x3, y0, y1, y2, y3] = payload else {
            return Err(InputError::Frame(Error::Length));
        };
        let point = Point {
            x: i32::from_le_bytes([x0, x1, x2, x3]),
            y: i32::from_le_bytes([y0, y1, y2, y3]),
        };
        match kind {
            1 => {
                if point != (Point { x: 0, y: 0 }) {
                    return Err(InputError::Frame(Error::Reserved));
                }
                let action = match action {
                    1 => KeyAction::Press,
                    2 => KeyAction::Release,
                    3 => KeyAction::Repeat,
                    _ => return Err(InputError::Action),
                };
                Ok(Self::Key {
                    key: KeyCode::new(code)?,
                    action,
                    modifiers: Modifiers::new(mask)?,
                })
            }
            2 => {
                if action != 0 || code != 0 {
                    return Err(InputError::Frame(Error::Reserved));
                }
                Ok(Self::Motion {
                    point,
                    buttons: Buttons::new(mask)?,
                })
            }
            3 => {
                let pressed = match action {
                    1 => true,
                    2 => false,
                    _ => return Err(InputError::Action),
                };
                let button = Button::decode(code)?;
                let buttons = Buttons::new(mask)?;
                check_button(button, pressed, buttons)?;
                Ok(Self::Button {
                    point,
                    button,
                    pressed,
                    buttons,
                })
            }
            _ => Err(InputError::Kind),
        }
    }

    pub fn encode(self) -> Result<[u8; FRAME_BYTES], InputError> {
        let (controls, point) = match self {
            Self::Key {
                key,
                action,
                modifiers,
            } => (
                [1, action as u8, key.bits(), modifiers.bits()],
                Point { x: 0, y: 0 },
            ),
            Self::Motion { point, buttons } => ([2, 0, 0, buttons.bits()], point),
            Self::Button {
                point,
                button,
                pressed,
                buttons,
            } => {
                check_button(button, pressed, buttons)?;
                (
                    [3, if pressed { 1 } else { 2 }, button as u8, buttons.bits()],
                    point,
                )
            }
        };
        let mut bytes = [0; FRAME_BYTES];
        frame_header(&mut bytes, OPCODE);
        bytes[16..20].copy_from_slice(&controls);
        bytes[20..24].copy_from_slice(&point.x.to_le_bytes());
        bytes[24..28].copy_from_slice(&point.y.to_le_bytes());
        Ok(bytes)
    }
}

fn check_button(button: Button, pressed: bool, state: Buttons) -> Result<(), InputError> {
    if state.contains(button) != pressed {
        return Err(InputError::Transition);
    }
    Ok(())
}

/// Transition validator for one continuous ordered input stream starting
/// with all keys and buttons released. The caller must start a new state when
/// ending the stream and discard pending events before rerouting input.
#[derive(Default)]
pub struct InputState {
    keys: [u64; 4],
    buttons: u8,
}

impl InputState {
    /// Rejected updates leave the existing state unchanged.
    pub fn apply(&mut self, event: Event) -> Result<(), InputError> {
        match event {
            Event::Key { key, action, .. } => {
                let code = usize::from(key.bits());
                let word = &mut self.keys[code / 64];
                let bit = 1_u64 << (code % 64);
                let held = *word & bit != 0;
                match (action, held) {
                    (KeyAction::Press, false) => *word |= bit,
                    (KeyAction::Release, true) => *word &= !bit,
                    (KeyAction::Repeat, true) => (),
                    _ => return Err(InputError::Transition),
                }
            }
            Event::Motion { buttons, .. } => {
                if self.buttons != buttons.bits() {
                    return Err(InputError::Transition);
                }
            }
            Event::Button {
                button,
                pressed,
                buttons,
                ..
            } => {
                let bit = button.bit();
                if (self.buttons & bit != 0) == pressed || self.buttons ^ bit != buttons.bits() {
                    return Err(InputError::Transition);
                }
                self.buttons = buttons.bits();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
