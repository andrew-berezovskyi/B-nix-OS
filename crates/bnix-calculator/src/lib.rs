#![no_std]
#![forbid(unsafe_code)]

//! Bounded fixed-point expression evaluation for the native Calculator.

use core::fmt;

pub const MAX_EXPRESSION_BYTES: usize = 256;
pub const MAX_PARENTHESIS_DEPTH: usize = 16;
pub const FRACTIONAL_DIGITS: usize = 6;
const SCALE: i128 = 1_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InputLimit,
    NestingLimit,
    Syntax,
    Precision,
    Overflow,
    DivideByZero,
}

/// A signed decimal number with six fractional places.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decimal(i64);

impl Decimal {
    pub const fn millionths(self) -> i64 {
        self.0
    }

    fn from_wide(value: i128) -> Result<Self, Error> {
        i64::try_from(value).map(Self).map_err(|_| Error::Overflow)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 < 0 {
            formatter.write_str("-")?;
        }
        let magnitude = self.0.unsigned_abs();
        let whole = magnitude / SCALE as u64;
        let mut fraction = magnitude % SCALE as u64;
        if fraction == 0 {
            return write!(formatter, "{whole}");
        }
        let mut width = FRACTIONAL_DIGITS;
        while fraction.is_multiple_of(10) {
            fraction /= 10;
            width -= 1;
        }
        write!(formatter, "{whole}.{fraction:0width$}")
    }
}

/// Evaluate ASCII decimal literals, unary signs, parentheses, and binary
/// addition, subtraction, multiplication, and division. Multiplication and
/// division truncate toward zero at six fractional places after each operation.
/// Literals with excess fractional digits and unrepresentable results fail.
pub fn evaluate(expression: &str) -> Result<Decimal, Error> {
    if expression.len() > MAX_EXPRESSION_BYTES {
        return Err(Error::InputLimit);
    }
    let mut parser = Parser(expression.as_bytes());
    let value = parser.sum(0)?;
    if parser.peek().is_some() {
        return Err(Error::Syntax);
    }
    Ok(value)
}

struct Parser<'a>(&'a [u8]);

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        self.0 = self.0.trim_ascii_start();
        self.0.first().copied()
    }

    fn advance(&mut self) {
        self.0 = &self.0[1..];
    }

    fn sum(&mut self, depth: usize) -> Result<Decimal, Error> {
        let mut value = self.product(depth)?;
        while let Some(sign @ (b'+' | b'-')) = self.peek() {
            self.advance();
            let rhs = i128::from(self.product(depth)?.0);
            let lhs = i128::from(value.0);
            value = Decimal::from_wide(if sign == b'+' { lhs + rhs } else { lhs - rhs })?;
        }
        Ok(value)
    }

    fn product(&mut self, depth: usize) -> Result<Decimal, Error> {
        let mut value = self.factor(depth)?;
        while let Some(operator @ (b'*' | b'/')) = self.peek() {
            self.advance();
            let rhs = i128::from(self.factor(depth)?.0);
            let lhs = i128::from(value.0);
            let result = if operator == b'*' {
                lhs * rhs / SCALE
            } else {
                if rhs == 0 {
                    return Err(Error::DivideByZero);
                }
                lhs * SCALE / rhs
            };
            value = Decimal::from_wide(result)?;
        }
        Ok(value)
    }

    fn factor(&mut self, depth: usize) -> Result<Decimal, Error> {
        let negative = match self.peek() {
            Some(sign @ (b'+' | b'-')) => {
                self.advance();
                sign == b'-'
            }
            _ => false,
        };
        if self.peek() != Some(b'(') {
            return self.decimal(negative);
        }
        if depth == MAX_PARENTHESIS_DEPTH {
            return Err(Error::NestingLimit);
        }
        self.advance();
        let inner = self.sum(depth + 1)?;
        if self.peek() != Some(b')') {
            return Err(Error::Syntax);
        }
        self.advance();
        if negative {
            Decimal::from_wide(-i128::from(inner.0))
        } else {
            Ok(inner)
        }
    }

    fn decimal(&mut self, negative: bool) -> Result<Decimal, Error> {
        let mut whole = 0;
        let mut digits = 0;
        while let Some(digit @ b'0'..=b'9') = self.0.first().copied() {
            self.advance();
            whole = whole * 10 + i128::from(digit - b'0');
            if whole > i128::from(i64::MIN.unsigned_abs()) / SCALE {
                return Err(Error::Overflow);
            }
            digits += 1;
        }
        let mut fraction = 0;
        let mut places = 0;
        if self.0.first() == Some(&b'.') {
            self.advance();
            while let Some(digit @ b'0'..=b'9') = self.0.first().copied() {
                self.advance();
                if places == FRACTIONAL_DIGITS {
                    return Err(Error::Precision);
                }
                fraction = fraction * 10 + i128::from(digit - b'0');
                places += 1;
            }
        }
        if digits + places == 0 {
            return Err(Error::Syntax);
        }
        let magnitude = whole * SCALE + fraction * 10_i128.pow((FRACTIONAL_DIGITS - places) as u32);
        Decimal::from_wide(if negative { -magnitude } else { magnitude })
    }
}

#[cfg(test)]
mod tests;
