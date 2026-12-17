//! Bounded compositor window order and output-relative hit testing.

use crate::{Coverage, Layout, Rect, Surface, damage::Damage};

pub const MAX_WINDOWS: usize = 32;
pub const MAX_SOURCE_DAMAGE_REGIONS: usize = 32;
pub const MAX_CLIENTS: usize = 16;

/// Inclusive compositor-approved dimensions for a client resize.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResizeLimits {
    min: (u32, u32),
    max: (u32, u32),
}

impl ResizeLimits {
    pub fn new(min: (u32, u32), max: (u32, u32)) -> Result<Self, StackError> {
        if min.0 == 0 || min.1 == 0 || min.0 > max.0 || min.1 > max.1 {
            return Err(StackError::ResizeLimits);
        }
        Ok(Self { min, max })
    }

    pub(crate) const fn dimension_bounds(self) -> ((u32, u32), (u32, u32)) {
        (self.min, self.max)
    }

    fn allows(self, (width, height): (u32, u32)) -> bool {
        (self.min.0..=self.max.0).contains(&width) && (self.min.1..=self.max.1).contains(&height)
    }
}

/// A one-shot local resize offer for a specific window and bitmap size.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResizeTicket {
    window: WindowId,
    serial: u64,
    size: (u32, u32),
    origin: Option<(i32, i32)>,
}

impl ResizeTicket {
    pub const fn dimensions(self) -> (u32, u32) {
        self.size
    }
}

/// Local identity within one stack. Removed identities are never recycled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowId(u64);

/// Local, non-recycled client identity. Bind it to an authenticated endpoint
/// in the compositor before authorizing client requests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StackError {
    Capacity,
    ClientCapacity,
    UnknownClient,
    ForeignWindow,
    IdentityExhausted,
    EmptyBounds,
    Unknown,
    Hidden,
    ModalActive,
    ModalRootRequired,
    NotPointerTarget,
    CaptureBusy,
    NoCapture,
    PointerCoordinate,
    ResizeLimits,
    PlacementBounds,
    ResizeFrame,
    StaleResize,
    DamageExtent,
    DamageCount,
    DamageBounds,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub id: WindowId,
    pub bounds: Rect,
    pub visible: bool,
    owner: Option<ClientId>,
    modal_parent: Option<WindowId>,
    pending_resize: Option<ResizeTicket>,
}

/// A client-owned window and signed coordinates local to it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerTarget {
    pub client: ClientId,
    pub window: WindowId,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy)]
pub(crate) struct PointerCapture {
    pub(crate) window: WindowId,
    pub(crate) press: (u32, u32),
    pub(crate) bounds: Rect,
}

pub struct WindowStack {
    output: (u32, u32),
    windows: [Window; MAX_WINDOWS],
    count: usize,
    next_id: u64,
    clients: [Option<ClientId>; MAX_CLIENTS],
    next_client: u64,
    next_resize: u64,
    focused: Option<WindowId>,
    capture: Option<PointerCapture>,
    damage: Damage,
}

impl WindowStack {
    pub fn new(output: Layout) -> Self {
        let empty = Window {
            id: WindowId(0),
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            visible: false,
            owner: None,
            modal_parent: None,
            pending_resize: None,
        };
        Self {
            output: (output.width, output.height),
            windows: [empty; MAX_WINDOWS],
            count: 0,
            next_id: 1,
            clients: [None; MAX_CLIENTS],
            next_client: 1,
            next_resize: 1,
            focused: None,
            capture: None,
            damage: Damage::new(output),
        }
    }

    /// Active windows in back-to-front order, including temporarily hidden ones.
    pub fn windows(&self) -> &[Window] {
        &self.windows[..self.count]
    }

    pub const fn focused(&self) -> Option<WindowId> {
        self.focused
    }

    /// Physical dimensions of the output used for window clipping.
    pub const fn output_extent(&self) -> (u32, u32) {
        self.output
    }

    pub(crate) fn replace_output(&mut self, output: Layout) {
        self.output = (output.width, output.height);
        self.damage = Damage::new(output);
        self.invalidate_output();
    }

