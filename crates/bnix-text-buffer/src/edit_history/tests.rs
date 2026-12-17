use super::*;
use crate::{Direction, Error, Selection, document::SaveOutcome};

#[test]
fn replays_exact_utf8_and_oriented_selections_across_saves() {
    let mut history = EditHistory::<16, 3>::default();
    let original = "a\u{1f680}\u{457}\nZ";
    let revised = "a\u{03b2}\nZ";
    let mut document = Document::open(original.as_bytes()).unwrap();
    let before = Selection {
        anchor: 7,
        cursor: 1,
    };
    let after = Selection {
        anchor: 3,
        cursor: 3,
    };
    document.buffer_mut().set_selection(before).unwrap();
    assert_eq!(
        history.transact(&mut document, |buffer| buffer.paste("\u{03b2}".as_bytes())),
        Ok(true)
    );
    assert_eq!(document.buffer().selection(), after);
    document.buffer_mut().move_cursor(Direction::Earlier, false);
    assert_eq!(history.undo(&mut document), Ok(true));
    assert_eq!(document.buffer().text(), original);
    assert_eq!(document.buffer().selection(), before);
    assert!(!document.needs_save());

    assert_eq!(history.redo(&mut document), Ok(true));
    assert_eq!(document.buffer().text(), revised);
    assert_eq!(document.buffer().selection(), after);
    let result: Result<_, ()> = document.save(|bytes| {
        assert_eq!(bytes, revised.as_bytes());
        Ok(())
    });
    assert_eq!(result, Ok(SaveOutcome::Saved));
    assert_eq!(history.undo(&mut document), Ok(true));
    assert_eq!(document.saved_bytes(), Some(revised.as_bytes()));
    assert!(document.needs_save());
    assert_eq!(history.redo(&mut document), Ok(true));
    assert!(!document.needs_save());
}

#[test]
fn failed_compound_transaction_and_noop_are_atomic_and_keep_redo() {
    let mut history = EditHistory::<8, 2>::default();
    let mut document = Document::open(b"a").unwrap();
    history
        .transact(&mut document, |buffer| buffer.replace(1..1, "b"))
        .unwrap();
    history.undo(&mut document).unwrap();
    let selection = document.buffer().selection();
    let changed = history.transact(&mut document, |buffer| {
        buffer.replace(1..1, "x")?;
        buffer.paste(b"too long")
    });
    assert_eq!(changed, Err(Error::Capacity));
    assert_eq!(document.buffer().text(), "a");
    assert_eq!(document.buffer().selection(), selection);
    assert!(!document.needs_save());
    assert!(history.can_redo());

    assert_eq!(
        history.transact(&mut document, |buffer| {
            buffer.move_cursor(Direction::Later, false);
            Ok::<_, ()>(())
        }),
        Ok(false)
    );
    assert!(history.can_redo());
    assert_eq!(
        history.transact(&mut document, |buffer| buffer.paste(b"c")),
        Ok(true)
    );
    assert_eq!(document.buffer().text(), "ac");
    assert!(!history.can_redo());
    assert_eq!(history.redo(&mut document), Ok(false));
}

#[test]
fn evicts_only_the_oldest_edit_and_supports_disabled_history() {
    let mut history = EditHistory::<4, 2>::default();
    let mut document = Document::open(b"").unwrap();
    for byte in [b"a", b"b", b"c"] {
        history
            .transact(&mut document, |buffer| buffer.paste(byte))
            .unwrap();
    }
    assert!(history.can_undo());
    assert_eq!(history.undo(&mut document), Ok(true));
    assert_eq!(document.buffer().text(), "ab");
    assert_eq!(history.undo(&mut document), Ok(true));
    assert_eq!(document.buffer().text(), "a");
    assert_eq!(history.undo(&mut document), Ok(false));
    assert_eq!(history.redo(&mut document), Ok(true));
    assert_eq!(history.redo(&mut document), Ok(true));
    assert_eq!(document.buffer().text(), "abc");
    let mut history = EditHistory::<4, 0>::default();
    assert_eq!(
        history.transact(&mut document, |buffer| buffer.paste(b"d")),
        Ok(true)
    );
    assert_eq!(document.buffer().text(), "abcd");
    assert!(!history.can_undo());
    assert_eq!(history.undo(&mut document), Ok(false));
    assert_eq!(history.redo(&mut document), Ok(false));
}

#[test]
fn divergent_text_refuses_replay_and_successful_edit_starts_fresh() {
    let mut history = EditHistory::<8, 3>::default();
    let mut document = Document::open(b"a").unwrap();
    history
        .transact(&mut document, |buffer| buffer.replace(1..1, "b"))
        .unwrap();
    document.buffer_mut().replace(0..1, "x").unwrap();
    assert_eq!(history.undo(&mut document), Err(Diverged));
    assert_eq!(document.buffer().text(), "xb");
    assert!(history.can_undo());
    history
        .transact(&mut document, |buffer| buffer.replace(1..2, "z"))
        .unwrap();
    assert_eq!(history.undo(&mut document), Ok(true));
    assert_eq!(document.buffer().text(), "xb");
    assert_eq!(history.undo(&mut document), Ok(false));
    document.buffer_mut().replace(1..2, "y").unwrap();
    assert_eq!(history.redo(&mut document), Err(Diverged));
    assert_eq!(document.buffer().text(), "xy");
    assert!(history.can_redo());
    history.clear();
    assert_eq!(history.redo(&mut document), Ok(false));
}
