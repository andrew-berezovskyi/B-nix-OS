//! Logical geometry for the Silver Birch desktop panel, menu and Dock.

use crate::{
    Coverage,
    scale::{Extent, Point},
};

pub const MAX_APPS: u8 = 32;
pub const MAX_STATUS_ITEMS: u8 = 8;
pub const MAX_MENU_ITEMS: u8 = 12;

const PANEL_HEIGHT: u32 = 36;
const STATUS_WIDTH: u32 = 32;
const DOCK_ITEM: u32 = 44;
const DOCK_GAP: u32 = 4;
const DOCK_PADDING: u32 = 4;
const DOCK_MARGIN: u32 = 8;
const DOCK_HEIGHT: u32 = DOCK_ITEM + DOCK_PADDING * 2;
const MENU_WIDTH: u32 = 200;
const MENU_ROW: u32 = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutError {
    Output,
    Items,
}

/// Caller-owned visible items and measured text widths in logical pixels.
/// These counts do not discover or invent apps, indicators or menu actions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Items {
    pub apps: u8,
    pub status: u8,
    pub active_label_width: u32,
    pub clock_width: u32,
    pub open_menu_items: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hit {
    SystemMenu,
    MenuItem(u8),
    ActiveApp,
    Status(u8),
    Clock,
    DockApp(u8),
    Chrome,
    Workspace,
}

pub struct ShellLayout {
    extent: Extent,
    panel: Coverage,
    system_menu: Coverage,
    active_app: Option<Coverage>,
    status: Option<Coverage>,
    clock: Option<Coverage>,
    popup: Option<Coverage>,
    dock: Option<Coverage>,
    workspace: Coverage,
    status_items: u8,
    dock_items: u8,
    menu_items: u8,
}

impl ShellLayout {
    pub fn new(extent: Extent, items: Items) -> Result<Self, LayoutError> {
        if !(PANEL_HEIGHT..=i32::MAX as u32).contains(&extent.width)
            || !(PANEL_HEIGHT + 1..=i32::MAX as u32).contains(&extent.height)
        {
            return Err(LayoutError::Output);
        }
        if items.apps > MAX_APPS
            || items.status > MAX_STATUS_ITEMS
            || items.open_menu_items > MAX_MENU_ITEMS
        {
            return Err(LayoutError::Items);
        }
        let panel = region(0, 0, extent.width, PANEL_HEIGHT);
        let system_menu = region(0, 0, PANEL_HEIGHT, PANEL_HEIGHT);
        let clock_width = items.clock_width.min(extent.width - PANEL_HEIGHT);
        let clock_x = extent.width - clock_width;
        let status_items = ((clock_x - PANEL_HEIGHT) / STATUS_WIDTH).min(u32::from(items.status));
        let status_width = status_items * STATUS_WIDTH;
        let status_x = clock_x - status_width;
        let active_width = items.active_label_width.min(status_x - PANEL_HEIGHT);
        let active_app =
            (active_width != 0).then(|| region(PANEL_HEIGHT, 0, active_width, PANEL_HEIGHT));
        let status = (status_items != 0).then(|| region(status_x, 0, status_width, PANEL_HEIGHT));
        let clock = (clock_width != 0).then(|| region(clock_x, 0, clock_width, PANEL_HEIGHT));

        // Retain the leading entries and expose the visible count to the shell.
        let available = extent
            .width
            .saturating_sub(2 * (DOCK_MARGIN + DOCK_PADDING));
        let dock_items = if extent.height > PANEL_HEIGHT + DOCK_HEIGHT + DOCK_MARGIN {
            ((available + DOCK_GAP) / (DOCK_ITEM + DOCK_GAP)).min(u32::from(items.apps))
        } else {
            0
        };
        let dock = (dock_items != 0).then(|| {
            let width = dock_items * (DOCK_ITEM + DOCK_GAP) - DOCK_GAP + 2 * DOCK_PADDING;
            region(
                (extent.width - width) / 2,
                extent.height - DOCK_HEIGHT - DOCK_MARGIN,
                width,
                DOCK_HEIGHT,
            )
        });
        let work_bottom = dock.map_or(extent.height, |rect| rect.y);
        let workspace = region(0, PANEL_HEIGHT, extent.width, work_bottom - PANEL_HEIGHT);
        let menu_items =
            ((extent.height - PANEL_HEIGHT) / MENU_ROW).min(u32::from(items.open_menu_items));
        let popup = (menu_items != 0).then(|| {
            region(
                0,
                PANEL_HEIGHT,
                MENU_WIDTH.min(extent.width),
                menu_items * MENU_ROW,
            )
        });

        Ok(Self {
            extent,
            panel,
            system_menu,
            active_app,
            status,
            clock,
            popup,
            dock,
            workspace,
            status_items: status_items as u8,
            dock_items: dock_items as u8,
            menu_items: menu_items as u8,
        })
    }

