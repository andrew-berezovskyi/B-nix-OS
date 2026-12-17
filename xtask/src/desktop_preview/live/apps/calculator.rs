use bnix_calculator::{Error, MAX_EXPRESSION_BYTES, evaluate};
use bnix_ui_theme::tokens;

use super::{Ui, edit, t};

const KEYS: [&str; 16] = [
    "7", "8", "9", "/", "4", "5", "6", "*", "1", "2", "3", "-", "0", ".", "(", "+",
];

#[derive(Default)]
pub(super) struct Calculator {
    expression: String,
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
            16..=31 => self.text(KEYS[usize::from(action - 16)]),
            _ => {}
        }
    }

    pub(super) fn text(&mut self, input: &str) {
        for scalar in input.chars() {
            if matches!(scalar, '\n' | '=') {
                self.compute();
            } else if scalar != '\u{8}'
                && !scalar.is_control()
                && self.expression.len() + scalar.len_utf8() > MAX_EXPRESSION_BYTES
            {
                self.input_rejected = true;
                self.error = Some(Error::InputLimit);
                break;
            } else {
                self.input_rejected = false;
                edit(&mut self.expression, scalar, MAX_EXPRESSION_BYTES);
                self.result.clear();
                self.error = None;
            }
        }
    }

    fn compute(&mut self) {
        if self.input_rejected {
            return;
        }
        match evaluate(&self.expression) {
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
        let expression = if self.expression.is_empty() {
            t(
                uk,
                "Enter an expression",
                "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{432}\u{438}\u{440}\u{430}\u{437}",
            )
        } else {
            &self.expression
        };
        ui.field(expression, 20, 14, 292)?;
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
}
