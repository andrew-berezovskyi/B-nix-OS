//! Caller-supplied shell artwork and colors for the software scene.

use crate::{
    Coverage, Rect, Surface, SurfaceMut,
    shell_layout::{Hit, MAX_APPS, MAX_MENU_ITEMS, MAX_STATUS_ITEMS, ShellLayout},
};

use super::fill;

const MAX_ART: usize = (MAX_APPS + MAX_STATUS_ITEMS + MAX_MENU_ITEMS + 3) as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette {
    pub panel: [u8; 3],
    pub dock: [u8; 3],
    pub menu: [u8; 3],
    pub selected: [u8; 3],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Selection {
    pub app: Option<u8>,
    pub status: Option<u8>,
    pub menu: Option<u8>,
}

pub struct Art<'a> {
    pub slot: Hit,
    pub frame: Surface<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    OutputGeometry,
    NoShell,
    TooMuchArt,
    Unavailable(Hit),
    Duplicate(Hit),
    ArtGeometry(Hit),
}

/// The layout and visual state of one compositor-owned shell overlay.
/// Layout units match scene pixels at this boundary.
pub struct Shell {
    layout: ShellLayout,
    palette: Palette,
    selected: [Option<Hit>; 3],
    dock_radius: u32,
}

impl Shell {
    pub fn new(layout: ShellLayout, palette: Palette, selection: Selection) -> Result<Self, Error> {
        let shell = Self {
            layout,
            palette,
            selected: [
                selection.app.map(Hit::DockApp),
                selection.status.map(Hit::Status),
                selection.menu.map(Hit::MenuItem),
            ],
            dock_radius: 0,
        };
        for hit in shell.selected.into_iter().flatten() {
            shell.slot(hit).ok_or(Error::Unavailable(hit))?;
        }
        Ok(shell)
    }

    pub fn layout(&self) -> &ShellLayout {
        &self.layout
    }

    pub fn with_dock_radius(mut self, radius: u32) -> Self {
        self.dock_radius = radius;
        self
    }

    pub(super) fn chrome(&self) -> impl Iterator<Item = Rect> {
        [
            Some(self.layout.panel()),
            self.layout.dock(),
            self.layout.popup(),
        ]
        .into_iter()
        .flatten()
        .map(as_rect)
    }

    pub(super) fn validate_art(&self, items: &[Art<'_>]) -> Result<(), Error> {
        if items.len() > MAX_ART {
            return Err(Error::TooMuchArt);
        }
        for (index, item) in items.iter().enumerate() {
            let slot = self.slot(item.slot).ok_or(Error::Unavailable(item.slot))?;
            if items[..index]
                .iter()
                .any(|previous| previous.slot == item.slot)
            {
                return Err(Error::Duplicate(item.slot));
            }
            if item.frame.layout.width > slot.width || item.frame.layout.height > slot.height {
                return Err(Error::ArtGeometry(item.slot));
            }
        }
        Ok(())
    }

    pub(super) fn paint(&self, target: &mut SurfaceMut<'_>, area: Coverage, items: &[Art<'_>]) {
        fill_clipped(target, area, self.layout.panel(), self.palette.panel);
        if let Some(dock) = self.layout.dock() {
            target.fill_rounded(
                as_rect(dock),
                self.dock_radius,
                self.palette.dock,
                as_rect(area),
            );
        }
        self.paint_items(target, area, items, false);
        if let Some(menu) = self.layout.popup() {
            fill_clipped(target, area, menu, self.palette.menu);
            self.paint_items(target, area, items, true);
        }
    }

    fn paint_items(
        &self,
        target: &mut SurfaceMut<'_>,
        area: Coverage,
        items: &[Art<'_>],
        menu: bool,
    ) {
        for hit in self
            .selected
            .into_iter()
            .flatten()
            .filter(|hit| matches!(hit, Hit::MenuItem(_)) == menu)
        {
            let slot = self.slot(hit).expect("validated selection");
            fill_clipped(target, area, slot, self.palette.selected);
        }
        for item in items
            .iter()
            .filter(|item| matches!(item.slot, Hit::MenuItem(_)) == menu)
        {
            let slot = self.slot(item.slot).expect("preflight checked artwork");
            let Some(clip) = intersection(area, slot) else {
                continue;
            };
            let x = slot.x + (slot.width - item.frame.layout.width) / 2;
            let y = slot.y + (slot.height - item.frame.layout.height) / 2;
            target.composite_over(item.frame, x as i32, y as i32, as_rect(clip));
        }
    }

    fn slot(&self, hit: Hit) -> Option<Coverage> {
        match hit {
            Hit::SystemMenu => Some(self.layout.system_menu()),
            Hit::ActiveApp => self.layout.active_app(),
            Hit::Status(index) => self.layout.status_item(index),
            Hit::Clock => self.layout.clock(),
            Hit::DockApp(index) => self.layout.dock_app(index),
            Hit::MenuItem(index) => self.layout.menu_item(index),
            Hit::Chrome | Hit::Workspace => None,
        }
    }
}

fn fill_clipped(target: &mut SurfaceMut<'_>, area: Coverage, bounds: Coverage, color: [u8; 3]) {
    if let Some(region) = intersection(area, bounds) {
        fill(target, region, color);
    }
}

fn intersection(a: Coverage, b: Coverage) -> Option<Coverage> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    (x < right && y < bottom).then(|| Coverage {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

fn as_rect(c: Coverage) -> Rect {
    Rect {
        x: c.x as i32,
        y: c.y as i32,
        width: c.width,
        height: c.height,
    }
}