    pub(crate) const fn output_height(&self) -> u32 {
        self.extent.height
    }

    pub const fn panel(&self) -> Coverage {
        self.panel
    }
    pub const fn system_menu(&self) -> Coverage {
        self.system_menu
    }
    pub const fn active_app(&self) -> Option<Coverage> {
        self.active_app
    }
    pub const fn clock(&self) -> Option<Coverage> {
        self.clock
    }
    pub const fn popup(&self) -> Option<Coverage> {
        self.popup
    }
    pub const fn dock(&self) -> Option<Coverage> {
        self.dock
    }
    pub const fn workspace(&self) -> Coverage {
        self.workspace
    }
    pub const fn visible_apps(&self) -> u8 {
        self.dock_items
    }
    pub const fn visible_status_items(&self) -> u8 {
        self.status_items
    }
    pub const fn visible_menu_items(&self) -> u8 {
        self.menu_items
    }

    pub fn dock_app(&self, index: u8) -> Option<Coverage> {
        let dock = self.dock?;
        (index < self.dock_items).then(|| {
            let x = dock.x + DOCK_PADDING + u32::from(index) * (DOCK_ITEM + DOCK_GAP);
            region(x, dock.y + DOCK_PADDING, DOCK_ITEM, DOCK_ITEM)
        })
    }

    pub fn status_item(&self, index: u8) -> Option<Coverage> {
        let status = self.status?;
        (index < self.status_items).then(|| {
            region(
                status.x + u32::from(index) * STATUS_WIDTH,
                0,
                STATUS_WIDTH,
                PANEL_HEIGHT,
            )
        })
    }

    pub fn menu_item(&self, index: u8) -> Option<Coverage> {
        let popup = self.popup?;
        (index < self.menu_items).then(|| {
            region(
                popup.x,
                popup.y + u32::from(index) * MENU_ROW,
                popup.width,
                MENU_ROW,
            )
        })
    }

    /// Route overlay and shell chrome before the surviving workspace.
    /// Gaps within Dock chrome consume the hit but never select an app.
    pub fn hit_test(&self, point: Point) -> Option<Hit> {
        if point.x >= self.extent.width || point.y >= self.extent.height {
            return None;
        }
        if let Some(popup) = self.popup.filter(|popup| contains(*popup, point)) {
            return Some(Hit::MenuItem(((point.y - popup.y) / MENU_ROW) as u8));
        }
        if contains(self.panel, point) {
            if contains(self.system_menu, point) {
                return Some(Hit::SystemMenu);
            }
            if self.active_app.is_some_and(|rect| contains(rect, point)) {
                return Some(Hit::ActiveApp);
            }
            if let Some(status) = self.status.filter(|rect| contains(*rect, point)) {
                return Some(Hit::Status(((point.x - status.x) / STATUS_WIDTH) as u8));
            }
            if self.clock.is_some_and(|rect| contains(rect, point)) {
                return Some(Hit::Clock);
            }
            return Some(Hit::Chrome);
        }
        if self.dock.is_some_and(|rect| contains(rect, point)) {
            for index in 0..self.dock_items {
                if self
                    .dock_app(index)
                    .is_some_and(|rect| contains(rect, point))
                {
                    return Some(Hit::DockApp(index));
                }
            }
            return Some(Hit::Chrome);
        }
        Some(Hit::Workspace)
    }
}

fn region(x: u32, y: u32, width: u32, height: u32) -> Coverage {
    Coverage {
        x,
        y,
        width,
        height,
    }
}

fn contains(rect: Coverage, point: Point) -> bool {
    point.x >= rect.x
        && point.x < rect.x + rect.width
        && point.y >= rect.y
        && point.y < rect.y + rect.height
}

#[cfg(test)]
mod tests;
