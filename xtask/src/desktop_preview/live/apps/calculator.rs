use bnix_calculator::{Error, MAX_EXPRESSION_BYTES, evaluate};
use bnix_text_buffer::{Direction, TextBuffer};
use bnix_ui_theme::tokens;

use crate::desktop_preview::EditText;

use super::{Ui, t};

const MOVE_LEFT: u8 = 5;
const MOVE_RIGHT: u8 = 6;
const DELETE_RIGHT: u8 = 7;
const EXPRESSION_PADDED_WIDTH: u32 = 272;
const VIEWPORT_LEADING_SCALARS: usize = 20;

const KEYS: [&str; 16] = [
    "7", "8", "9", "/", "4", "5", "6", "*", "1", "2", "3", "-", "0", ".", "(", "+",
];

#[derive(Default)]
pub(super) struct Calculator {
    expression: TextBuffer<MAX_EXPRESSION_BYTES>,
    result: String,
    error: Option<Error>,
    input_rejected: bool,
}

impl Calculator {
    pub(super) fn activate(&mut self, action: u8) {
        match action {
            1 => self.compute(),
            2 => {
                *self = Self::default();
            }
            3 => self.text(")"),
            4 => self.text("\u{8}"),
            MOVE_LEFT => self.expression.move_grapheme(Direction::Earlier, false),
            MOVE_RIGHT => self.expression.move_grapheme(Direction::Later, false),
            DELETE_RIGHT => self.delete(Direction::Later),
            16..=31 => self.text(KEYS[usize::from(action - 16)]),
            _ => {}
        }
    }

    pub(super) fn text(&mut self, input: &str) {
        let mut start = 0;
        for (index, scalar) in input.char_indices() {
            if scalar != '=' && !scalar.is_control() {
                continue;
            }
            if start < index && !self.insert(&input[start..index]) {
                return;
            }
            match scalar {
                '\n' | '=' => self.compute(),
                '\u{8}' => self.delete(Direction::Earlier),
                _ => {}
            }
            start = index + scalar.len_utf8();
        }
        if start < input.len() {
            self.insert(&input[start..]);
        }
    }

    fn insert(&mut self, input: &str) -> bool {
        if self.expression.paste_graphemes(input.as_bytes()).is_err() {
            self.input_rejected = true;
            self.error = Some(Error::InputLimit);
            return false;
        }
        self.clear_output();
        true
    }

    fn delete(&mut self, direction: Direction) {
        self.expression.delete_grapheme(direction);
        self.clear_output();
    }

    fn clear_output(&mut self) {
        self.input_rejected = false;
        self.result.clear();
        self.error = None;
    }

