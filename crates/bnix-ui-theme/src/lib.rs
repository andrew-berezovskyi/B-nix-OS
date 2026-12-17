//! Opaque Silver Birch colors for the native desktop.
#![no_std]
#![forbid(unsafe_code)]

pub mod controls;
pub mod tokens;

/// An opaque, encoded 8-bit sRGB color.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Color {
    const fn rgb(value: u32) -> Self {
        Self {
            red: (value >> 16) as u8,
            green: (value >> 8) as u8,
            blue: value as u8,
        }
    }
}

/// Approved base colors. Application components should use semantic tokens.
pub mod silver_birch {
    use super::Color;

    pub const CARBON_BLACK: Color = Color::rgb(0x0e1013);
    pub const MIDNIGHT_GRAPHITE: Color = Color::rgb(0x121316);
    pub const GRAPHITE: Color = Color::rgb(0x2b2f36);
    pub const BIRCH_SAGE: Color = Color::rgb(0xaab4a0);
    pub const BIRCH_MIST: Color = Color::rgb(0xc7d0c2);
    pub const SILVER_WHITE: Color = Color::rgb(0xf6f7f9);
    pub const PURE_WHITE: Color = Color::rgb(0xffffff);
}

use silver_birch::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorPair {
    pub foreground: Color,
    pub background: Color,
}

/// Focus colors are paired with the two sides of a focused filled control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Focus {
    /// Ring against normal, secondary, or elevated surfaces.
    pub on_surface: Color,
    /// Ring against selected content.
    pub on_selection: Color,
    /// Ring against the fill of an accented control.
    pub on_accent: Color,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Theme {
    pub background: Color,
    pub secondary_background: Color,
    pub elevated: Color,
    pub border: Color,
    pub text: Color,
    pub secondary_text: Color,
    pub disabled_text: Color,
    pub large_text: Color,
    pub focus: Focus,
    pub selection: ColorPair,
    pub accent: ColorPair,
    /// Status foregrounds intended for the three standard surfaces.
    pub destructive: Color,
    pub warning: Color,
    pub success: Color,
    pub information: Color,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Light,
    Dark,
    HighContrast,
}

impl Mode {
    pub const fn theme(self) -> Theme {
        match self {
            Self::Light => Theme {
                background: SILVER_WHITE,
                secondary_background: Color::rgb(0xe9eceb),
                elevated: PURE_WHITE,
                border: Color::rgb(0x68736b),
                text: CARBON_BLACK,
                secondary_text: Color::rgb(0x49534f),
                disabled_text: Color::rgb(0x626c66),
                large_text: GRAPHITE,
                focus: Focus {
                    on_surface: Color::rgb(0x405b42),
                    on_selection: PURE_WHITE,
                    on_accent: PURE_WHITE,
                },
                selection: ColorPair {
                    foreground: PURE_WHITE,
                    background: Color::rgb(0x405b42),
                },
                accent: ColorPair {
                    foreground: PURE_WHITE,
                    background: Color::rgb(0x354b37),
                },
                destructive: Color::rgb(0x9d2f36),
                warning: Color::rgb(0x744915),
                success: Color::rgb(0x32553c),
                information: Color::rgb(0x26517c),
            },
            Self::Dark => Theme {
                background: CARBON_BLACK,
                secondary_background: MIDNIGHT_GRAPHITE,
                elevated: GRAPHITE,
                border: Color::rgb(0x919b92),
                text: SILVER_WHITE,
                secondary_text: BIRCH_MIST,
                disabled_text: BIRCH_SAGE,
                large_text: SILVER_WHITE,
                focus: Focus {
                    on_surface: BIRCH_SAGE,
                    on_selection: CARBON_BLACK,
                    on_accent: CARBON_BLACK,
                },
                selection: ColorPair {
                    foreground: CARBON_BLACK,
                    background: BIRCH_MIST,
                },
                accent: ColorPair {
                    foreground: CARBON_BLACK,
                    background: BIRCH_SAGE,
                },
                destructive: Color::rgb(0xf0a5aa),
                warning: Color::rgb(0xe6bf88),
                success: Color::rgb(0xa8ccae),
                information: Color::rgb(0xa3ccf5),
            },
            Self::HighContrast => Theme {
                background: CARBON_BLACK,
                secondary_background: CARBON_BLACK,
                elevated: CARBON_BLACK,
                border: PURE_WHITE,
                text: PURE_WHITE,
                secondary_text: SILVER_WHITE,
                disabled_text: BIRCH_MIST,
                large_text: PURE_WHITE,
                focus: Focus {
                    on_surface: PURE_WHITE,
                    on_selection: CARBON_BLACK,
                    on_accent: CARBON_BLACK,
                },
                selection: ColorPair {
                    foreground: CARBON_BLACK,
                    background: PURE_WHITE,
                },
                accent: ColorPair {
                    foreground: CARBON_BLACK,
                    background: SILVER_WHITE,
                },
                destructive: Color::rgb(0xffc9ce),
                warning: Color::rgb(0xffdd99),
                success: Color::rgb(0xc3efc9),
                information: Color::rgb(0xc1e4ff),
            },
        }
    }
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;
