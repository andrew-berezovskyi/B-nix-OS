use bnix_text_buffer::{
    Direction, Selection, TextBuffer,
    document::{Document, SaveOutcome},
    edit_history::EditHistory,
    find_panel::{Control, FindPanel, Outcome, QueryEdit},
};
use bnix_ui_focus::{
    ModalId, confirmation::Effect as ConfirmationEffect, dialog::Key as DialogKey,
};
use bnix_ui_theme::tokens;

use crate::desktop_preview::EditText;

use super::{
    super::{EditorMotion, Event},
    Ui, t,
};

mod restore_prompt;
use restore_prompt::RestorePrompt;

const CAPACITY: usize = 4096;
const HISTORY_STEPS: usize = 8;
const UNDO: u8 = 10;
const REDO: u8 = 11;
const LINES: usize = 7;
const COLUMNS: usize = 28;
const TOOLBAR_WIDTH: u32 = 144;
const TOOLBAR_LABELS: [(u8, &str, &str); 6] = [
    (
        1,
        "Save session",
        "\u{417}\u{431}\u{435}\u{440}\u{435}\u{433}\u{442}\u{438}",
    ),
    (
        2,
        "Restore",
        "\u{412}\u{456}\u{434}\u{43d}\u{43e}\u{432}\u{438}\u{442}\u{438}",
    ),
    (3, "Left", "\u{412}\u{43b}\u{456}\u{432}\u{43e}"),
    (4, "Right", "\u{412}\u{43f}\u{440}\u{430}\u{432}\u{43e}"),
    (
        UNDO,
        "Undo",
        "\u{421}\u{43a}\u{430}\u{441}\u{443}\u{432}\u{430}\u{442}\u{438}",
    ),
    (
        REDO,
        "Redo",
        "\u{41f}\u{43e}\u{432}\u{442}\u{43e}\u{440}\u{438}\u{442}\u{438}",
    ),
];

fn logical_position(prefix: &str) -> (usize, usize) {
    let row = prefix.bytes().filter(|&byte| byte == b'\n').count();
    let column = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count();
    (row, column)
}

fn logical_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split('\n').scan(0, |offset, line| {
        let start = *offset;
        *offset += line.len() + 1;
        Some((start, line))
    })
}

pub(super) struct Editor {
    document: Document<CAPACITY>,
    history: EditHistory<CAPACITY, HISTORY_STEPS>,
    find: FindPanel,
    find_result: Outcome,
    query_rejected: bool,
    vertical_column: Option<usize>,
    restore: Option<RestorePrompt>,
    restore_ids: u64,
    locale_uk: bool,
    status: (&'static str, &'static str),
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            document: Document::new(TextBuffer::default()),
            history: EditHistory::default(),
            find: FindPanel::default(),
            find_result: Outcome::Inactive,
            query_rejected: false,
            vertical_column: None,
            restore: None,
            restore_ids: 1,
            locale_uk: false,
            status: (
                "Type to edit",
                "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{442}\u{435}\u{43a}\u{441}\u{442}",
            ),
        }
    }
}

impl Editor {
    pub(super) fn select(&mut self, anchor: usize, cursor: usize) -> bool {
        if self.restore_open() {
            return false;
        }
        let selection = Selection { anchor, cursor };
        let was_find = self.find_open();
        let buffer = self.document.buffer_mut();
        let previous = buffer.selection();
        if buffer.set_grapheme_selection(selection).is_err() {
            return false;
        }
        let changed = buffer.selection() != previous;
        self.vertical_column = None;
        self.find.close();
        changed || was_find
    }

    #[cfg(test)]
    pub(super) fn contents(&self) -> (&str, Selection) {
        (
            self.document.buffer().text(),
            self.document.buffer().selection(),
        )
    }

    pub(super) fn text(&mut self, input: &str) {
        let edited = self.history.transact(&mut self.document, |buffer| {
            let mut start = 0;
            for (offset, scalar) in input.char_indices() {
                if !scalar.is_control() || matches!(scalar, '\n' | '\t') {
                    continue;
                }
                if start < offset {
                    buffer.paste_graphemes(&input.as_bytes()[start..offset])?;
                }
                if scalar == '\u{8}' {
                    buffer.delete_grapheme(Direction::Earlier);
                }
                start = offset + scalar.len_utf8();
            }
            if start < input.len() {
                buffer.paste_graphemes(&input.as_bytes()[start..])?;
            }
            Ok::<(), bnix_text_buffer::Error>(())
        });
        self.status = match edited {
            Ok(_) => (
                "Editing",
                "\u{420}\u{435}\u{434}\u{430}\u{433}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}",
            ),
            Err(_) => (
                "Document capacity reached (4096 bytes)",
                "\u{41b}\u{456}\u{43c}\u{456}\u{442} \u{434}\u{43e}\u{43a}\u{443}\u{43c}\u{435}\u{43d}\u{442}\u{430}: 4096 \u{431}\u{430}\u{439}\u{442}\u{456}\u{432}",
            ),
        };
    }