    pub(crate) fn invalidate_output(&mut self) {
        let (width, height) = self.output;
        self.damage.mark(Rect {
            x: 0,
            y: 0,
            width,
            height,
        });
    }

    pub(crate) fn invalidate_rect(&mut self, bounds: Rect) {
        self.damage.mark(bounds);
    }

    /// Mark a window after its software content changes without moving.
    pub fn invalidate(&mut self, id: WindowId) -> Result<(), StackError> {
        let index = self.index(id)?;
        self.mark_visible(self.windows[index]);
        Ok(())
    }

    /// Mark content changes in pixels local to the window's current frame.
    ///
    /// The compositor must already have checked ownership and the live
    /// attachment generation. The source extent must match current window
    /// geometry. Validate the whole batch before changing output damage.
    /// Valid regions of hidden or fully off-screen windows leave it unchanged.
    pub fn invalidate_regions(
        &mut self,
        id: WindowId,
        source_extent: (u32, u32),
        regions: &[Coverage],
    ) -> Result<(), StackError> {
        let window = self.windows[self.index(id)?];
        let bounds = window.bounds;
        if source_extent != (bounds.width, bounds.height) {
            return Err(StackError::DamageExtent);
        }
        if regions.len() > MAX_SOURCE_DAMAGE_REGIONS {
            return Err(StackError::DamageCount);
        }
        if regions.iter().any(|region| {
            region.width == 0
                || region.height == 0
                || u64::from(region.x) + u64::from(region.width) > u64::from(bounds.width)
                || u64::from(region.y) + u64::from(region.height) > u64::from(bounds.height)
        }) {
            return Err(StackError::DamageBounds);
        }
        if window.visible {
            for region in regions {
                self.damage.mark_at(
                    i64::from(bounds.x) + i64::from(region.x),
                    i64::from(bounds.y) + i64::from(region.y),
                    region.width,
                    region.height,
                );
            }
        }
        Ok(())
    }

    /// Conservative output regions to repaint from the scene.
    pub fn damage(&self) -> &[Coverage] {
        self.damage.rectangles()
    }

    /// Clear accumulated regions after successful presentation.
    pub fn clear_damage(&mut self) {
        self.damage.clear();
    }

    pub fn connect_client(&mut self) -> Result<ClientId, StackError> {
        let slot = self
            .clients
            .iter()
            .position(Option::is_none)
            .ok_or(StackError::ClientCapacity)?;
        let id = ClientId(self.next_client);
        self.next_client = self
            .next_client
            .checked_add(1)
            .ok_or(StackError::IdentityExhausted)?;
        self.clients[slot] = Some(id);
        Ok(id)
    }

    /// Remove every owned window in one pass, retain survivor order and
    /// choose fallback focus only after all affected windows are gone.
    pub fn disconnect_client(&mut self, client: ClientId) -> Result<usize, StackError> {
        let slot = self.client_slot(client)?;
        self.clients[slot] = None;
        let mut survivor_count = 0;
        let mut lost_focus = false;
        for index in 0..self.count {
            let window = self.windows[index];
            if window.owner == Some(client) {
                self.mark_visible(window);
                lost_focus |= self.focused == Some(window.id);
                self.cancel_capture_for(window.id);
            } else {
                self.windows[survivor_count] = window;
                survivor_count += 1;
            }
        }
        let removed = self.count - survivor_count;
        self.count = survivor_count;
        if lost_focus {
            self.restore_focus();
        }
        Ok(removed)
    }

    /// Verify a request's client identity and window ownership before using
    /// the compositor's trusted window mutation methods.
    pub fn authorize(&self, client: ClientId, window: WindowId) -> Result<(), StackError> {
        self.client_slot(client)?;
        let window = self.windows[self.index(window)?];
        if window.owner != Some(client) {
            return Err(StackError::ForeignWindow);
        }
        Ok(())
    }

    pub fn insert_owned(&mut self, client: ClientId, bounds: Rect) -> Result<WindowId, StackError> {
        self.client_slot(client)?;
        self.insert_window(Some(client), None, bounds)
    }

