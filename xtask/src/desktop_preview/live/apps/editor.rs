use bnix_text_buffer::{
    Direction, TextBuffer,
    document::{Document, SaveOutcome},
};
use bnix_ui_theme::tokens;

use super::Ui;

const CAPACITY: usize = 4096;
const LINES: usize = 7;
const COLUMNS: usize = 31;

pub(super) struct Editor {
    document: Document<CAPACITY>,
    status: &'static str,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            document: Document::new(TextBuffer::default()),
            status: "Type to edit",
        }
    }
}

impl Editor {
    pub(super) fn text(&mut self, input: &str) {
        self.status = "Editing";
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
                        self.status = "Document capacity reached (4096 bytes)";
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
                    SaveOutcome::Saved => "Saved in this preview session",
                    SaveOutcome::Unchanged => "Session snapshot is current",
                };
            }
            2 => {
                self.status = if self.document.restore_saved() {
                    "Restored session snapshot"
                } else {
                    "Save a session snapshot first"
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
            "Untitled  /  Session storage",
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
            "Unsaved"
        } else {
            "Saved in session"
        };
        ui.text(
            &format!(
                "{detail}  /  Line {}, column {}",
                current_line + 1,
                column + 1
            ),
            20,
            211,
            296,
            tokens::CAPTION,
            theme.secondary_text,
        )?;
        ui.text(
            self.status,
            20,
            234,
            300,
            tokens::CAPTION,
            theme.secondary_text,
        )?;
        for (x, width, label, action) in [
            (20, 90, "Save session", 1),
            (118, 74, "Restore", 2),
            (200, 54, "Left", 3),
            (262, 58, "Right", 4),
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
        assert!(editor.status.starts_with("Document capacity"));
    }
}