    fn replay_edit(&mut self, redo: bool) {
        if self.find_open() {
            return;
        }
        let result = if redo {
            self.history.redo(&mut self.document)
        } else {
            self.history.undo(&mut self.document)
        };
        self.status = match (redo, result) {
            (false, Ok(true)) => (
                "Edit undone",
                "\u{414}\u{456}\u{44e} \u{441}\u{43a}\u{430}\u{441}\u{43e}\u{432}\u{430}\u{43d}\u{43e}",
            ),
            (true, Ok(true)) => (
                "Edit redone",
                "\u{414}\u{456}\u{44e} \u{43f}\u{43e}\u{432}\u{442}\u{43e}\u{440}\u{435}\u{43d}\u{43e}",
            ),
            (false, Ok(false)) => (
                "Nothing to undo",
                "\u{41d}\u{435}\u{43c}\u{430}\u{454} \u{434}\u{456}\u{439} \u{434}\u{43b}\u{44f} \u{441}\u{43a}\u{430}\u{441}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}",
            ),
            (true, Ok(false)) => (
                "Nothing to redo",
                "\u{41d}\u{435}\u{43c}\u{430}\u{454} \u{434}\u{456}\u{439} \u{434}\u{43b}\u{44f} \u{43f}\u{43e}\u{432}\u{442}\u{43e}\u{440}\u{435}\u{43d}\u{43d}\u{44f}",
            ),
            (_, Err(_)) => (
                "Edit history is out of date",
                "\u{406}\u{441}\u{442}\u{43e}\u{440}\u{456}\u{44f} \u{437}\u{43c}\u{456}\u{43d} \u{437}\u{430}\u{441}\u{442}\u{430}\u{440}\u{456}\u{43b}\u{430}",
            ),
        };
    }

    pub(super) fn activate(&mut self, action: u8) {
        if let Some(prompt) = &mut self.restore {
            let effect = prompt.activate(action, &self.document);
            self.finish_restore_prompt(effect);
            return;
        }
        self.vertical_column = None;
        match action {
            UNDO => self.replay_edit(false),
            REDO => self.replay_edit(true),
            5 => {
                self.find.open();
                self.find_result = Outcome::Inactive;
                self.query_rejected = false;
            }
            6 => {
                self.find.set_focus(Control::Query);
            }
            7..=9 => {
                let control =
                    [Control::Previous, Control::Next, Control::Close][usize::from(action - 7)];
                if self.find.set_focus(control) {
                    self.query_rejected = false;
                    self.find_result = self.find.activate(&mut self.document);
                }
            }
            // The in-memory snapshot is the actual destination for this host session.
            1 => {
                let saved: Result<_, core::convert::Infallible> = self.document.save(|_| Ok(()));
                self.status = match saved.unwrap() {
                    SaveOutcome::Saved => (
                        "Saved in this preview session",
                        "\u{417}\u{431}\u{435}\u{440}\u{435}\u{436}\u{435}\u{43d}\u{43e} \u{432} \u{446}\u{44c}\u{43e}\u{43c}\u{443} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{456}",
                    ),
                    SaveOutcome::Unchanged => (
                        "Session snapshot is current",
                        "\u{41a}\u{43e}\u{43f}\u{456}\u{44f} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{443} \u{430}\u{43a}\u{442}\u{443}\u{430}\u{43b}\u{44c}\u{43d}\u{430}",
                    ),
                };
            }
            2 if self.document.saved_bytes().is_some() && self.document.needs_save() => {
                self.restore =
                    RestorePrompt::new(&mut self.restore_ids, &self.document, self.locale_uk);
            }
            2 => self.restore_session(),
            3 => self
                .document
                .buffer_mut()
                .move_grapheme(Direction::Earlier, false),
            4 => self
                .document
                .buffer_mut()
                .move_grapheme(Direction::Later, false),
            _ => {}
        }
    }

    fn restore_session(&mut self) {
        self.status = if self.document.restore_saved() {
            self.history.clear();
            (
                "Restored session snapshot",
                "\u{41a}\u{43e}\u{43f}\u{456}\u{44e} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{443} \u{432}\u{456}\u{434}\u{43d}\u{43e}\u{432}\u{43b}\u{435}\u{43d}\u{43e}",
            )
        } else {
            (
                "Save a session snapshot first",
                "\u{421}\u{43f}\u{43e}\u{447}\u{430}\u{442}\u{43a}\u{443} \u{437}\u{431}\u{435}\u{440}\u{435}\u{436}\u{456}\u{442}\u{44c} \u{43a}\u{43e}\u{43f}\u{456}\u{44e}",
            )
        }
    }

