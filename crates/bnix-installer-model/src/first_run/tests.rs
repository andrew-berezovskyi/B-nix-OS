use super::*;

const INSTALLATION: InstallationId = InstallationId::new(NonZeroU128::new(0x102).unwrap());
const FOREIGN: InstallationId = InstallationId::new(NonZeroU128::new(0x104).unwrap());
const PARTIAL: Preferences = Preferences {
    locale: Some(Locale::Ukrainian),
    keyboard: None,
};
const COMPLETE: Preferences = Preferences {
    locale: Some(Locale::Ukrainian),
    keyboard: Some(Keyboard::Us),
};

fn provider(
    stored: &mut Option<[u8; RECORD_BYTES]>,
    expected: Option<[u8; RECORD_BYTES]>,
    candidate: [u8; RECORD_BYTES],
) -> Result<(), PersistError> {
    if *stored != expected {
        return Err(PersistError::Conflict);
    }
    *stored = Some(candidate);
    Ok(())
}

#[test]
fn resumes_partial_selection_from_canonical_bytes() {
    let mut stored = None;
    let first = Pending::prepare(INSTALLATION, None, PARTIAL)
        .unwrap()
        .persist(|expected, bytes| provider(&mut stored, expected, bytes))
        .unwrap();
    let expected = [
        b'B', b'N', b'I', b'X', b'F', b'R', b'S', b'T', 1, 2, 0, 0, 0, 0, 0, 0, 2, 1, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(stored, Some(expected));
    let resumed = Draft::decode(&stored.unwrap(), INSTALLATION).unwrap();
    assert_eq!(resumed, first);
    assert_eq!(resumed.preferences(), PARTIAL);
    let second = Pending::prepare(INSTALLATION, Some(resumed), COMPLETE)
        .unwrap()
        .persist(|expected, bytes| provider(&mut stored, expected, bytes))
        .unwrap();
    let reopened = Draft::decode(&stored.unwrap(), INSTALLATION).unwrap();
    assert_eq!(reopened, second);
    assert_eq!(reopened.preferences(), COMPLETE);
    assert_eq!(reopened.revision().get(), 2);
}

#[test]
fn invalid_or_foreign_records_do_not_resume() {
    let bytes = Draft::new(INSTALLATION, NonZeroU64::MIN, PARTIAL)
        .unwrap()
        .encode();
    assert_eq!(Draft::decode(&bytes[..39], INSTALLATION), Err(Error::Size));
    assert_eq!(
        Draft::decode(&bytes, FOREIGN),
        Err(Error::WrongInstallation)
    );
    for (offset, replacement, error) in [
        (0, 0, Error::Format),
        (8, 2, Error::Format),
        (9, 3, Error::Preference),
        (10, 3, Error::Preference),
        (11, 1, Error::Format),
        (32, 0, Error::Revision),
        (9, 0, Error::EmptyDraft),
    ] {
        let mut corrupt = bytes;
        corrupt[offset] = replacement;
        assert_eq!(Draft::decode(&corrupt, INSTALLATION), Err(error));
    }
    let prior = Draft::new(INSTALLATION, NonZeroU64::MAX, PARTIAL).unwrap();
    assert!(matches!(
        Pending::prepare(FOREIGN, Some(prior), COMPLETE),
        Err(Error::WrongInstallation)
    ));
    assert!(matches!(
        Pending::prepare(INSTALLATION, Some(prior), COMPLETE),
        Err(Error::Revision)
    ));
}

#[test]
fn rejects_stale_writers_and_reloads_an_uncertain_publication() {
    let mut stored = None;
    let first = Pending::prepare(INSTALLATION, None, PARTIAL)
        .unwrap()
        .persist(|expected, bytes| provider(&mut stored, expected, bytes))
        .unwrap();
    assert_eq!(
        Pending::prepare(INSTALLATION, None, COMPLETE)
            .unwrap()
            .persist(|expected, bytes| provider(&mut stored, expected, bytes)),
        Err(PersistError::Conflict)
    );
    let winner = Pending::prepare(INSTALLATION, Some(first), COMPLETE).unwrap();
    let stale = Pending::prepare(INSTALLATION, Some(first), PARTIAL).unwrap();
    assert_eq!(
        winner.persist(|expected, bytes| {
            provider(&mut stored, expected, bytes)?;
            Err(PersistError::Uncertain)
        }),
        Err(PersistError::Uncertain)
    );
    assert_eq!(
        stale.persist(|expected, bytes| provider(&mut stored, expected, bytes)),
        Err(PersistError::Conflict)
    );
    let reloaded = Draft::decode(&stored.unwrap(), INSTALLATION).unwrap();
    assert_eq!(reloaded.preferences(), COMPLETE);
    assert_eq!(reloaded.revision().get(), 2);
}