    /// Create one visible modal child for a visible window of the same client.
    /// A fresh identity and an existing parent keep the modal graph acyclic.
    /// The caller owns user authorization to open the dialog and its geometry.
    pub fn insert_modal(
        &mut self,
        client: ClientId,
        parent: WindowId,
        bounds: Rect,
    ) -> Result<WindowId, StackError> {
        self.authorize(client, parent)?;
        let parent_index = self.index(parent)?;
        if !self.windows[parent_index].visible {
            return Err(StackError::Hidden);
        }
        if self.modal_child(parent).is_some() {
            return Err(StackError::ModalActive);
        }
        let id = self.insert_window(Some(client), Some(parent), bounds)?;
        self.cancel_capture_for(parent);
        if self.focused == Some(parent) {
            self.set_focus(Some(id));
        } else {
            // Opening a background dialog preserves the relative order of
            // every unrelated window, including applications above its parent.
            self.windows[parent_index + 1..self.count].rotate_right(1);
        }
        Ok(id)
    }

    fn client_slot(&self, client: ClientId) -> Result<usize, StackError> {
        self.clients
            .iter()
            .position(|entry| *entry == Some(client))
            .ok_or(StackError::UnknownClient)
    }

    /// Insert a compositor-owned window with no client authority.
    pub fn insert(&mut self, bounds: Rect) -> Result<WindowId, StackError> {
        self.insert_window(None, None, bounds)
    }

    fn insert_window(
        &mut self,
        owner: Option<ClientId>,
        modal_parent: Option<WindowId>,
        bounds: Rect,
    ) -> Result<WindowId, StackError> {
        if self.count == MAX_WINDOWS {
            return Err(StackError::Capacity);
        }
        if bounds.width == 0 || bounds.height == 0 {
            return Err(StackError::EmptyBounds);
        }
        let id = WindowId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(StackError::IdentityExhausted)?;
        self.windows[self.count] = Window {
            id,
            bounds,
            visible: true,
            owner,
            modal_parent,
            pending_resize: None,
        };
        self.count += 1;
        self.damage.mark(bounds);
        if self.focused.is_none() {
            self.focused = Some(id);
        }
        Ok(id)
    }

    /// Resolve a live window to its top-level focus identity.
    pub fn focus_root(&self, mut id: WindowId) -> Result<WindowId, StackError> {
        while let Some(parent) = self.windows[self.index(id)?].modal_parent {
            id = parent;
        }
        Ok(id)
    }

    /// Top-level window for the current focus. Keyboard delivery still uses
    /// the actual focused window or modal leaf from the focused accessor.
    pub fn focused_root(&self) -> Option<WindowId> {
        self.focused.and_then(|id| self.focus_root(id).ok())
    }

    /// Resolve a visible focus request to the deepest modal in that chain.
    pub fn focus_target(&self, mut id: WindowId) -> Result<WindowId, StackError> {
        if !self.windows[self.index(id)?].visible {
            return Err(StackError::Hidden);
        }
        while let Some(child) = self.modal_child(id) {
            id = child;
        }
        Ok(id)
    }

    /// Raise a visible window or its active modal and give it keyboard focus.
    pub fn focus(&mut self, id: WindowId) -> Result<(), StackError> {
        let id = self.focus_target(id)?;
        let index = self.index(id)?;
        if index + 1 != self.count {
            self.damage.mark(self.windows[index].bounds);
            self.windows[index..self.count].rotate_left(1);
        }
        self.set_focus(Some(id));
        Ok(())
    }

    /// A changed origin supersedes fixed-origin placement offers. An
    /// unchanged move and dimension-only offers preserve pending resize state.
    pub fn move_to(&mut self, id: WindowId, x: i32, y: i32) -> Result<(), StackError> {
        let index = self.index(id)?;
        let bounds = self.windows[index].bounds;
        if (bounds.x, bounds.y) == (x, y) {
            return Ok(());
        }
        self.update_bounds(index, Rect { x, y, ..bounds })?;
        if self.windows[index]
            .pending_resize
            .is_some_and(|ticket| ticket.origin.is_some())
        {
            self.windows[index].pending_resize = None;
        }
        Ok(())
    }