    fn finish_restore_prompt(&mut self, effect: ConfirmationEffect<ModalId>) {
        match effect {
            ConfirmationEffect::Confirmed(_) => {
                self.restore = None;
                self.restore_session();
            }
            ConfirmationEffect::Cancelled | ConfirmationEffect::TargetChanged => {
                self.restore = None;
            }
            ConfirmationEffect::None | ConfirmationEffect::FocusChanged(_) => {}
        }
    }

    pub(super) fn restore_open(&self) -> bool {
        self.restore.is_some()
    }

    pub(super) fn dismiss_restore(&mut self) -> bool {
        self.restore.take().is_some()
    }

    pub(super) fn set_locale(&mut self, uk: bool) {
        if self.locale_uk != uk {
            self.dismiss_restore();
            self.locale_uk = uk;
        }
    }

    pub(super) fn find_open(&self) -> bool {
        self.find.focused().is_some()
    }

    pub(super) fn key(&mut self, event: Event<'_>) -> bool {
        if let Some(prompt) = &mut self.restore {
            let key = match event {
                Event::FocusTab { backward: false } => DialogKey::Tab,
                Event::FocusTab { backward: true } => DialogKey::BackTab,
                Event::Enter => DialogKey::Enter,
                Event::Escape => DialogKey::Escape,
                _ => return false,
            };
            let effect = prompt.key(key, &self.document);
            self.finish_restore_prompt(effect);
            return true;
        }
        if let Event::EditorMotion {
            motion: motion @ (EditorMotion::LineUp | EditorMotion::LineDown),
            extend,
        } = event
        {
            if self.find_open() {
                return false;
            }
            self.move_vertical(matches!(motion, EditorMotion::LineUp), extend);
            return true;
        }
        if !self.find_open() {
            self.vertical_column = None;
            match event {
                Event::Text(text) => self.text(text),
                Event::Enter => self.text("\n"),
                Event::Backspace => self.text("\u{8}"),
                Event::EditorMotion { motion, extend } => self.move_document_cursor(motion, extend),
                Event::EditorHistory { redo } => self.replay_edit(redo),
                _ => return false,
            }
            return true;
        }
        if let Event::FocusTab { backward } = event {
            self.find.step_focus(if backward {
                Direction::Earlier
            } else {
                Direction::Later
            });
            return true;
        }
        self.query_rejected = false;
        match event {
            Event::Escape => self.find.close(),
            Event::Enter => self.find_result = self.find.activate(&mut self.document),
            Event::UpKey => {
                self.find_result = self.find.find(&mut self.document, Direction::Earlier)
            }
            Event::DownKey => {
                self.find_result = self.find.find(&mut self.document, Direction::Later)
            }
            Event::Text(text) => self.edit_query(QueryEdit::Insert(text)),
            Event::Backspace => self.edit_query(QueryEdit::Delete(Direction::Earlier)),
            Event::EditorMotion {
                motion: EditorMotion::GraphemeLeft,
                extend: false,
            } => {
                self.edit_query(QueryEdit::Move(Direction::Earlier));
            }
            Event::EditorMotion {
                motion: EditorMotion::GraphemeRight,
                extend: false,
            } => {
                self.edit_query(QueryEdit::Move(Direction::Later));
            }
            _ => return false,
        }
        true
    }

    fn move_document_cursor(&mut self, motion: EditorMotion, extend: bool) {
        let buffer = self.document.buffer_mut();
        match motion {
            EditorMotion::GraphemeLeft => buffer.move_grapheme(Direction::Earlier, extend),
            EditorMotion::GraphemeRight => buffer.move_grapheme(Direction::Later, extend),
            EditorMotion::LineStart => buffer.move_to_line_edge(Direction::Earlier, extend),
            EditorMotion::LineEnd => buffer.move_to_line_edge(Direction::Later, extend),
            EditorMotion::WordLeft => buffer.move_word(Direction::Earlier, extend),
            EditorMotion::WordRight => buffer.move_word(Direction::Later, extend),
            EditorMotion::LineUp | EditorMotion::LineDown => {
                unreachable!("vertical motion is handled before horizontal motion")
            }
        }
    }

    fn move_vertical(&mut self, up: bool, extend: bool) {
        self.document.buffer_mut().move_grapheme_line(
            if up {
                Direction::Earlier
            } else {
                Direction::Later
            },
            extend,
            &mut self.vertical_column,
        );
    }

