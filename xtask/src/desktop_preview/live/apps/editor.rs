use bnix_text_buffer::{
    Direction, TextBuffer,
    document::{Document, SaveOutcome},
};
use bnix_ui_theme::tokens;

use super::{Ui, t};

const CAPACITY: usize = 4096;
const LINES: usize = 7;
const COLUMNS: usize = 31;

pub(super) struct Editor {
    document: Document<CAPACITY>,
    status: (&'static str, &'static str),
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            document: Document::new(TextBuffer::default()),
            status: (
                "Type to edit",
                "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{442}\u{435}\u{43a}\u{441}\u{442}",
            ),
        }
    }
}

impl Editor {
    pub(super) fn text(&mut self, input: &str) {
        self.status = (
            "Editing",
            "\u{420}\u{435}\u{434}\u{430}\u{433}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}",
        );
        let buffer = self.document.buffer_mut();
        for scalar in input.chars() {
            match scalar {
                '\u{8}' => {
                    buffer.delete(Direction::Earlier);
                }
                '\r' => {}
                scalar if !scalar.is_control() || matches!(scalar, '\n' | '\t') => {
                    let mut utf8 = [0; 4];
                    if buffer
                        .paste(scalar.encode_utf8(&mut utf8).as_bytes())
                        .is_err()
                    {
                        self.status = (
                            "Document capacity reached (4096 bytes)",
                            "\u{41b}\u{456}\u{43c}\u{456}\u{442} \u{434}\u{43e}\u{43a}\u{443}\u{43c}\u{435}\u{43d}\u{442}\u{430}: 4096 \u{431}\u{430}\u{439}\u{442}\u{456}\u{432}",
                        );
                        break;
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn activate(&mut self, action: u8) {
        match action {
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
            2 => {
                self.status = if self.document.restore_saved() {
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
            3 => self
                .document
                .buffer_mut()
                .move_cursor(Direction::Earlier, false),
            4 => self
                .document
                .buffer_mut()
                .move_cursor(Direction::Later, false),
            _ => {}
        }
    }

    pub(super) fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let theme = ui.theme();
        let uk = ui.locale_uk();
        let buffer = self.document.buffer();
        let before = &buffer.text()[..buffer.selection().cursor];
        let current_line = before.bytes().filter(|&byte| byte == b'\n').count();
        let column = before
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count();
        let first = current_line.saturating_sub(LINES - 1);
        ui.text(
            t(uk, "Untitled  /  Session storage", "\u{411}\u{435}\u{437} \u{43d}\u{430}\u{437}\u{432}\u{438}  /  \u{41a}\u{43e}\u{43f}\u{456}\u{44f} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{443}"),
            20,
            16,
            290,
            tokens::BODY,
            theme.text,
        )?;
        for (line, text) in buffer
            .text()
            .split('\n')
            .enumerate()
            .skip(first)
            .take(LINES)
        {
            let mut preview = if line == current_line {
                let start = column.saturating_sub(COLUMNS - 1);
                let mut visible: Vec<_> = text.chars().skip(start).take(COLUMNS).collect();
                visible.insert(column - start, '|');
                visible.into_iter().collect::<String>()
            } else {
                text.chars().take(COLUMNS).collect()
            };
            preview = preview.replace('\t', " ");
            ui.text(
                &format!("{:>4}  {preview}", line + 1),
                20,
                52 + (line - first) as u32 * 22,
                300,
                tokens::CODE,
                theme.text,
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
        for (x, width, label, action) in [
            (
                20,
                90,
                t(
                    uk,
                    "Save session",
                    "\u{417}\u{431}\u{435}\u{440}\u{435}\u{433}\u{442}\u{438}",
                ),
                1,
            ),
            (
                118,
                74,
                t(
                    uk,
                    "Restore",
                    "\u{412}\u{456}\u{434}\u{43d}\u{43e}\u{432}\u{438}\u{442}\u{438}",
                ),
                2,
            ),
            (
                200,
                54,
                t(uk, "Left", "\u{412}\u{43b}\u{456}\u{432}\u{43e}"),
                3,
            ),
            (
                262,
                58,
                t(uk, "Right", "\u{412}\u{43f}\u{440}\u{430}\u{432}\u{43e}"),
                4,
            ),
        ] {
            ui.button(label, x, 268, width, action, action == 1)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_cursor_edit_and_session_restore_preserve_bytes() {
        let mut editor = Editor::default();
        editor.text("a\u{1f680}\nlast");
        editor.activate(1);
        editor.activate(3);
        editor.text("\u{8}!");
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\nla!t");
        editor.activate(2);
        assert_eq!(editor.document.buffer().text(), "a\u{1f680}\nlast");
        assert!(!editor.document.needs_save());
        editor.text(&"x".repeat(CAPACITY));
        assert_eq!(editor.document.buffer().text().len(), CAPACITY);
        assert!(editor.status.0.starts_with("Document capacity"));
    }
}