    /// Direct compositor resize supersedes any pending offer.
    pub fn resize(&mut self, id: WindowId, width: u32, height: u32) -> Result<(), StackError> {
        let index = self.index(id)?;
        let bounds = self.windows[index].bounds;
        self.update_bounds(
            index,
            Rect {
                width,
                height,
                ..bounds
            },
        )?;
        self.windows[index].pending_resize = None;
        Ok(())
    }

    /// Offer a resize while retaining the current geometry and damage state.
    /// An accepted new offer supersedes any prior one for this window.
    pub fn request_resize(
        &mut self,
        client: ClientId,
        window: WindowId,
        size: (u32, u32),
        limits: ResizeLimits,
    ) -> Result<ResizeTicket, StackError> {
        self.request_geometry(client, window, size, None, limits)
    }

    /// Offer an atomic placement and replacement bitmap. Keep current
    /// position, geometry and output damage until the exact frame is accepted.
    /// The proposed exclusive edges must fit signed output coordinates.
    /// A successful offer supersedes any pending offer; an invalid one leaves
    /// pending state intact. The compositor chooses where off-screen placement
    /// is permitted and presents the matching frame only after commit.
    pub fn request_placement(
        &mut self,
        client: ClientId,
        window: WindowId,
        bounds: Rect,
        limits: ResizeLimits,
    ) -> Result<ResizeTicket, StackError> {
        self.request_geometry(
            client,
            window,
            (bounds.width, bounds.height),
            Some((bounds.x, bounds.y)),
            limits,
        )
    }

    fn request_geometry(
        &mut self,
        client: ClientId,
        window: WindowId,
        size: (u32, u32),
        origin: Option<(i32, i32)>,
        limits: ResizeLimits,
    ) -> Result<ResizeTicket, StackError> {
        self.authorize(client, window)?;
        if !limits.allows(size) {
            return Err(StackError::ResizeLimits);
        }
        if origin.is_some_and(|(x, y)| {
            i64::from(x) + i64::from(size.0) > i64::from(i32::MAX)
                || i64::from(y) + i64::from(size.1) > i64::from(i32::MAX)
        }) {
            return Err(StackError::PlacementBounds);
        }
        let index = self.index(window)?;
        let serial = self.next_resize;
        self.next_resize = serial.checked_add(1).ok_or(StackError::IdentityExhausted)?;
        let ticket = ResizeTicket {
            window,
            serial,
            size,
            origin,
        };
        self.windows[index].pending_resize = Some(ticket);
        Ok(ticket)
    }

    /// Commit only the current offer and an immutable replacement bitmap of
    /// its exact size. Present that bitmap with the scene after success.
    pub fn commit_resize(
        &mut self,
        client: ClientId,
        ticket: ResizeTicket,
        frame: &Surface<'_>,
    ) -> Result<(), StackError> {
        self.authorize(client, ticket.window)?;
        let index = self.index(ticket.window)?;
        if self.windows[index].pending_resize != Some(ticket) {
            return Err(StackError::StaleResize);
        }
        if (frame.layout.width, frame.layout.height) != ticket.size {
            return Err(StackError::ResizeFrame);
        }
        let (width, height) = ticket.size;
        let bounds = self.windows[index].bounds;
        let (x, y) = ticket.origin.unwrap_or((bounds.x, bounds.y));
        let replacement = Rect {
            x,
            y,
            width,
            height,
        };
        self.update_bounds(index, replacement)?;
        // Equal geometry still means the bitmap has changed.
        if bounds == replacement {
            self.mark_visible(self.windows[index]);
        }
        self.windows[index].pending_resize = None;
        Ok(())
    }

    pub fn cancel_resize(
        &mut self,
        client: ClientId,
        ticket: ResizeTicket,
    ) -> Result<(), StackError> {
        self.authorize(client, ticket.window)?;
        let index = self.index(ticket.window)?;
        if self.windows[index].pending_resize != Some(ticket) {
            return Err(StackError::StaleResize);
        }
        self.windows[index].pending_resize = None;
        Ok(())
    }