    fn edit_query(&mut self, edit: QueryEdit<'_>) {
        if self.find.focused() == Some(Control::Query) {
            self.find_result = Outcome::Inactive;
            self.query_rejected = self.find.edit_query(edit).is_err();
        }
    }

    fn draw_find(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let uk = ui.locale_uk();
        let theme = ui.theme();
        let query = self.find.query();
        let selection = self.find.query_selection();
        let focused = self.find.focused() == Some(Control::Query);
        let column = query[..selection.cursor].chars().count();
        let start = query
            .char_indices()
            .nth(column.saturating_sub(12))
            .map_or(0, |(offset, _)| offset);
        let run = if query.is_empty() && !focused {
            EditText {
                text: t(
                    uk,
                    "Find in document",
                    "\u{41f}\u{43e}\u{448}\u{443}\u{43a} \u{443} \u{434}\u{43e}\u{43a}\u{443}\u{43c}\u{435}\u{43d}\u{442}\u{456}",
                ),
                selection: 0..0,
                caret: None,
            }
        } else {
            EditText {
                text: &query[start..],
                selection: 0..0,
                caret: focused.then_some(selection.cursor - start),
            }
        };
        ui.edit_field(run, (20, 43, 300), 6)?;
        for (x, label, action, control) in [
            (
                20,
                t(uk, "Previous", "\u{41d}\u{430}\u{437}\u{430}\u{434}"),
                7,
                Control::Previous,
            ),
            (
                122,
                t(uk, "Next", "\u{414}\u{430}\u{43b}\u{456}"),
                8,
                Control::Next,
            ),
            (
                224,
                t(
                    uk,
                    "Close",
                    "\u{417}\u{430}\u{43a}\u{440}\u{438}\u{442}\u{438}",
                ),
                9,
                Control::Close,
            ),
        ] {
            if self.find.is_enabled(control) {
                ui.button(
                    label,
                    x,
                    81,
                    94,
                    action,
                    self.find.focused() == Some(control),
                )?;
            }
        }
        let message = if self.query_rejected {
            t(
                uk,
                "Query exceeds 256 bytes",
                "\u{417}\u{430}\u{43f}\u{438}\u{442} \u{43f}\u{435}\u{440}\u{435}\u{432}\u{438}\u{449}\u{443}\u{454} 256 \u{431}\u{430}\u{439}\u{442}\u{456}\u{432}",
            )
        } else {
            match &self.find_result {
                Outcome::Inactive | Outcome::Dismissed => t(
                    uk,
                    "Enter to find  /  Esc to close",
                    "Enter: \u{43f}\u{43e}\u{448}\u{443}\u{43a}  /  Esc: \u{437}\u{430}\u{43a}\u{440}\u{438}\u{442}\u{438}",
                ),
                Outcome::EmptyQuery => t(
                    uk,
                    "Enter a search query",
                    "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{437}\u{430}\u{43f}\u{438}\u{442}",
                ),
                Outcome::NoMatch => t(
                    uk,
                    "No matches",
                    "\u{417}\u{431}\u{456}\u{433}\u{456}\u{432} \u{43d}\u{435}\u{43c}\u{430}\u{454}",
                ),
                Outcome::Match(found) if found.wrapped => t(
                    uk,
                    "Match selected (wrapped)",
                    "\u{417}\u{431}\u{456}\u{433} \u{43f}\u{456}\u{441}\u{43b}\u{44f} \u{43f}\u{435}\u{440}\u{435}\u{445}\u{43e}\u{434}\u{443} \u{447}\u{435}\u{440}\u{435}\u{437} \u{43a}\u{440}\u{430}\u{439}",
                ),
                Outcome::Match(_) => t(
                    uk,
                    "Match selected",
                    "\u{417}\u{431}\u{456}\u{433} \u{432}\u{438}\u{434}\u{456}\u{43b}\u{435}\u{43d}\u{43e}",
                ),
            }
        };
        ui.text(message, 20, 119, 300, tokens::CAPTION, theme.secondary_text)
    }

