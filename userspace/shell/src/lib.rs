#![no_std]
#![forbid(unsafe_code)]

//! Bounded command grammar and serial line input for the native shell.

pub const MAX_COMMAND_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineEvent<'a> {
    Pending,
    Ready(&'a [u8]),
    TooLong,
}

/// Accumulates one line. CRLF is treated as a single terminator.
pub struct LineInput {
    bytes: [u8; MAX_COMMAND_BYTES],
    len: usize,
    overlong: bool,
    after_cr: bool,
}

impl Default for LineInput {
    fn default() -> Self {
        Self {
            bytes: [0; MAX_COMMAND_BYTES],
            len: 0,
            overlong: false,
            after_cr: false,
        }
    }
}

impl LineInput {
    pub fn push(&mut self, byte: u8) -> LineEvent<'_> {
        if core::mem::replace(&mut self.after_cr, byte == b'\r') && byte == b'\n' {
            return LineEvent::Pending;
        }
        if matches!(byte, b'\r' | b'\n') {
            let len = core::mem::take(&mut self.len);
            return if core::mem::take(&mut self.overlong) {
                LineEvent::TooLong
            } else {
                LineEvent::Ready(&self.bytes[..len])
            };
        }
        if self.overlong {
            return LineEvent::Pending;
        }
        if matches!(byte, 8 | 127) {
            self.remove_last_character();
        } else if let Some(slot) = self.bytes.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        } else {
            self.overlong = true;
        }
        LineEvent::Pending
    }

    fn remove_last_character(&mut self) {
        let line = &self.bytes[..self.len];
        let char_start = line.iter().rposition(|byte| byte & 0xc0 != 0x80);
        self.len = match char_start {
            Some(index) if core::str::from_utf8(&line[index..]).is_ok() => index,
            _ => self.len.saturating_sub(1),
        };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    Empty,
    Help,
    Echo(&'a str),
    Cat(&'a str),
    Exit(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandError {
    Length,
    Encoding,
    Control,
    Arguments,
    Unknown,
}

pub fn parse(bytes: &[u8]) -> Result<Command<'_>, CommandError> {
    if bytes.len() > MAX_COMMAND_BYTES {
        return Err(CommandError::Length);
    }
    let line = core::str::from_utf8(bytes).map_err(|_| CommandError::Encoding)?;
    if line
        .chars()
        .any(|value| value.is_control() && value != '\t')
    {
        return Err(CommandError::Control);
    }
    let line = line.trim_matches([' ', '\t']);
    let (name, arguments) = line.split_once([' ', '\t']).unwrap_or((line, ""));
    let arguments = arguments.trim_start_matches([' ', '\t']);
    match name {
        "" => Ok(Command::Empty),
        "echo" => Ok(Command::Echo(arguments)),
        "cat" if arguments.starts_with('/') && !arguments.contains([' ', '\t']) => {
            Ok(Command::Cat(arguments))
        }
        "help" if arguments.is_empty() => Ok(Command::Help),
        "exit" if arguments.is_empty() => Ok(Command::Exit(0)),
        "exit" if arguments.bytes().all(|byte| byte.is_ascii_digit()) => arguments
            .parse::<u8>()
            .map(Command::Exit)
            .map_err(|_| CommandError::Arguments),
        "cat" | "help" | "exit" => Err(CommandError::Arguments),
        _ => Err(CommandError::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serial_line_handles_crlf_empty_lines_and_utf8_backspace() {
        let mut input = LineInput::default();
        for &byte in "echo xé".as_bytes() {
            assert_eq!(input.push(byte), LineEvent::Pending);
        }
        assert_eq!(input.push(127), LineEvent::Pending);
        assert_eq!(input.push(b'\r'), LineEvent::Ready(b"echo x"));
        assert_eq!(input.push(b'\n'), LineEvent::Pending);
        assert_eq!(input.push(b'\n'), LineEvent::Ready(b""));
    }

    #[test]
    fn serial_line_drops_the_entire_overflowing_command_and_recovers() {
        let mut input = LineInput::default();
        for byte in [b'x'; MAX_COMMAND_BYTES] {
            assert_eq!(input.push(byte), LineEvent::Pending);
        }
        assert_eq!(
            input.push(b'\n'),
            LineEvent::Ready(&[b'x'; MAX_COMMAND_BYTES])
        );
        for byte in [b'x'; MAX_COMMAND_BYTES + 1] {
            input.push(byte);
        }
        for byte in b"exit" {
            input.push(*byte);
        }
        assert_eq!(input.push(b'\r'), LineEvent::TooLong);
        for byte in b"help" {
            input.push(*byte);
        }
        assert_eq!(input.push(b'\n'), LineEvent::Ready(b"help"));
    }

    #[test]
    fn parses_the_supported_grammar() {
        assert_eq!(parse(b"  \t"), Ok(Command::Empty));
        assert_eq!(parse(b"\thelp "), Ok(Command::Help));
        assert_eq!(parse(b"echo  one  two"), Ok(Command::Echo("one  two")));
        assert_eq!(parse(b"echo text; help"), Ok(Command::Echo("text; help")));
        assert_eq!(parse(b"cat /etc/motd"), Ok(Command::Cat("/etc/motd")));
        assert_eq!(parse(b"exit"), Ok(Command::Exit(0)));
        assert_eq!(parse(b"exit 255"), Ok(Command::Exit(255)));
    }

    #[test]
    fn rejects_invalid_commands_before_output() {
        assert_eq!(parse(b"exit 256"), Err(CommandError::Arguments));
        assert_eq!(parse(b"help extra"), Err(CommandError::Arguments));
        assert_eq!(parse(b"cat ../motd"), Err(CommandError::Arguments));
        assert_eq!(parse(b"cat /etc/motd extra"), Err(CommandError::Arguments));
        assert_eq!(parse(b"other"), Err(CommandError::Unknown));
        assert_eq!(parse(b"echo \xff"), Err(CommandError::Encoding));
        assert_eq!(parse(b"echo \x1b[2J"), Err(CommandError::Control));
        assert_eq!(
            parse(&[b' '; MAX_COMMAND_BYTES + 1]),
            Err(CommandError::Length)
        );
    }
}
