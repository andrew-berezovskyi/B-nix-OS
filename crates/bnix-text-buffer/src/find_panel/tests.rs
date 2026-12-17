use super::*;

#[test]
fn follows_panel_focus_and_ignores_edits_outside_the_query_field() {
    let mut panel = FindPanel::default();
    let mut document = Document::<8>::open(b"open").unwrap();
    assert_eq!(panel.step_focus(Direction::Later), None);
    assert_eq!(panel.activate(&mut document), Outcome::Inactive);
    panel.open();
    assert_eq!(panel.activate(&mut document), Outcome::EmptyQuery);
    assert!(!panel.is_enabled(Control::Next));
    assert!(!panel.set_focus(Control::Next));
    assert_eq!(panel.step_focus(Direction::Later), Some(Control::Close));
    assert_eq!(
        panel.edit_query(QueryEdit::Insert("x")),
        Err(QueryError::FieldNotFocused)
    );
    assert_eq!(panel.activate(&mut document), Outcome::Dismissed);
    panel.open();
    panel.edit_query(QueryEdit::Insert("open")).unwrap();
    assert_eq!(panel.step_focus(Direction::Later), Some(Control::Previous));
    assert_eq!(panel.step_focus(Direction::Later), Some(Control::Next));
    assert_eq!(panel.step_focus(Direction::Later), Some(Control::Close));
    assert_eq!(panel.step_focus(Direction::Earlier), Some(Control::Next));
    panel.close();
    panel.open();
    assert_eq!(panel.focused(), Some(Control::Query));
    assert_eq!(panel.query(), "open");
}

#[test]
fn selects_next_previous_and_wrapped_matches_in_live_document() {
    let mut panel = FindPanel::default();
    let original = "a\u{1f642} b\u{1f642}";
    let mut document = Document::<16>::open(original.as_bytes()).unwrap();
    panel.open();
    panel.edit_query(QueryEdit::Replace("\u{1f642}")).unwrap();
    for (range, wrapped) in [(1..5, false), (7..11, false), (1..5, true)] {
        assert_eq!(
            panel.activate(&mut document),
            Outcome::Match(FindMatch {
                range: range.clone(),
                wrapped
            })
        );
        assert_eq!(document.buffer().selection().range(), range);
    }
    assert!(panel.set_focus(Control::Previous));
    assert_eq!(
        panel.activate(&mut document),
        Outcome::Match(FindMatch {
            range: 7..11,
            wrapped: true
        })
    );
    assert!(!document.needs_save());
    assert_eq!(document.saved_bytes(), Some(original.as_bytes()));

    document.buffer_mut().replace(0..11, "edited").unwrap();
    let selection = document.buffer().selection();
    assert_eq!(panel.activate(&mut document), Outcome::NoMatch);
    assert_eq!(document.buffer().selection(), selection);
    assert_eq!(document.saved_bytes(), Some(original.as_bytes()));
    assert!(document.needs_save());
}

#[test]
fn edits_query_by_scalar_and_rejects_oversized_changes_atomically() {
    let mut panel = FindPanel::default();
    panel.open();
    panel.edit_query(QueryEdit::Insert("a\u{1f642}z")).unwrap();
    panel
        .edit_query(QueryEdit::Move(Direction::Earlier))
        .unwrap();
    panel
        .edit_query(QueryEdit::Delete(Direction::Earlier))
        .unwrap();
    assert_eq!(panel.query(), "az");
    assert_eq!(panel.query_selection().cursor, 1);
    let exact = "q".repeat(MAX_QUERY_BYTES);
    assert_eq!(
        panel.edit_query(QueryEdit::Insert(&exact)),
        Err(QueryError::Buffer(Error::Capacity))
    );
    assert_eq!(panel.query(), "az");
    assert_eq!(panel.query_selection().cursor, 1);
    panel.edit_query(QueryEdit::Replace(&exact)).unwrap();
    assert_eq!(panel.query(), exact);
    assert_eq!(panel.query_selection().cursor, MAX_QUERY_BYTES);
}