    pub(super) fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        if let Some(prompt) = &self.restore {
            return prompt.draw(ui);
        }
        let theme = ui.theme();
        let uk = ui.locale_uk();
        let buffer = self.document.buffer();
        let before = &buffer.text()[..buffer.selection().cursor];
        let (current_line, column) = logical_position(before);
        let open = self.find.focused().is_some();
        let (top, lines) = if open { (145, 3) } else { (52, LINES) };
        let first = current_line.saturating_sub(lines - 1);
        let selection = buffer.selection().range();
        ui.text(
            t(uk, "Untitled  /  Session storage", "\u{411}\u{435}\u{437} \u{43d}\u{430}\u{437}\u{432}\u{438}  /  \u{41a}\u{43e}\u{43f}\u{456}\u{44f} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{443}"),
            20,
            16,
            290,
            tokens::BODY,
            theme.text,
        )?;
        if open {
            self.draw_find(ui)?;
        } else {
            ui.button(
                t(uk, "Find", "\u{41f}\u{43e}\u{448}\u{443}\u{43a}"),
                244,
                9,
                76,
                5,
                false,
            )?;
        }
        for (line, (offset, text)) in logical_lines(buffer.text())
            .enumerate()
            .skip(first)
            .take(lines)
        {
            let first_column = if line == current_line {
                column.saturating_sub(COLUMNS - 1)
            } else {
                0
            };
            let start = text
                .char_indices()
                .nth(first_column)
                .map_or(text.len(), |(offset, _)| offset);
            let input = &text[start..];
            let absolute = offset + start;
            let y = top + (line - first) as u32 * 22;
            let clamp = |byte: usize| byte.saturating_sub(absolute).min(input.len());
            let cursor = buffer.selection().cursor;
            let caret = if !open && selection.is_empty() && line == current_line {
                Some(clamp(cursor))
            } else {
                None
            };
            ui.text(
                &format!("{:>4}", line + 1),
                20,
                y,
                44,
                tokens::CODE,
                theme.text,
            )?;
            ui.edit_text(
                EditText {
                    text: input,
                    selection: clamp(selection.start)..clamp(selection.end),
                    caret,
                },
                (72, y, 248),
                tokens::CODE,
                Some(absolute),
            )?;
        }
        let detail = if self.document.needs_save() {
            t(
                uk,
                "Unsaved",
                "\u{41d}\u{435} \u{437}\u{431}\u{435}\u{440}\u{435}\u{436}\u{435}\u{43d}\u{43e}",
            )
        } else {
            t(
                uk,
                "Saved in session",
                "\u{417}\u{431}\u{435}\u{440}\u{435}\u{436}\u{435}\u{43d}\u{43e} \u{432} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{456}",
            )
        };
        ui.text(
            &format!(
                "{detail}  /  {} {}, {} {}",
                t(uk, "Line", "\u{420}\u{44f}\u{434}\u{43e}\u{43a}"),
                current_line + 1,
                t(
                    uk,
                    "column",
                    "\u{43f}\u{43e}\u{437}\u{438}\u{446}\u{456}\u{44f}"
                ),
                column + 1
            ),
            20,
            211,
            296,
            tokens::CAPTION,
            theme.secondary_text,
        )?;
        ui.text(
            t(uk, self.status.0, self.status.1),
            20,
            234,
            300,
            tokens::CAPTION,
            theme.secondary_text,
        )?;
        if open {
            return Ok(());
        }
        for (index, (action, english, ukrainian)) in TOOLBAR_LABELS.into_iter().enumerate() {
            let index = index as u32;
            let x = 20 + (index % 2) * (TOOLBAR_WIDTH + 12);
            let y = 268 + (index / 2) * 40;
            ui.button(
                t(uk, english, ukrainian),
                x,
                y,
                TOOLBAR_WIDTH,
                action,
                action == 1,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backspace_and_history_keep_an_extended_grapheme_together() {
        let mut editor = Editor::default();
        let cluster = "\u{456}\u{308}";
        editor.text(cluster);
        editor.text("\u{8}");
        assert_eq!(editor.contents().0, "");
        editor.replay_edit(false);
        assert_eq!(editor.contents().0, cluster);
        assert!(editor.key(Event::EditorMotion {
            motion: EditorMotion::GraphemeLeft,
            extend: true,
        }));
        assert_eq!(
            editor.contents().1,
            Selection {
                anchor: cluster.len(),
                cursor: 0
            }
        );
        assert!(editor.select(2, 2));
        assert_eq!(editor.contents().1, Selection::default());
    }

    #[test]
    fn editor_and_find_snap_the_caret_after_a_grapheme_join() {
        let mut editor = Editor::default();
        editor.text("\u{1f1e6}");
        assert!(editor.select(0, 0));
        editor.text("\u{1f1fa}");
        assert_eq!(editor.contents().1.cursor, 8);
        editor.text("!");
        assert_eq!(editor.contents().0, "\u{1f1fa}\u{1f1e6}!");

        let mut editor = Editor::default();
        editor.text("\u{1f1e6}");
        assert!(editor.select(0, 0));
        let paste = format!("{}\u{1f1fa}!", "a".repeat(60));
        assert!(editor.key(Event::Text(&paste)));
        assert_eq!(editor.contents().0, format!("{paste}\u{1f1e6}"));
        editor.replay_edit(false);
        assert_eq!(editor.contents().0, "\u{1f1e6}");

        editor.activate(5);
        assert!(editor.key(Event::Text("\u{456}\u{308}")));
        assert!(editor.key(Event::EditorMotion {
            motion: EditorMotion::GraphemeLeft,
            extend: false,
        }));
        assert_eq!(editor.find.query_selection(), Selection::default());
        assert_eq!(editor.find.query(), "\u{456}\u{308}");
    }

    #[test]
    fn vertical_motion_holds_column_across_short_crlf_and_combining_lines() {
        let mut editor = Editor::default();
        let line1 = "a\u{456}\u{308}Xb";
        let line3 = "ab\u{456}\u{308}Zq";
        let text = format!("{line1}\nq\r\n{line3}\n");
        editor
            .document
            .buffer_mut()
            .paste_graphemes(text.as_bytes())
            .unwrap();
        let start = line1.len() - 1;
        let third = line1.len() + "\nq\r\n".len();
        editor.select(start, start);
        for (motion, extend, anchor, cursor) in [
            (EditorMotion::LineDown, true, start, start + 3),
            (
                EditorMotion::LineDown,
                true,
                start,
                third + "ab\u{456}\u{308}".len(),
            ),
            (EditorMotion::LineUp, true, start, start + 3),
            (EditorMotion::LineUp, true, start, start),
            (EditorMotion::LineUp, true, start, start),
            (EditorMotion::LineDown, false, start + 3, start + 3),
        ] {
            assert!(editor.key(Event::EditorMotion { motion, extend }));
            assert_eq!(
                editor.contents(),
                (text.as_str(), Selection { anchor, cursor })
            );
        }

        editor.select(text.len(), text.len());
        assert!(editor.key(Event::EditorMotion {
            motion: EditorMotion::LineUp,
            extend: true,
        }));
        assert_eq!(
            editor.contents().1,
            Selection {
                anchor: text.len(),
                cursor: third
            }
        );
    }

    #[test]
    fn vertical_motion_routes_only_to_editor_document_in_floating_and_snapped_windows()
    -> crate::Result {
        use crate::desktop_preview::live::{App, Command, Overlay, Session, paint::Renderer};
        let text = "abcd\nab\u{456}\u{308}cd";
        let down = || Event::EditorMotion {
            motion: EditorMotion::LineDown,
            extend: true,
        };
        for compact in [false, true] {
            let mut session = Session::new(bnix_ui_theme::Mode::Light, false)?;
            let mut renderer = Renderer::new()?;
            session.launch(App::Editor)?;
            if compact {
                session.event(Event::SnapRight)?;
            }
            session.event(Event::Text(text))?;
            assert!(session.apps.select_editor(3, 3));
            renderer.frame(&mut session)?;
            assert!(!session.editor_hits.is_empty());
            session.event(down())?;
            assert_eq!(
                session.apps.editor_contents().1,
                Selection {
                    anchor: 3,
                    cursor: 11
                }
            );
            assert!(session.editor_hits.is_empty());

            assert!(session.apps.select_editor(3, 3));
            session.apps.begin_editor_find();
            session.event(down())?;
            assert_eq!(
                session.apps.editor_contents().1,
                Selection {
                    anchor: 3,
                    cursor: 3
                }
            );
            session.event(Event::Escape)?;
            for overlay in [Overlay::Controls, Overlay::Lock] {
                session.command(Command::Overlay(overlay))?;
                session.event(down())?;
                assert_eq!(
                    session.apps.editor_contents().1,
                    Selection {
                        anchor: 3,
                        cursor: 3
                    }
                );
            }
        }
        Ok(())
    }

    #[test]
    fn toolbar_labels_fit_the_painted_button_text_bounds() {
        use bnix_text_layout::{Align, Face, Options, Overflow};

        let face = Face::from_bytes(include_bytes!(
            "../../../../../assets/fonts/Inter-Regular.ttf"
        ))
        .unwrap();
        for scale in [2, 3] {
            let options = Options {
                pixels: (tokens::BUTTON.size * scale).div_ceil(2) as u16,
                width: ((TOOLBAR_WIDTH - 20) * scale / 2) as u16,
                line_height: (tokens::BUTTON.line_height * scale).div_ceil(2) as u16,
                max_lines: 1,
                align: Align::Start,
                overflow: Overflow::Clip,
            };
            for (_, english, ukrainian) in TOOLBAR_LABELS {
                for label in [english, ukrainian] {
                    let layout = face.layout(label, options).unwrap();
                    assert!(!layout.clipped, "{label} clipped at scale {scale}/2");
                    assert_eq!(
                        layout.glyphs.len(),
                        label.chars().filter(|&ch| ch != ' ').count()
                    );
                }
            }
        }
    }

    #[test]
    fn keyboard_history_is_available_only_to_the_document() {
        let mut editor = Editor::default();
        editor.text("a\u{457}");
        editor.text("!");
        assert!(editor.key(Event::EditorHistory { redo: false }));
        assert_eq!(editor.document.buffer().text(), "a\u{457}");
        editor.activate(5);
        assert!(!editor.key(Event::EditorHistory { redo: true }));
        assert_eq!(editor.document.buffer().text(), "a\u{457}");
        editor.key(Event::Escape);
        assert!(editor.key(Event::EditorHistory { redo: true }));
        assert_eq!(editor.document.buffer().text(), "a\u{457}!");
    }

    fn button_point(session: &mut crate::desktop_preview::live::Session, action: u8) -> (u32, u32) {
        use crate::desktop_preview::live::App;
        let window_id = session.windows[App::Editor.offset()].unwrap().id;
        let window = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == window_id)
            .unwrap()
            .bounds;
        let bounds = session.action_maps[App::Editor.offset()]
            .iter()
            .find(|target| target.action == action)
            .unwrap()
            .bounds;
        (
            (window.x + bounds.x + 8) as u32,
            (window.y + bounds.y + 8) as u32,
        )
    }

    #[test]
    fn undo_redo_buttons_use_rust_pointer_routing_and_preserve_lock_scope() -> crate::Result {
        use crate::desktop_preview::live::{
            App, Command, Event, Overlay, Session, paint::Renderer,
        };
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Editor)?;
        session.event(Event::Text("a\u{1f680}\nlast"))?;
        session.event(Event::Text("!"))?;
        renderer.frame(&mut session)?;
        let (undo_x, undo_y) = button_point(&mut session, UNDO);
        session.event(Event::Down(undo_x, undo_y))?;
        assert_eq!(session.apps.editor_contents().0, "a\u{1f680}\nlast");

        renderer.frame(&mut session)?;
        let (redo_x, redo_y) = button_point(&mut session, REDO);
        session.event(Event::Down(redo_x, redo_y))?;
        assert_eq!(session.apps.editor_contents().0, "a\u{1f680}\nlast!");
        session.apps.begin_editor_find();
        renderer.frame(&mut session)?;
        assert!(
            !session.action_maps[App::Editor.offset()]
                .iter()
                .any(|target| matches!(target.action, UNDO | REDO))
        );
        session.event(Event::Escape)?;
        renderer.frame(&mut session)?;
        session.command(Command::Overlay(Overlay::Lock))?;
        session.event(Event::Down(undo_x, undo_y))?;
        session.event(Event::EditorHistory { redo: false })?;
        assert_eq!(session.apps.editor_contents().0, "a\u{1f680}\nlast!");
        Ok(())
    }