    /// Change an independent window. Modal chains change visibility together.
    pub fn set_visible(&mut self, id: WindowId, visible: bool) -> Result<(), StackError> {
        let index = self.index(id)?;
        let window = self.windows[index];
        if window.visible == visible {
            return Ok(());
        }
        if window.modal_parent.is_some() || self.modal_child(id).is_some() {
            return Err(StackError::ModalActive);
        }
        self.change_visibility(index, visible);
        if self.focused == Some(id) && !visible || self.focused.is_none() {
            self.restore_focus();
        }
        Ok(())
    }

    /// Change a top-level window and all its modal descendants as one unit.
    ///
    /// The caller owns authorization and workspace policy. Hiding cancels
    /// capture for that family and chooses fallback focus after all members
    /// are hidden. Showing preserves existing focus. Call focus on the root
    /// when the user explicitly activates the family and its current leaf.
    pub fn set_family_visible(&mut self, root: WindowId, visible: bool) -> Result<(), StackError> {
        let root_index = self.index(root)?;
        if self.windows[root_index].modal_parent.is_some() {
            return Err(StackError::ModalRootRequired);
        }
        if self.windows[root_index].visible == visible {
            return Ok(());
        }

        let mut family = [0; MAX_WINDOWS];
        let mut count = 0;
        let mut next = Some(root_index);
        // Resolve all indices before mutating visibility. The fresh-child
        // creation policy makes a chain acyclic and bounds it by the stack.
        while let Some(index) = next {
            family[count] = index;
            count += 1;
            next = self
                .modal_child(self.windows[index].id)
                .map(|child| self.index(child))
                .transpose()?;
        }
        let mut hid_focus = false;
        for &index in &family[..count] {
            hid_focus |= !visible && self.focused == Some(self.windows[index].id);
            self.change_visibility(index, visible);
        }
        if hid_focus || self.focused.is_none() {
            self.restore_focus();
        }
        Ok(())
    }

    fn change_visibility(&mut self, index: usize, visible: bool) {
        let window = &mut self.windows[index];
        self.damage.mark(window.bounds);
        window.visible = visible;
        let id = window.id;
        if !visible {
            self.cancel_capture_for(id);
        }
    }

    /// Close from the leaf of a modal chain to preserve any open dialog.
    pub fn close(&mut self, id: WindowId) -> Result<(), StackError> {
        let index = self.index(id)?;
        if self.modal_child(id).is_some() {
            return Err(StackError::ModalActive);
        }
        let window = self.windows[index];
        self.mark_visible(window);
        self.windows.copy_within(index + 1..self.count, index);
        self.cancel_capture_for(id);
        self.count -= 1;
        if self.focused == Some(id) {
            if let Some(parent) = window.modal_parent {
                self.focus(parent)?;
            } else {
                self.restore_focus();
            }
        }
        Ok(())
    }

    /// Start capture for a compositor-observed press on the topmost window.
    /// A live client may capture only a window it owns.
    pub fn capture_pointer(
        &mut self,
        client: ClientId,
        window: WindowId,
        press: (u32, u32),
    ) -> Result<(), StackError> {
        self.authorize(client, window)?;
        if self.capture.is_some() {
            return Err(StackError::CaptureBusy);
        }
        if self.hit_test(press.0, press.1) != Some(window) || self.modal_child(window).is_some() {
            return Err(StackError::NotPointerTarget);
        }
        self.capture = Some(PointerCapture {
            window,
            press,
            bounds: self.windows[self.index(window)?].bounds,
        });
        Ok(())
    }

    pub fn release_pointer(
        &mut self,
        client: ClientId,
        window: WindowId,
    ) -> Result<(), StackError> {
        self.authorize(client, window)?;
        if !self.capture.is_some_and(|capture| capture.window == window) {
            return Err(StackError::NoCapture);
        }
        self.capture = None;
        Ok(())
    }

    pub(crate) const fn pointer_capture(&self) -> Option<PointerCapture> {
        self.capture
    }

    /// Cancel capture after input reset or another compositor-owned event.
    pub fn cancel_pointer_capture(&mut self) {
        self.capture = None;
    }

