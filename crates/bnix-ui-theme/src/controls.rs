//! Silver Birch paint roles for Toolkit controls. Text and input stay with the caller.

use bnix_render::{Rect, SurfaceMut};

use crate::{Color, ColorPair, Theme, tokens};

pub mod range;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Interaction {
    #[default]
    Rest,
    Hovered,
    Pressed,
    Disabled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Button { primary: bool },
    TextField { invalid: bool },
    Switch { checked: bool },
    Menu,
    MenuItem { selected: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Style {
    pub colors: ColorPair,
    pub border: Option<Color>,
    pub focus: Option<Color>,
    pub indicator: Option<Color>,
    pub radius: u32,
    pub text: tokens::TextStyle,
    pub horizontal_padding: u32,
}

impl Control {
    /// Resolve appearance from Toolkit state. Focus is independent of
    /// pointer interaction and a disabled control never displays a ring.
    pub fn style(self, theme: Theme, interaction: Interaction, focused: bool) -> Style {
        let disabled = interaction == Interaction::Disabled;
        let neutral = ColorPair {
            foreground: if disabled {
                theme.disabled_text
            } else {
                theme.text
            },
            background: match interaction {
                Interaction::Hovered => theme.secondary_background,
                Interaction::Pressed => theme.background,
                _ => theme.elevated,
            },
        };
        let (colors, focus) = match self {
            Control::Button { primary: true } | Control::Switch { checked: true } if !disabled => {
                if interaction == Interaction::Hovered {
                    (theme.selection, theme.focus.on_selection)
                } else if interaction == Interaction::Pressed {
                    (pressed(theme.accent, theme), theme.focus.on_accent)
                } else {
                    (theme.accent, theme.focus.on_accent)
                }
            }
            Control::MenuItem { selected: true } if !disabled => {
                let colors = if interaction == Interaction::Pressed {
                    pressed(theme.selection, theme)
                } else {
                    theme.selection
                };
                (colors, theme.focus.on_selection)
            }
            _ => (neutral, theme.focus.on_surface),
        };
        let border = match self {
            Control::TextField { invalid: true } if !disabled => Some(theme.destructive),
            Control::MenuItem { .. } => None,
            _ => Some(theme.border),
        };
        Style {
            colors,
            border,
            focus: (focused && !disabled && !matches!(self, Control::Menu)).then_some(focus),
            indicator: matches!(self, Control::Switch { .. }).then_some(colors.foreground),
            radius: match self {
                Control::Menu => tokens::radius::MENU,
                Control::MenuItem { .. } => tokens::radius::SMALL,
                _ => tokens::radius::CONTROL,
            },
            text: if matches!(self, Control::Button { .. }) {
                tokens::BUTTON
            } else {
                tokens::BODY
            },
            horizontal_padding: tokens::space::MEDIUM,
        }
    }

    /// Draw control chrome into an existing software surface inside damage.
    /// The caller supplies the text, placeholder, caret and interaction state.
    pub fn paint(self, target: &mut SurfaceMut<'_>, bounds: Rect, damage: Rect, style: Style) {
        if bounds.width == 0 || bounds.height == 0 {
            return;
        }
        let radius = if matches!(self, Control::Switch { .. }) {
            bounds.height / 2
        } else {
            style.radius
        };
        let mut shape = bounds;
        let mut radius = radius;
        let layers = [
            (style.border, tokens::BORDER_WIDTH),
            (style.focus, tokens::FOCUS_WIDTH),
        ];
        for (color, width) in layers {
            if let Some(color) = color {
                target.fill_rounded(shape, radius, rgb(color), damage);
                let Some(inner) = inset(shape, width) else {
                    return;
                };
                shape = inner;
                radius = radius.saturating_sub(width);
            }
        }
        target.fill_rounded(shape, radius, rgb(style.colors.background), damage);
        if let (Control::Switch { checked }, Some(indicator)) = (self, style.indicator) {
            let Some(inner) = inset(shape, tokens::space::X_SMALL) else {
                return;
            };
            let size = inner.height.min(inner.width);
            let shift = if checked { inner.width - size } else { 0 };
            let Ok(x) = i32::try_from(i64::from(inner.x) + i64::from(shift)) else {
                return;
            };
            let thumb = Rect {
                x,
                y: inner.y,
                width: size,
                height: size,
            };
            target.fill_rounded(thumb, size / 2, rgb(indicator), damage);
        }
    }
}

fn inset(rect: Rect, amount: u32) -> Option<Rect> {
    let x = rect.x.checked_add(i32::try_from(amount).ok()?)?;
    let y = rect.y.checked_add(i32::try_from(amount).ok()?)?;
    let delta = amount.checked_mul(2)?;
    let width = rect.width.checked_sub(delta)?;
    let height = rect.height.checked_sub(delta)?;
    (width != 0 && height != 0).then_some(Rect {
        x,
        y,
        width,
        height,
    })
}

const fn rgb(color: Color) -> [u8; 3] {
    [color.red, color.green, color.blue]
}

fn pressed(pair: ColorPair, theme: Theme) -> ColorPair {
    fn mix(base: u8, toward: u8) -> u8 {
        ((u16::from(base) * 3 + u16::from(toward)) / 4) as u8
    }
    let toward = if pair.background == theme.text {
        theme.background
    } else {
        theme.text
    };
    ColorPair {
        foreground: pair.foreground,
        background: Color {
            red: mix(pair.background.red, toward.red),
            green: mix(pair.background.green, toward.green),
            blue: mix(pair.background.blue, toward.blue),
        },
    }
}