    #[test]
    fn edit_history_replays_reversed_selection_and_forks_after_new_typing() {
        let mut editor = Editor::default();
        editor.text("a\u{1f680}\u{457}\nZ");
        editor.activate(1);
        editor.select(7, 1);
        editor.text("\u{03b2}");
        assert_eq!(editor.document.buffer().text(), "a\u{03b2}\nZ");
        editor.activate(UNDO);
        assert_eq!(
            editor.document.buffer().selection(),
            Selection {
                anchor: 7,
                cursor: 1
            }
        );
        assert!(!editor.document.needs_save());

        editor.text(&"x".repeat(CAPACITY));
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\u{457}\nZ");
        assert!(editor.history.can_redo());
        editor.activate(REDO);
        assert_eq!(editor.document.buffer().text(), "a\u{03b2}\nZ");
        assert_eq!(editor.document.buffer().selection().cursor, 3);
        editor.activate(UNDO);
        editor.text("!");
        editor.activate(REDO);
        assert_eq!(editor.document.buffer().text(), "a!\nZ");
        editor.activate(2);
        editor.key(Event::FocusTab { backward: false });
        editor.key(Event::Enter);
        assert!(!editor.history.can_undo());
        assert!(!editor.history.can_redo());
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\u{457}\nZ");
    }

