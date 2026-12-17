use std::{env, fmt::Write as _, fs::File, num::NonZeroU128, path::Path};

use bnix_installer_model::{
    Keyboard, Locale,
    first_run::{
        Draft, InstallationId, Pending, PersistError, Preferences, RECORD_BYTES,
        confirmation::{ConfirmError, Review},
    },
};

#[path = "../../../../tools/support/private_store.rs"]
mod private_store;
use private_store::{LockedStore, PrivateStore};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DRAFT: &str = "draft.bin";
const CONFIRMED: &str = "confirmed.bin";
const USAGE: &str = "usage: first-run-fixture FLOCK PRIVATE_DIRECTORY INSTALLATION_ID draft|confirmed\n       first-run-fixture FLOCK PRIVATE_DIRECTORY INSTALLATION_ID save absent|TOKEN LOCALE KEYBOARD\n       first-run-fixture FLOCK PRIVATE_DIRECTORY INSTALLATION_ID confirm TOKEN";

pub(super) fn run() -> Result<()> {
    let args = env::args_os().skip(1).take(8).collect::<Vec<_>>();
    let [flock, directory, installation, command, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let installation = InstallationId::new(
        installation
            .to_str()
            .and_then(|value| value.parse::<NonZeroU128>().ok())
            .ok_or("expected a nonzero decimal fixture installation ID")?,
    );
    let store = PrivateStore::open(Path::new(directory), Path::new(flock))?;
    let locked = store.lock()?;
    let current = read(&locked, DRAFT, installation)?;
    let confirmed = read(&locked, CONFIRMED, installation)?;
    if let Some((applied, _)) = &confirmed {
        Review::prepare(*applied)
            .map_err(|error| format!("invalid confirmed record: {error:?}"))?;
        let (draft, _) = current
            .as_ref()
            .ok_or("confirmed record requires a current draft")?;
        if applied.revision() > draft.revision()
            || (applied.revision() == draft.revision() && applied != draft)
        {
            return Err("confirmed and current records disagree".into());
        }
    }
    match (command.to_str(), rest) {
        (Some("draft"), []) => {
            let (draft, file) = current.ok_or("draft absent")?;
            locked.sync(&file)?;
            output("draft", draft);
        }
        (Some("confirmed"), []) => {
            let (draft, file) = confirmed.ok_or("confirmation absent")?;
            locked.sync(&file)?;
            output("confirmed", draft);
        }
        (Some("save"), [previous, locale, keyboard]) => {
            let preferences = Preferences {
                locale: match locale.to_str() {
                    Some("-") => None,
                    Some("english") => Some(Locale::English),
                    Some("ukrainian") => Some(Locale::Ukrainian),
                    _ => return Err("expected locale english, ukrainian, or -".into()),
                },
                keyboard: match keyboard.to_str() {
                    Some("-") => None,
                    Some("us") => Some(Keyboard::Us),
                    Some("ukrainian") => Some(Keyboard::Ukrainian),
                    _ => return Err("expected keyboard us, ukrainian, or -".into()),
                },
            };
            let previous = if previous == "absent" {
                None
            } else {
                Some(token(previous.to_str(), installation)?)
            };
            let pending = Pending::prepare(installation, previous, preferences)
                .map_err(|error| format!("invalid draft change: {error:?}"))?;
            let mut storage_error = None;
            let saved = pending.persist(|expected, candidate| {
                if current.as_ref().map(|(draft, _)| draft.encode()) != expected {
                    return Err(PersistError::Conflict);
                }
                locked.replace(DRAFT, &candidate).map_err(|error| {
                    storage_error = Some(error);
                    PersistError::Uncertain
                })
            });
            if let Some(error) = storage_error {
                return Err(error.into());
            }
            output(
                "draft",
                saved.map_err(|error| format!("draft change refused: {error:?}"))?,
            );
        }
        (Some("confirm"), [reviewed]) => {
            let draft = token(reviewed.to_str(), installation)?;
            let review = Review::prepare(draft)
                .map_err(|error| format!("draft cannot be confirmed: {error:?}"))?;
            let mut storage_error = None;
            let confirmed_result = review.confirm(|request| {
                let expected = request.expected_draft();
                if current.as_ref().map(|(draft, _)| draft.encode()) != Some(expected) {
                    return Err(ConfirmError::Stale);
                }
                let result = match confirmed {
                    Some((prior, file)) if prior.encode() == expected => locked.sync(&file),
                    _ => locked.replace(CONFIRMED, &expected),
                };
                result.map_err(|error| {
                    storage_error = Some(error);
                    ConfirmError::Uncertain
                })
            });
            if let Some(error) = storage_error {
                return Err(error.into());
            }
            confirmed_result.map_err(|error| format!("confirmation refused: {error:?}"))?;
            output("confirmed", draft);
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn read(
    store: &LockedStore<'_>,
    name: &str,
    installation: InstallationId,
) -> Result<Option<(Draft, File)>> {
    store
        .read::<RECORD_BYTES>(name)?
        .map(|(bytes, file)| {
            let draft = Draft::decode(&bytes, installation)
                .map_err(|error| format!("invalid {name}: {error:?}"))?;
            Ok((draft, file))
        })
        .transpose()
}

fn token(text: Option<&str>, installation: InstallationId) -> Result<Draft> {
    let text = text
        .filter(|text| text.len() == 2 * RECORD_BYTES && text.is_ascii())
        .ok_or("expected exact lowercase hex draft token")?;
    let mut bytes = [0; RECORD_BYTES];
    for (index, byte) in bytes.iter_mut().enumerate() {
        let pair = &text[index * 2..index * 2 + 2];
        if !pair
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("expected exact lowercase hex draft token".into());
        }
        *byte = u8::from_str_radix(pair, 16)?;
    }
    Draft::decode(&bytes, installation)
        .map_err(|error| format!("invalid draft token: {error:?}").into())
}

fn output(kind: &str, draft: Draft) {
    let mut token = String::with_capacity(RECORD_BYTES * 2);
    for byte in draft.encode() {
        write!(&mut token, "{byte:02x}").expect("String writes do not fail");
    }
    let preferences = draft.preferences();
    println!(
        "{kind} revision {} locale {:?} keyboard {:?} token {token}",
        draft.revision(),
        preferences.locale,
        preferences.keyboard
    );
}
