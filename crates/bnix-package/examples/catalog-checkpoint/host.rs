use std::{
    env,
    ffi::OsString,
    io::{self, Write},
    path::Path,
};

use bnix_package::catalog_trust::Scope;

mod activation;
mod archive_check;
#[path = "../support/catalog_crypto.rs"]
mod crypto;
mod local_input;
mod plan;
mod plan_archives;
#[path = "../../../../tools/support/private_store.rs"]
mod private_store;
mod provider;
mod updates;
use provider::{Store, read_checkpoint};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "usage: catalog-checkpoint read FLOCK DIRECTORY REPOSITORY_HEX CHANNEL\n       catalog-checkpoint compare FLOCK DIRECTORY REPOSITORY_HEX CHANNEL EXPECTED|bootstrap CANDIDATE";

pub(super) fn run() -> Result<()> {
    let args: Vec<OsString> = env::args_os()
        .skip(1)
        .take(activation::MAX_ARGUMENTS + 1)
        .collect();
    if let [mode, args @ ..] = args.as_slice() {
        let command = match mode.to_str() {
            Some("activate") => Some(activation::Command::Activate),
            Some("updates") => Some(activation::Command::Updates),
            Some("verify-plan") => Some(activation::Command::VerifyPlan),
            Some("export-plan-entry") => Some(activation::Command::ExportPlanEntry),
            Some("plan") => Some(activation::Command::Plan),
            Some("offer") => Some(activation::Command::Offer),
            Some("verify-archive") => Some(activation::Command::VerifyArchive),
            _ => None,
        };
        if let Some(command) = command {
            return activation::run(args, command);
        }
    }
    let (common, update) = match args.as_slice() {
        [mode, common @ ..] if mode == "read" && common.len() == 4 => (common, None),
        [mode, common @ .., expected, candidate] if mode == "compare" && common.len() == 4 => {
            (common, Some((expected, candidate)))
        }
        _ => return Err(USAGE.into()),
    };
    let scope = Scope {
        repository: crypto::hex(&common[2])?,
        channel: crypto::parse_channel(&common[3])?,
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
