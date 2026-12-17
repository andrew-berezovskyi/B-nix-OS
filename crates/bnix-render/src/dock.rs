//! Bounded Dock ordering and grouping for the trusted desktop shell.

use crate::{
    launcher::AppId,
    scale::Point,
    shell_layout::{Hit, MAX_APPS, ShellLayout},
    window_stack::MAX_WINDOWS,
};

const CAPACITY: usize = MAX_APPS as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    TooManyPins,
    TooManyWindows,
    DuplicatePin,
    Capacity,
    UnknownPin,
    PinIndex,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub app: AppId,
    pub pinned: bool,
    pub running_windows: usize,
}

pub struct Dock {
    entries: [Option<Entry>; CAPACITY],
    count: u8,
    pin_count: u8,
}

impl Default for Dock {
    fn default() -> Self {
        Self::new()
    }
}

impl Dock {
    pub const fn new() -> Self {
        Self {
            entries: [None; CAPACITY],
            count: 0,
            pin_count: 0,
        }
    }

    /// Combine pins in user order and live windows in caller-provided order.
    ///
    /// Supply one app identity per tracked live window. Repeated identities
    /// count toward that app's running group. Running-only apps follow the
    /// first occurrence in this snapshot, so callers should supply a stable
    /// order independent of transient paint/focus order. The shell owns
    /// identity and launch validation. A rejected snapshot leaves the Dock
    /// intact.
    pub fn reconcile(&mut self, pins: &[AppId], live_windows: &[AppId]) -> Result<(), Error> {
        if pins.len() > CAPACITY {
            return Err(Error::TooManyPins);
        }
        if live_windows.len() > MAX_WINDOWS {
            return Err(Error::TooManyWindows);
        }
        let mut next = Self::new();
        for (index, &app) in pins.iter().enumerate() {
            if pins[..index].contains(&app) {
                return Err(Error::DuplicatePin);
            }
            next.push(Entry {
                app,
                pinned: true,
                running_windows: 0,
            })?;
        }
        next.pin_count = next.count;
        for &app in live_windows {
            if let Some(entry) = next.entries[..usize::from(next.count)]
                .iter_mut()
                .flatten()
                .find(|entry| entry.app == app)
            {
                entry.running_windows += 1;
            } else {
                next.push(Entry {
                    app,
                    pinned: false,
                    running_windows: 1,
                })?;
            }
        }
        *self = next;
        Ok(())
    }

    /// Reorder a pin by stable identity. Running-only entries keep their order.
    pub fn move_pin(&mut self, app: AppId, index: u8) -> Result<(), Error> {
        let to = usize::from(index);
        let pins = &mut self.entries[..usize::from(self.pin_count)];
        let from = pins
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.app == app))
            .ok_or(Error::UnknownPin)?;
        if to >= pins.len() {
            return Err(Error::PinIndex);
        }
        if from < to {
            pins[from..=to].rotate_left(1);
        } else if from > to {
            pins[to..=from].rotate_right(1);
        }
        Ok(())
    }

    /// Use this count when constructing shell layout items.
    pub const fn len(&self) -> u8 {
        self.count
    }

    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn pinned_ids(&self) -> impl ExactSizeIterator<Item = AppId> + '_ {
        self.entries[..usize::from(self.pin_count)]
            .iter()
            .map(|entry| entry.expect("occupied pin").app)
    }

    /// The prefix the current shell layout can actually display.
    pub fn visible(&self, layout: &ShellLayout) -> impl ExactSizeIterator<Item = &Entry> {
        let count = usize::from(layout.visible_apps().min(self.count));
        self.entries[..count]
            .iter()
            .map(|entry| entry.as_ref().expect("occupied Dock entry"))
    }

    /// Resolve the current painted Dock hit by stable identity. Hidden items
    /// and non-Dock chrome cannot produce an entry.
    pub fn hit_test(&self, layout: &ShellLayout, point: Point) -> Option<&Entry> {
        let Hit::DockApp(index) = layout.hit_test(point)? else {
            return None;
        };
        self.visible(layout).nth(usize::from(index))
    }

    fn push(&mut self, entry: Entry) -> Result<(), Error> {
        let slot = self
            .entries
            .get_mut(usize::from(self.count))
            .ok_or(Error::Capacity)?;
        *slot = Some(entry);
        self.count += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
