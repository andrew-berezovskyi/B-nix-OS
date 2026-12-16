#![no_std]
#![forbid(unsafe_code)]

//! Command grammar for the initial non-interactive native shell.

pub const MAX_COMMAND_BYTES: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command<'a> {
    Empty,
    Help,
    Echo(&'a str),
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
        "help" if arguments.is_empty() => Ok(Command::Help),
        "exit" if arguments.is_empty() => Ok(Command::Exit(0)),
        "exit" if arguments.bytes().all(|byte| byte.is_ascii_digit()) => arguments
            .parse::<u8>()
            .map(Command::Exit)
            .map_err(|_| CommandError::Arguments),
        "help" | "exit" => Err(CommandError::Arguments),
        _ => Err(CommandError::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_supported_grammar() {
        assert_eq!(parse(b"  \t"), Ok(Command::Empty));
        assert_eq!(parse(b"\thelp "), Ok(Command::Help));
        assert_eq!(parse(b"echo  one  two"), Ok(Command::Echo("one  two")));
        assert_eq!(parse(b"echo text; help"), Ok(Command::Echo("text; help")));
        assert_eq!(parse(b"exit"), Ok(Command::Exit(0)));
        assert_eq!(parse(b"exit 255"), Ok(Command::Exit(255)));
    }

    #[test]
    fn rejects_invalid_commands_before_output() {
        assert_eq!(parse(b"exit 256"), Err(CommandError::Arguments));
        assert_eq!(parse(b"help extra"), Err(CommandError::Arguments));
        assert_eq!(parse(b"other"), Err(CommandError::Unknown));
        assert_eq!(parse(b"echo \xff"), Err(CommandError::Encoding));
        assert_eq!(parse(b"echo \x1b[2J"), Err(CommandError::Control));
        assert_eq!(
            parse(&[b' '; MAX_COMMAND_BYTES + 1]),
            Err(CommandError::Length)
        );
    }
}
