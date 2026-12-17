//! Resolve portable cursor shapes from compositor-owned input and decoration.

use super::{Mode, Side, TITLEBAR_HEIGHT, Titlebar};
use crate::{
    Rect,
    desktop_art::CursorShape,
    scale::Point,
    window_stack::{ClientId, PointerCapture, WindowId, WindowStack},
};

const RESIZE_EDGE: u32 = 8;

/// The trusted compositor supplies the actual decoration for this window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decoration {
    pub window: WindowId,
    pub side: Side,
    pub mode: Mode,
    pub resizable: bool,
}

/// Clients may select only content cursors. Move and resize always belong to
/// compositor-owned interactions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClientShape {
    Arrow,
    Text,
    Link,
    NotAllowed,
}

impl ClientShape {
    fn artwork(self) -> CursorShape {
        match self {
            Self::Arrow => CursorShape::Arrow,
            Self::Text => CursorShape::Text,
            Self::Link => CursorShape::Link,
            Self::NotAllowed => CursorShape::NotAllowed,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientHint {
    /// The trusted adapter obtains this identity from the authenticated sender.
    pub client: ClientId,
    pub window: WindowId,
    pub shape: ClientShape,
}

/// Cursor state from one exact compositor-observed press and its live capture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapturedDrag {
    capture: PointerCapture,
    shape: CursorShape,
}

impl CapturedDrag {
    /// Begin a move/resize cursor override after the compositor has captured
    /// the press. Content and titlebar button presses cannot start an override.
    pub fn from_capture(stack: &WindowStack, decoration: Decoration) -> Option<Self> {
        let capture = stack.pointer_capture()?;
        if capture.window != decoration.window {
            return None;
        }
        let point = local(capture.bounds, capture.press)?;
        let shape = decoration_shape(capture.bounds, point, decoration)?;
        (shape != CursorShape::Arrow).then_some(Self { capture, shape })
    }
}

/// Resolve the drag override, topmost window's decoration and owned content
/// in that order. The caller handles shell chrome and activation separately.
pub fn resolve(
    stack: &WindowStack,
    position: (i32, i32),
    decoration: Option<Decoration>,
    hint: Option<ClientHint>,
    drag: Option<CapturedDrag>,
) -> CursorShape {
    let capture = stack.pointer_capture();
    if let Some(drag) = drag
        && capture == Some(drag.capture)
    {
        return drag.shape;
    }
    let (Ok(x), Ok(y)) = (u32::try_from(position.0), u32::try_from(position.1)) else {
        return CursorShape::Arrow;
    };
    let Some(hit) = stack.hit_test(x, y) else {
        return CursorShape::Arrow;
    };
    if capture.is_some_and(|capture| capture.window != hit) {
        return CursorShape::Arrow;
    }
    if stack.focus_target(hit) != Ok(hit) {
        return CursorShape::NotAllowed;
    }
    if let Some(decoration) = decoration.filter(|decoration| decoration.window == hit)
        && let Some(window) = stack.windows().iter().find(|window| window.id == hit)
        && let Some(point) = local(window.bounds, (x, y))
        && let Some(shape) = decoration_shape(window.bounds, point, decoration)
    {
        return shape;
    }
    if let Some(hint) = hint
        && let Ok(Some(target)) = stack.pointer_target(position.0, position.1)
        && target.window == hit
        && hint.window == target.window
        && hint.client == target.client
    {
        return hint.shape.artwork();
    }
    CursorShape::Arrow
}

fn local(bounds: Rect, position: (u32, u32)) -> Option<Point> {
    let x = u32::try_from(i64::from(position.0) - i64::from(bounds.x)).ok()?;
    let y = u32::try_from(i64::from(position.1) - i64::from(bounds.y)).ok()?;
    (x < bounds.width && y < bounds.height).then_some(Point { x, y })
}

fn decoration_shape(bounds: Rect, point: Point, decoration: Decoration) -> Option<CursorShape> {
    let on_titlebar = point.y < TITLEBAR_HEIGHT;
    let floating = decoration.mode == Mode::Floating;
    if on_titlebar
        && Titlebar::new(bounds.width, bounds.height, decoration.side, !floating)
            .is_ok_and(|titlebar| titlebar.hit_test(point).is_some())
    {
        return Some(CursorShape::Arrow);
    }
    if !floating {
        return on_titlebar.then_some(CursorShape::Arrow);
    }

    if !decoration.resizable {
        return on_titlebar.then_some(CursorShape::Move);
    }

    let edge_x = RESIZE_EDGE.min(bounds.width / 2);
    let edge_y = RESIZE_EDGE.min(bounds.height / 2);
    let left = point.x < edge_x;
    let right = point.x >= bounds.width - edge_x;
    let top = point.y < edge_y;
    let bottom = point.y >= bounds.height - edge_y;
    match (left || right, top || bottom) {
        (true, true) if left == top => Some(CursorShape::ResizeDiagonalNwSe),
        (true, true) => Some(CursorShape::ResizeDiagonalNeSw),
        (true, false) => Some(CursorShape::ResizeHorizontal),
        (false, true) => Some(CursorShape::ResizeVertical),
        (false, false) => on_titlebar.then_some(CursorShape::Move),
    }
}

#[cfg(test)]
mod tests;