    /// Route by capture first, then by current output hit. Captured points
    /// may lie outside the output or window and remain signed. A topmost hit
    /// on a blocked parent does not deliver input or fall through.
    pub fn pointer_target(&self, x: i32, y: i32) -> Result<Option<PointerTarget>, StackError> {
        let target = self
            .capture
            .map(|capture| capture.window)
            .or_else(|| self.hit_test(u32::try_from(x).ok()?, u32::try_from(y).ok()?));
        let Some(id) = target else {
            return Ok(None);
        };
        if self.modal_child(id).is_some() {
            return Ok(None);
        }
        let window = self.windows[self.index(id)?];
        let Some(client) = window.owner else {
            return Ok(None);
        };
        let x = x
            .checked_sub(window.bounds.x)
            .ok_or(StackError::PointerCoordinate)?;
        let y = y
            .checked_sub(window.bounds.y)
            .ok_or(StackError::PointerCoordinate)?;
        Ok(Some(PointerTarget {
            client,
            window: id,
            x,
            y,
        }))
    }

    fn cancel_capture_for(&mut self, window: WindowId) {
        if self.capture.is_some_and(|capture| capture.window == window) {
            self.cancel_pointer_capture();
        }
    }

    pub fn clipped_bounds(&self, id: WindowId) -> Result<Option<Coverage>, StackError> {
        let window = self.windows[self.index(id)?];
        Ok(self.clip(window))
    }

    /// Return the frontmost visible rectangular hit in output coordinates.
    /// Right and bottom edges are exclusive.
    pub fn hit_test(&self, x: u32, y: u32) -> Option<WindowId> {
        if x >= self.output.0 || y >= self.output.1 {
            return None;
        }
        self.windows().iter().rev().find_map(|window| {
            let bounds = self.clip(*window)?;
            (x >= bounds.x
                && x < bounds.x + bounds.width
                && y >= bounds.y
                && y < bounds.y + bounds.height)
                .then_some(window.id)
        })
    }

    fn modal_child(&self, parent: WindowId) -> Option<WindowId> {
        self.windows()
            .iter()
            .find(|window| window.modal_parent == Some(parent))
            .map(|window| window.id)
    }

    fn index(&self, id: WindowId) -> Result<usize, StackError> {
        self.windows()
            .iter()
            .position(|window| window.id == id)
            .ok_or(StackError::Unknown)
    }

    fn update_bounds(&mut self, index: usize, bounds: Rect) -> Result<(), StackError> {
        if bounds.width == 0 || bounds.height == 0 {
            return Err(StackError::EmptyBounds);
        }
        let window = &mut self.windows[index];
        if window.bounds != bounds && window.visible {
            self.damage.mark_transition(window.bounds, bounds);
        }
        window.bounds = bounds;
        Ok(())
    }

    fn mark_visible(&mut self, window: Window) {
        if window.visible {
            self.damage.mark(window.bounds);
        }
    }

    fn restore_focus(&mut self) {
        let next = self
            .windows()
            .iter()
            .rev()
            .find(|window| window.visible)
            .map(|window| window.id);
        self.set_focus(next);
    }

    fn set_focus(&mut self, next: Option<WindowId>) {
        if self.focused != next {
            for id in [self.focused, next].into_iter().flatten() {
                if let Ok(index) = self.index(id) {
                    self.mark_visible(self.windows[index]);
                }
            }
            self.focused = next;
        }
    }

    fn clip(&self, window: Window) -> Option<Coverage> {
        if !window.visible {
            return None;
        }
        let bounds = window.bounds;
        let left = i64::from(bounds.x).max(0);
        let top = i64::from(bounds.y).max(0);
        let right = (i64::from(bounds.x) + i64::from(bounds.width)).min(i64::from(self.output.0));
        let bottom = (i64::from(bounds.y) + i64::from(bounds.height)).min(i64::from(self.output.1));
        if left >= right || top >= bottom {
            return None;
        }
        Some(Coverage {
            x: left as u32,
            y: top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        })
    }
}

#[cfg(test)]
mod tests;