    #[test]
    fn restore_review_requires_both_original_dirty_bytes_and_saved_baseline() {
        for update_baseline in [false, true] {
            let mut editor = Editor::default();
            editor.text("session snapshot");
            editor.activate(1);
            editor.text(" dirty");
            editor.activate(2);
            assert!(editor.restore_open());
            if update_baseline {
                editor.document.save(|_| Ok::<_, ()>(())).unwrap();
            } else {
                editor.text(" \u{1f680}");
            }
            let expected = editor.document.buffer().text().to_owned();
            let undo = editor.history.can_undo();
            editor.activate(restore_prompt::CONFIRM_RESTORE);
            assert!(!editor.restore_open());
            assert_eq!(editor.contents().0, expected);
            assert_eq!(editor.history.can_undo(), undo);
        }
    }

    #[test]
    fn rendered_restore_prompt_cancels_under_lock_and_ignores_stale_controls() -> crate::Result {
        use crate::desktop_preview::live::{
            App, Command, Event, Overlay, Session, paint::Renderer,
        };
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Editor)?;
        session.event(Event::Text("baseline"))?;
        renderer.frame(&mut session)?;
        let (x, y) = button_point(&mut session, 1);
        session.event(Event::Down(x, y))?;
        session.event(Event::Text(" dirty"))?;
        let dirty = session.apps.editor_contents().1;
        renderer.frame(&mut session)?;
        let (restore_x, restore_y) = button_point(&mut session, 2);
        session.event(Event::Down(restore_x, restore_y))?;
        assert!(session.apps.editor_restore_open());
        assert!(session.editor_owns_tab());
        assert!(session.action_maps[App::Editor.offset()].is_empty());
        assert!(session.editor_hits.is_empty());
        session.event(Event::Enter)?;
        assert!(!session.apps.editor_restore_open());
        assert_eq!(session.apps.editor_contents(), ("baseline dirty", dirty));

