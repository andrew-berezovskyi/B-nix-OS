//! Logical dimensions and typography shared by Silver Birch controls.

pub mod space {
    pub const X_SMALL: u32 = 4;
    pub const SMALL: u32 = 8;
    pub const MEDIUM: u32 = 12;
    pub const LARGE: u32 = 16;
    pub const X_LARGE: u32 = 24;
    pub const XX_LARGE: u32 = 32;
}

pub mod radius {
    pub const SMALL: u32 = 4;
    pub const CONTROL: u32 = 8;
    pub const MENU: u32 = 12;
    pub const PANEL: u32 = 16;
}

pub const CONTROL_HEIGHT: u32 = 36;
pub const MENU_ROW_HEIGHT: u32 = 32;
pub const BORDER_WIDTH: u32 = 1;
pub const FOCUS_WIDTH: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Typeface {
    Inter,
    JetBrainsMono,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextStyle {
    pub face: Typeface,
    pub size: u32,
    pub line_height: u32,
    pub weight: u16,
}

pub const BODY: TextStyle = TextStyle {
    face: Typeface::Inter,
    size: 14,
    line_height: 20,
    weight: 400,
};
pub const BUTTON: TextStyle = TextStyle {
    weight: 600,
    ..BODY
};
pub const CAPTION: TextStyle = TextStyle {
    size: 12,
    line_height: 16,
    ..BODY
};
pub const HEADING: TextStyle = TextStyle {
    size: 20,
    line_height: 28,
    ..BUTTON
};
pub const CODE: TextStyle = TextStyle {
    face: Typeface::JetBrainsMono,
    ..BODY
};
