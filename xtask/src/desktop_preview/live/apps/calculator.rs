use bnix_calculator::{Error, MAX_EXPRESSION_BYTES, evaluate};
use bnix_ui_theme::tokens;

use super::{Ui, edit};

const KEYS: [&str; 16] = [
    "7", "8", "9", "/", "4", "5", "6", "*", "1", "2", "3", "-", "0", ".", "(", "+",
];

#[derive(Default)]
pub(super) struct Calculator {
    expression: String,
    result: String,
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
                self.result = "Expression is too long".into();
                break;
            } else {
                self.input_rejected = false;
                edit(&mut self.expression, scalar, MAX_EXPRESSION_BYTES);
                self.result.clear();
            }
        }
    }

    fn compute(&mut self) {
        if self.input_rejected {
            return;
        }
        self.result = match evaluate(&self.expression) {
            Ok(value) => value.to_string(),
            Err(error) => match error {
                Error::InputLimit => "Expression is too long",
                Error::NestingLimit => "Too many nested parentheses",
                Error::Syntax => "Invalid expression",
                Error::Precision => "Use at most six decimal places",
                Error::Overflow => "Result out of range",
                Error::DivideByZero => "Cannot divide by zero",
            }
            .into(),
        };
    }

    pub(super) fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let theme = ui.theme();
        let expression = if self.expression.is_empty() {
            "Enter an expression"
        } else {
            &self.expression
        };
        ui.field(expression, 20, 14, 292)?;
        ui.text(&self.result, 20, 55, 292, tokens::HEADING, theme.text)?;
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
        for (column, (name, action)) in [("Clear", 2), ("Delete", 4), (")", 3), ("=", 1)]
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
        assert_eq!(calculator.result, "Cannot divide by zero");
        calculator.activate(4);
        calculator.text("8=");
        assert_eq!(calculator.result, "0.125");
        calculator.activate(2);
        calculator.text(&" ".repeat(MAX_EXPRESSION_BYTES + 1));
        calculator.activate(1);
        assert_eq!(calculator.result, "Expression is too long");
    }
}
