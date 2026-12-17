use std::{
    env,
    ffi::OsString,
    io::{self, Write},
    path::Path,
};

use bnix_package::{catalog_trust::Scope, update::Channel};

mod provider;
use provider::{Store, read_checkpoint};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "usage: catalog-checkpoint read FLOCK DIRECTORY REPOSITORY_HEX CHANNEL\n       catalog-checkpoint compare FLOCK DIRECTORY REPOSITORY_HEX CHANNEL EXPECTED|bootstrap CANDIDATE";

pub(super) fn run() -> Result<()> {
    let args: Vec<OsString> = env::args_os().skip(1).take(8).collect();
    let (common, update) = match args.as_slice() {
        [mode, common @ ..] if mode == "read" && common.len() == 4 => (common, None),
        [mode, common @ .., expected, candidate] if mode == "compare" && common.len() == 4 => {
            (common, Some((expected, candidate)))
        }
        _ => return Err(USAGE.into()),
    };
    let scope = Scope {
        repository: repository(&common[2])?,
        channel: match common[3].to_str() {
            Some("stable") => Channel::Stable,
            Some("beta") => Channel::Beta,
            Some("development") => Channel::Development,
            _ => return Err("channel must be stable, beta or development".into()),
        },
    };

    let store = Store::open(Path::new(&common[1]), Path::new(&common[0]))?;
    if let Some((expected, candidate)) = update {
        let expected = if expected == "bootstrap" {
            None
        } else {
            Some(read_checkpoint(Path::new(expected))?.0)
        };
        let (candidate, _) = read_checkpoint(Path::new(candidate))?;
        if !store.compare_and_persist(scope, expected, candidate)? {
            return Err("current checkpoint differs from the supplied expectation".into());
        }
    } else {
        let current = store.current(scope)?.ok_or("checkpoint absent")?;
        let bytes = current
            .encode_statement()
            .map_err(|error| format!("invalid checkpoint {error:?}"))?;
        io::stdout().lock().write_all(&bytes)?;
    }
    Ok(())
}

fn repository(value: &OsString) -> Result<[u8; 32]> {
    let text = value
        .to_str()
        .filter(|text| text.len() == 64)
        .ok_or("expected a 64-digit repository ID")?;
    let mut result = [0; 32];
    for (byte, pair) in result.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let digit = |value| match value {
            b'0'..=b'9' => Some(value - b'0'),
            b'a'..=b'f' => Some(value - b'a' + 10),
            _ => None,
        };
        *byte = (digit(pair[0]).ok_or("expected lowercase hex")? << 4)
            | digit(pair[1]).ok_or("expected lowercase hex")?;
    }
    Ok(result)
}