    fn expression_run(&self) -> EditText<'_> {
        let expression = self.expression.text();
        let cursor = self.expression.selection().cursor;
        let start = expression[..cursor]
            .char_indices()
            .rev()
            .nth(VIEWPORT_LEADING_SCALARS - 1)
            .map_or(0, |(byte, _)| byte);
        EditText {
            text: &expression[start..],
            selection: 0..0,
            caret: Some(cursor - start),
        }
    }

    fn compute(&mut self) {
        if self.input_rejected {
            return;
        }
        match evaluate(self.expression.text()) {
            Ok(value) => {
                self.result = value.to_string();
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn output(&self, uk: bool) -> &str {
        match self.error {
            None => &self.result,
            Some(Error::InputLimit) => t(
                uk,
                "Expression is too long",
                "\u{412}\u{438}\u{440}\u{430}\u{437} \u{437}\u{430}\u{434}\u{43e}\u{432}\u{433}\u{438}\u{439}",
            ),
            Some(Error::NestingLimit) => t(
                uk,
                "Too many nested parentheses",
                "\u{417}\u{430}\u{431}\u{430}\u{433}\u{430}\u{442}\u{43e} \u{434}\u{443}\u{436}\u{43e}\u{43a}",
            ),
            Some(Error::Syntax) => t(
                uk,
                "Invalid expression",
                "\u{425}\u{438}\u{431}\u{43d}\u{438}\u{439} \u{432}\u{438}\u{440}\u{430}\u{437}",
            ),
            Some(Error::Precision) => t(
                uk,
                "Use at most six decimal places",
                "\u{414}\u{43e} \u{448}\u{435}\u{441}\u{442}\u{438} \u{437}\u{43d}\u{430}\u{43a}\u{456}\u{432} \u{43f}\u{456}\u{441}\u{43b}\u{44f} \u{43a}\u{43e}\u{43c}\u{438}",
            ),
            Some(Error::Overflow) => t(
                uk,
                "Result out of range",
                "\u{420}\u{435}\u{437}\u{443}\u{43b}\u{44c}\u{442}\u{430}\u{442} \u{43f}\u{43e}\u{437}\u{430} \u{43c}\u{435}\u{436}\u{430}\u{43c}\u{438}",
            ),
            Some(Error::DivideByZero) => t(
                uk,
                "Cannot divide by zero",
                "\u{414}\u{456}\u{43b}\u{435}\u{43d}\u{43d}\u{44f} \u{43d}\u{430} \u{43d}\u{443}\u{43b}\u{44c}",
            ),
        }
    }

    pub(super) fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let theme = ui.theme();
        let uk = ui.locale_uk();
        let empty = self.expression.text().is_empty();
        let prompt = if empty {
            t(
                uk,
                "Enter an expression",
                "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{432}\u{438}\u{440}\u{430}\u{437}",
            )
        } else {
            ""
        };
        ui.field(prompt, 20, 14, 292)?;
        if !empty {
            ui.edit_text(
                self.expression_run(),
                (30, 21, EXPRESSION_PADDED_WIDTH),
                tokens::CODE,
                None,
            )?;
        }
        ui.text(self.output(uk), 20, 55, 292, tokens::HEADING, theme.text)?;
        for (index, key) in KEYS.into_iter().enumerate() {
            let index = index as u32;
            ui.button(
                key,
                20 + index % 4 * 74,
                96 + index / 4 * 40,
                66,
                16 + index as u8,
                false,
            )?;
        }
        for (column, (name, action)) in [
            (
                t(
                    uk,
                    "Clear",
                    "\u{421}\u{43a}\u{438}\u{43d}\u{443}\u{442}\u{438}",
                ),
                2,
            ),
            (
                t(uk, "Delete", "\u{421}\u{442}\u{435}\u{440}\u{442}\u{438}"),
                4,
            ),
            (")", 3),
            ("=", 1),
        ]
        .into_iter()
        .enumerate()
        {
            ui.button(name, 20 + column as u32 * 74, 256, 66, action, action == 1)?;
        }
        ui.button("\u{2190}", 20, 300, 66, MOVE_LEFT, false)?;
        ui.button("\u{2192}", 94, 300, 66, MOVE_RIGHT, false)?;
        ui.button(
            t(
                uk,
                "Delete right",
                "\u{421}\u{442}\u{435}\u{440}\u{442}\u{438} \u{43f}\u{440}\u{430}\u{432}\u{43e}\u{440}\u{443}\u{447}",
            ),
            168, 300, 140, DELETE_RIGHT, false,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keypad_and_keyboard_share_expression_and_error_handling() {
        let mut calculator = Calculator::default();
        calculator.activate(24);
        calculator.text("+(2*3)\n");
        assert_eq!(calculator.result, "7");
        calculator.activate(2);
        calculator.text("1/0\n");
        assert_eq!(calculator.output(false), "Cannot divide by zero");
        assert_eq!(
            calculator.output(true),
            "\u{414}\u{456}\u{43b}\u{435}\u{43d}\u{43d}\u{44f} \u{43d}\u{430} \u{43d}\u{443}\u{43b}\u{44c}"
        );
        calculator.activate(4);
        calculator.text("8=");
        assert_eq!(calculator.result, "0.125");
        calculator.activate(2);
        calculator.text(&" ".repeat(MAX_EXPRESSION_BYTES + 1));
        calculator.activate(1);
        assert_eq!(calculator.output(false), "Expression is too long");
    }
    #[test]
    fn middle_editing_is_grapheme_safe_and_reuses_evaluator_errors() {
        let mut calculator = Calculator::default();
        calculator.text("1+2\u{301}=");
        assert_eq!(calculator.error, Some(Error::Syntax));
        calculator.activate(MOVE_LEFT);
        assert_eq!(calculator.expression.selection().cursor, 2);
        calculator.activate(DELETE_RIGHT);
        assert_eq!(calculator.expression.text(), "1+");
        calculator.text("3=");
        assert_eq!(calculator.result, "4");
        calculator.activate(MOVE_LEFT);
        calculator.activate(4);
        calculator.text("*=");
        assert_eq!(calculator.expression.text(), "1*3");
        assert_eq!(calculator.result, "3");
    }

    #[test]
    fn rejected_limit_crossing_paste_keeps_the_whole_expression_and_caret() {
        let mut calculator = Calculator::default();
        let original = "9".repeat(MAX_EXPRESSION_BYTES - 1);
        calculator.text(&original);
        calculator.activate(MOVE_LEFT);
        let cursor = calculator.expression.selection().cursor;
        calculator.text("7\u{456}=");
        assert_eq!(calculator.expression.text(), original);
        assert_eq!(calculator.expression.selection().cursor, cursor);
        assert_eq!(calculator.error, Some(Error::InputLimit));
        calculator.activate(1);
        assert_eq!(calculator.error, Some(Error::InputLimit));
        calculator.activate(DELETE_RIGHT);
        calculator.text("7");
        assert_eq!(calculator.expression.text().len(), MAX_EXPRESSION_BYTES - 1);
        assert!(calculator.expression.text().ends_with('7'));
        assert_eq!(calculator.error, None);
    }

    #[test]
    fn long_expression_keeps_the_caret_in_the_measured_visible_prefix() {
        use bnix_text_layout::{Align, Face, Options, Overflow};

        let mut calculator = Calculator::default();
        calculator.text(&"W".repeat(MAX_EXPRESSION_BYTES));
        let run = calculator.expression_run();
        assert_eq!(run.caret, Some(VIEWPORT_LEADING_SCALARS));
        assert_eq!(run.text.len(), VIEWPORT_LEADING_SCALARS);
        let face = Face::from_bytes(include_bytes!(
            "../../../../../assets/fonts/JetBrainsMono-Regular.ttf"
        ))
        .unwrap();
        for scale in [2, 3] {
            let layout = face
                .layout(
                    run.text,
                    Options {
                        pixels: (tokens::CODE.size * scale).div_ceil(2) as u16,
                        width: (EXPRESSION_PADDED_WIDTH * scale / 2) as u16,
                        line_height: (tokens::CODE.line_height * scale).div_ceil(2) as u16,
                        max_lines: 1,
                        align: Align::Start,
                        overflow: Overflow::Clip,
                    },
                )
                .unwrap();
            assert!(!layout.clipped);
            assert_eq!(layout.glyphs.len(), VIEWPORT_LEADING_SCALARS);
        }
    }

    #[test]
    fn rendered_caret_buttons_edit_the_expression_from_session_text() -> crate::Result {
        use crate::desktop_preview::live::{App, Event, Session, paint::Renderer};
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.launch(App::Calculator)?;
        session.event(Event::Text("12+30"))?;
        renderer.frame(&mut session)?;

        for action in [MOVE_LEFT, DELETE_RIGHT] {
            let id = session.windows[App::Calculator.offset()].unwrap().id;
            let window = session
                .scene
                .windows()
                .windows()
                .iter()
                .find(|window| window.id == id)
                .unwrap()
                .bounds;
            let target = session.action_maps[App::Calculator.offset()]
                .iter()
                .find(|target| target.action == action)
                .unwrap()
                .bounds;
            session.event(Event::Down(
                (window.x + target.x + 8) as u32,
                (window.y + target.y + 8) as u32,
            ))?;
        }
        session.event(Event::Text("4"))?;
        session.event(Event::Enter)?;
        assert_eq!(session.apps.calculator.expression.text(), "12+34");
        assert_eq!(session.apps.calculator.result, "46");
        Ok(())
    }
}