        renderer.frame(&mut session)?;
        session.event(Event::Down(restore_x, restore_y))?;
        renderer.frame(&mut session)?;
        let (old_confirm_x, old_confirm_y) =
            button_point(&mut session, restore_prompt::CONFIRM_RESTORE);
        session.event(Event::Text("ignored"))?;
        session.event(Event::Backspace)?;
        session.command(Command::Overlay(Overlay::Lock))?;
        assert!(!session.apps.editor_restore_open());
        assert!(session.action_maps[App::Editor.offset()].is_empty());
        session.event(Event::Down(old_confirm_x, old_confirm_y))?;
        session.command(Command::Dismiss)?;
        session.event(Event::Down(old_confirm_x, old_confirm_y))?;
        assert_eq!(session.apps.editor_contents(), ("baseline dirty", dirty));

        renderer.frame(&mut session)?;
        session.event(Event::Down(restore_x, restore_y))?;
        session.event(Event::Down(old_confirm_x, old_confirm_y))?;
        assert!(session.apps.editor_restore_open());
        assert_eq!(session.apps.editor_contents(), ("baseline dirty", dirty));
        session.event(Event::Escape)?;
        assert!(!session.apps.editor_restore_open());
        assert_eq!(session.apps.editor_contents(), ("baseline dirty", dirty));

        renderer.frame(&mut session)?;
        session.event(Event::Down(restore_x, restore_y))?;
        session.event(Event::FocusTab { backward: false })?;
        session.event(Event::Enter)?;
        assert_eq!(session.apps.editor_contents().0, "baseline");
        assert!(session.action_maps[App::Editor.offset()].is_empty());

        session.event(Event::Text(" new"))?;
        renderer.frame(&mut session)?;
        session.event(Event::Down(restore_x, restore_y))?;
        renderer.frame(&mut session)?;
        let (x, y) = button_point(&mut session, restore_prompt::CONFIRM_RESTORE);
        session.event(Event::Down(x, y))?;
        assert!(!session.apps.editor_restore_open());
        assert_eq!(session.apps.editor_contents().0, "baseline");
        Ok(())
    }

    #[test]
    fn find_keys_select_wrap_and_restore_document_input() {
        let mut editor = Editor::default();
        editor.key(Event::Text("cat dog cat"));
        editor.activate(1);
        editor.activate(5);
        editor.key(Event::Text("cat"));
        editor.key(Event::Enter);
        assert_eq!(editor.document.buffer().selection().range(), 0..3);
        assert!(matches!(&editor.find_result, Outcome::Match(found) if found.wrapped));
        editor.activate(8);
        assert_eq!(editor.document.buffer().selection().range(), 8..11);
        editor.key(Event::UpKey);
        assert_eq!(editor.document.buffer().selection().range(), 0..3);
        assert_eq!(editor.document.buffer().text(), "cat dog cat");
        assert!(!editor.document.needs_save());
        editor.key(Event::Escape);
        editor.key(Event::Text("fox"));
        assert_eq!(editor.document.buffer().text(), "fox dog cat");
    }

    #[test]
    fn unicode_cursor_edit_and_session_restore_preserve_bytes() {
        let mut editor = Editor::default();
        editor.text("a\u{1f680}\nlast");
        editor.activate(1);
        editor.activate(3);
        editor.text("\u{8}!");
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\nla!t");
        editor.activate(2);
        editor.key(Event::FocusTab { backward: false });
        editor.key(Event::Enter);
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\nlast");
        assert!(!editor.document.needs_save());
        editor.text(&"x".repeat(CAPACITY));
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\nlast");
        assert!(editor.status.0.starts_with("Document capacity"));
    }
}
