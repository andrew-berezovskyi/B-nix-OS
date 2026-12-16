extern crate std;

use self::std::{format, string::ToString};
use super::*;

#[test]
fn respects_precedence_associativity_and_unary_signs() {
    for (expression, expected) in [
        ("1 + 2 * 3", "7"),
        ("(1+2)*3", "9"),
        ("24 / 4 / 2", "3"),
        ("10-3-2", "5"),
        ("1--2", "3"),
        ("-(.5+1.) * +4", "-6"),
        (" + .02 ", "0.02"),
    ] {
        assert_eq!(evaluate(expression).unwrap().to_string(), expected);
    }
}

#[test]
fn rounds_toward_zero_and_formats_canonical_decimal() {
    for (expression, expected) in [
        ("0.1+0.2", "0.3"),
        ("2/3", "0.666666"),
        ("-2/3", "-0.666666"),
        ("-0.000001 * 0.5", "0"),
        ("1 / 3 * 3", "0.999999"),
        ("-0.010020", "-0.01002"),
    ] {
        assert_eq!(evaluate(expression).unwrap().to_string(), expected);
    }
}

#[test]
fn rejects_overflow_division_by_zero_and_excess_precision() {
    assert_eq!(
        evaluate("-9223372036854.775808").unwrap().millionths(),
        i64::MIN
    );
    assert_eq!(
        evaluate("9223372036854.775807").unwrap().millionths(),
        i64::MAX
    );
    for expression in [
        "9223372036854.775808",
        "-9223372036854.775809",
        "9223372036854.775807 + .000001",
        "-(-9223372036854.775808)",
        "1000000000000 * 10",
        "1000000000 / .000001",
        "2345678901234567890123456789012345678901234567890",
    ] {
        assert_eq!(evaluate(expression), Err(Error::Overflow), "{expression}");
    }
    assert_eq!(evaluate("3/(1-1)"), Err(Error::DivideByZero));
    assert_eq!(evaluate("1.0000000"), Err(Error::Precision));
}

#[test]
fn rejects_invalid_and_excessive_input() {
    for expression in [
        "", ".", "++2", "1 2", "1 .2", "2()", "２", "2^8", "()", "(1+2", "2)", "4/", "1e5",
    ] {
        assert_eq!(evaluate(expression), Err(Error::Syntax), "{expression}");
    }
    let valid = format!(
        "{}0{}",
        "(".repeat(MAX_PARENTHESIS_DEPTH),
        ")".repeat(MAX_PARENTHESIS_DEPTH)
    );
    assert_eq!(evaluate(&valid).unwrap().millionths(), 0);
    assert_eq!(evaluate(&format!("({valid})")), Err(Error::NestingLimit));
    assert_eq!(
        evaluate(&" ".repeat(MAX_EXPRESSION_BYTES + 1)),
        Err(Error::InputLimit)
    );
}
