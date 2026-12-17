use super::*;

fn source(raw: u64) -> SourceId {
    SourceId::new(NonZeroU64::new(raw).unwrap())
}

#[test]
fn quotas_preserve_other_sources_and_dismissal_recovers_capacity() {
    let mut inbox = Inbox::new();
    inbox.set_screen(Screen::Unlocked);
    let first = inbox.post(source(1), "First notice", "").unwrap();
    let sibling = inbox.post(source(2), "Sibling notice", "").unwrap();
    inbox.post(source(1), "Second notice", "").unwrap();
    inbox.post(source(1), "Third notice", "").unwrap();
    let before_count = inbox.rows().count();
    assert_eq!(inbox.post(source(1), "Flood", ""), Err(Error::SourceQuota));
    assert_eq!(inbox.rows().count(), before_count);
    assert!(inbox.dismiss(first));
    assert!(!inbox.dismiss(first));
    let newest = inbox.post(source(1), "Accepted again", "").unwrap();
    assert_ne!(newest, first);
    assert!(
        inbox
            .rows()
            .any(|row| matches!(row, Row::Notice(notice) if notice.id == sibling))
    );
    assert!(matches!(inbox.rows().next(), Some(Row::Notice(view)) if view.id == newest));

    for index in before_count..INBOX_CAPACITY {
        inbox
            .post(source(index as u64 + 3), "Another source", "")
            .unwrap();
    }
    assert_eq!(
        inbox.post(source(100), "Over capacity", ""),
        Err(Error::Capacity)
    );
    assert!(inbox.toast(sibling).is_some());
    inbox.dismiss_all();
    assert!(inbox.rows().next().is_none());
    assert_ne!(inbox.post(source(2), "After clear", "").unwrap(), sibling);
}

#[test]
fn lock_and_dnd_recheck_presentation_without_destroying_history() {
    let mut inbox = Inbox::new();
    let id = inbox
        .post(source(5), "Private title", "Private body")
        .unwrap();
    assert_eq!(inbox.rows().next(), None);
    assert_eq!(inbox.toast(id), None);
    inbox.set_screen(Screen::LockedRedacted);
    assert!(inbox.rows().eq([Row::Redacted]));
    assert_eq!(inbox.toast(id), None);

    inbox.set_screen(Screen::Unlocked);
    inbox.set_do_not_disturb(true);
    let late = inbox.post(source(6), "Queued during DND", "").unwrap();
    assert_eq!(inbox.toast(id), None);
    assert_eq!(inbox.toast(late), None);
    assert_eq!(inbox.rows().count(), 2);
    inbox.set_do_not_disturb(false);
    assert_eq!(
        inbox.toast(id),
        Some(NoticeView {
            id,
            source: source(5),
            title: "Private title",
            body: "Private body",
        })
    );
    inbox.set_screen(Screen::LockedHidden);
    assert_eq!(inbox.toast(id), None);
    assert!(inbox.rows().next().is_none());
    inbox.set_screen(Screen::Unlocked);
    assert!(inbox.dismiss(id));
    assert_eq!(inbox.toast(id), None);
    assert!(inbox.toast(late).is_some());
}

#[test]
fn validates_text_by_utf8_bytes_and_preserves_monotonic_identity() {
    let mut inbox = Inbox::new();
    inbox.set_screen(Screen::Unlocked);
    for (title, body) in [
        ("", ""),
        ("   ", "Valid body"),
        ("Valid title", "Embedded\tcontrol"),
        ("Direction \u{202e}", "Valid body"),
        ("Valid title", "Direction \u{2066}"),
    ] {
        assert_eq!(inbox.post(source(1), title, body), Err(Error::Text));
    }
    let unicode =
        core::array::from_fn::<_, { MAX_TITLE_BYTES + 2 }, _>(|index| [0xc3, 0xa9][index % 2]);
    assert_eq!(
        inbox.post(source(1), core::str::from_utf8(&unicode).unwrap(), ""),
        Err(Error::Text)
    );
    let long_title = [b't'; MAX_TITLE_BYTES + 1];
    let long_body = [b'b'; MAX_BODY_BYTES + 1];
    let title = core::str::from_utf8(&long_title).unwrap();
    let body = core::str::from_utf8(&long_body).unwrap();
    assert_eq!(inbox.post(source(1), title, ""), Err(Error::Text));
    assert_eq!(inbox.post(source(1), "Title", body), Err(Error::Text));
    assert!(inbox.rows().next().is_none());
    assert_eq!(
        inbox.post(
            source(1),
            &title[..MAX_TITLE_BYTES],
            &body[..MAX_BODY_BYTES]
        ),
        Ok(NoticeId(1))
    );

    inbox.next_id = Some(u64::MAX);
    let last = inbox
        .post(source(2), "Unicode \u{e9}", "Valid body")
        .unwrap();
    assert_eq!(last, NoticeId(u64::MAX));
    assert_eq!(
        inbox.post(source(2), "No ID available", ""),
        Err(Error::IdentityExhausted)
    );
    assert!(inbox.dismiss(last));
    assert_eq!(
        inbox.post(source(2), "Never reuse", ""),
        Err(Error::IdentityExhausted)
    );
    assert_eq!(inbox.rows().count(), 1);
}
