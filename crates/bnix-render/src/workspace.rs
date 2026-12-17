//! Bounded workspace selection and painter-order overview for one session.

use crate::window_stack::{MAX_WINDOWS, Window, WindowId, WindowStack};

mod definitions;

pub use definitions::{DefinitionsError, MAX_WORKSPACE_DEFINITIONS_BYTES};

pub const MAX_WORKSPACES: usize = 8;
pub const MAX_WORKSPACE_NAME_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkspaceId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Capacity,
    IdentityExhausted,
    UnknownWorkspace,
    InvalidName,
    InvalidOrder,
    DuplicateWorkspace,
    OccupiedWorkspace,
    LastWorkspace,
    UnknownWindow,
    TrackedWindow,
    ModalWindow,
    InvalidMinimizedRoots,
    UnavailableFocus,
}

#[derive(Clone, Copy)]
struct Workspace {
    id: WorkspaceId,
    remembered: Option<WindowId>,
    name: [u8; MAX_WORKSPACE_NAME_BYTES],
    name_len: usize,
}

#[derive(Clone, Copy)]
struct Membership {
    window: WindowId,
    workspace: WorkspaceId,
}

/// The caller owns the session and may only pass its own window stack.
/// This model never maps buffers, exposes screen previews or changes painter order.
pub struct Workspaces {
    workspaces: [Workspace; MAX_WORKSPACES],
    count: usize,
    active: usize,
    next_id: u64,
    members: [Option<Membership>; MAX_WINDOWS],
}

impl Default for Workspaces {
    fn default() -> Self {
        Self::new()
    }
}

impl Workspaces {
    pub const fn new() -> Self {
        const FIRST: Workspace = Workspace {
            id: WorkspaceId(1),
            remembered: None,
            name: [0; MAX_WORKSPACE_NAME_BYTES],
            name_len: 0,
        };
        Self {
            workspaces: [FIRST; MAX_WORKSPACES],
            count: 1,
            active: 0,
            next_id: 2,
            members: [None; MAX_WINDOWS],
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = WorkspaceId> + '_ {
        self.workspaces[..self.count]
            .iter()
            .map(|workspace| workspace.id)
    }

    pub const fn active(&self) -> WorkspaceId {
        self.workspaces[self.active].id
    }

    pub fn create(&mut self) -> Result<WorkspaceId, Error> {
        if self.count == MAX_WORKSPACES {
            return Err(Error::Capacity);
        }
        let id = WorkspaceId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(Error::IdentityExhausted)?;
        self.workspaces[self.count] = Workspace {
            id,
            remembered: None,
            name: [0; MAX_WORKSPACE_NAME_BYTES],
            name_len: 0,
        };
        self.count += 1;
        Ok(id)
    }

    /// Return the explicit name. An unnamed workspace uses a caller-localized
    /// caption. Caption generation and persistence are outside the model.
    pub fn custom_name(&self, id: WorkspaceId) -> Result<Option<&str>, Error> {
        let workspace = &self.workspaces[self.index(id)?];
        Ok((workspace.name_len != 0).then(|| {
            core::str::from_utf8(&workspace.name[..workspace.name_len])
                .expect("workspace names are stored from validated strings")
        }))
    }

    /// Set a single-line name, or clear it with None. Equal names are allowed
    /// because workspace selection uses only stable IDs.
    pub fn rename(&mut self, id: WorkspaceId, name: Option<&str>) -> Result<(), Error> {
        let index = self.index(id)?;
        if name.is_some_and(|name| {
            name.len() > MAX_WORKSPACE_NAME_BYTES
                || name.trim().is_empty()
                || name
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
        }) {
            return Err(Error::InvalidName);
        }
        let name = name.unwrap_or_default().as_bytes();
        let workspace = &mut self.workspaces[index];
        workspace.name.fill(0);
        workspace.name[..name.len()].copy_from_slice(name);
        workspace.name_len = name.len();
        Ok(())
    }

    /// Change the cycle and display order using a complete list of current IDs.
    /// The active ID, memberships and remembered focus stay with their workspace.
    /// All validation completes before the current order changes.
    pub fn reorder(&mut self, order: &[WorkspaceId]) -> Result<(), Error> {
        if order.len() != self.count {
            return Err(Error::InvalidOrder);
        }
        let mut seen = [false; MAX_WORKSPACES];
        let mut reordered = self.workspaces;
        let mut active = self.active;
        for (position, &id) in order.iter().enumerate() {
            let index = self.index(id)?;
            if seen[index] {
                return Err(Error::DuplicateWorkspace);
            }
            seen[index] = true;
            reordered[position] = self.workspaces[index];
            if self.active == index {
                active = position;
            }
        }
        self.workspaces = reordered;
        self.active = active;
        Ok(())
    }

    /// Remove an empty workspace. Removing the active one selects its next
    /// survivor, or the previous survivor if it was the last in order.
    pub fn remove(&mut self, workspace: WorkspaceId) -> Result<(), Error> {
        let index = self.index(workspace)?;
        if self.count == 1 {
            return Err(Error::LastWorkspace);
        }
        if self
            .members
            .iter()
            .flatten()
            .any(|entry| entry.workspace == workspace)
        {
            return Err(Error::OccupiedWorkspace);
        }
        self.workspaces.copy_within(index + 1..self.count, index);
        self.count -= 1;
        if self.active > index {
            self.active -= 1;
        } else if self.active == index {
            self.active = index.min(self.count - 1);
        }
        Ok(())
    }

    pub fn select(&mut self, workspace: WorkspaceId) -> Result<(), Error> {
        self.active = self.index(workspace)?;
        Ok(())
    }

    /// Select and display a workspace in one compositor operation. The caller
    /// supplies the destination's minimized top-level windows. Other tracked
    /// families are hidden. The operation leaves untracked visibility alone.
    ///
    /// Invalid destination, stale membership or invalid minimized roots leave
    /// selection, focus and scene damage unchanged. Callers may prune closed
    /// members before retrying. The return value is the destination's chosen
    /// keyboard target, if any. Untracked focus can remain on an empty workspace.
    pub fn activate_workspace(
        &mut self,
        stack: &mut WindowStack,
        destination: WorkspaceId,
        minimized_roots: &[WindowId],
    ) -> Result<Option<WindowId>, Error> {
        let index = self.index(destination)?;
        if minimized_roots.len() > MAX_WINDOWS
            || minimized_roots.iter().enumerate().any(|(index, root)| {
                !self.contains_root(*root, destination) || minimized_roots[..index].contains(root)
            })
        {
            return Err(Error::InvalidMinimizedRoots);
        }
        for member in self.members.iter().flatten() {
            if stack
                .focus_root(member.window)
                .map_err(|_| Error::UnknownWindow)?
                != member.window
            {
                return Err(Error::ModalWindow);
            }
        }

        if let Some(root) = stack.focused_root()
            && self.contains_root(root, self.active())
        {
            self.workspaces[self.active].remembered = Some(root);
        }
        for member in self.members.iter().flatten() {
            let visible =
                member.workspace == destination && !minimized_roots.contains(&member.window);
            // Preflight checked every root. Visibility changes cannot alter
            // identities or membership while this operation owns the stack.
            stack
                .set_family_visible(member.window, visible)
                .expect("validated live root");
        }
        self.active = index;
        let target = self
            .preferred_focus(stack, destination)
            .expect("validated workspace");
        if let Some(target) = target {
            stack.focus(target).expect("visible focus target");
        }
        Ok(target)
    }

    /// Find the wrapped neighbor without changing focus or selection.
    pub fn adjacent(&self, direction: Direction) -> WorkspaceId {
        self.workspaces[self.adjacent_index(direction)].id
    }

    pub fn cycle(&mut self, direction: Direction) -> WorkspaceId {
        self.active = self.adjacent_index(direction);
        self.active()
    }

    fn adjacent_index(&self, direction: Direction) -> usize {
        match direction {
            Direction::Previous => (self.active + self.count - 1) % self.count,
            Direction::Next => (self.active + 1) % self.count,
        }
    }

    /// Track a top-level window. Its modal descendants inherit membership.
    pub fn track(
        &mut self,
        stack: &WindowStack,
        window: WindowId,
        workspace: WorkspaceId,
    ) -> Result<(), Error> {
        self.index(workspace)?;
        if stack.focus_root(window).map_err(|_| Error::UnknownWindow)? != window {
            return Err(Error::ModalWindow);
        }
        if self
            .members
            .iter()
            .flatten()
            .any(|entry| entry.window == window)
        {
            return Err(Error::TrackedWindow);
        }
        let slot = self
            .members
            .iter_mut()
            .find(|entry| entry.is_none())
            .ok_or(Error::Capacity)?;
        *slot = Some(Membership { window, workspace });
        Ok(())
    }

    /// Move the exact focused family from the active workspace without
    /// switching desktops. The caller owns session and cover authorization.
    ///
    /// A stale focus leaf or a family outside the active workspace causes no
    /// changes. A valid move to the active workspace is a no-op. The moved
    /// family is hidden until the destination is activated explicitly.
    pub fn move_focused_family(
        &mut self,
        stack: &mut WindowStack,
        expected_leaf: WindowId,
        destination: WorkspaceId,
    ) -> Result<(), Error> {
        self.index(destination)?;
        if stack.focused() != Some(expected_leaf) {
            return Err(Error::UnavailableFocus);
        }
        let root = stack
            .focus_root(expected_leaf)
            .map_err(|_| Error::UnavailableFocus)?;
        let source = self.active();
        let slot = self
            .members
            .iter()
            .position(|member| {
                member.is_some_and(|entry| entry.window == root && entry.workspace == source)
            })
            .ok_or(Error::UnavailableFocus)?;
        if source == destination {
            return Ok(());
        }

        // A visibility error occurs before mutating the modal family. After a
        // successful hide the already-validated membership can be committed.
        stack
            .set_family_visible(root, false)
            .map_err(|_| Error::UnknownWindow)?;
        self.members[slot] = Some(Membership {
            window: root,
            workspace: destination,
        });
        self.forget_focus(root);
        Ok(())
    }

    /// Move a top-level window and its modal chain as one workspace entry.
    /// The caller applies visibility and focus changes independently.
    pub fn move_window(
        &mut self,
        stack: &WindowStack,
        window: WindowId,
        workspace: WorkspaceId,
    ) -> Result<(), Error> {
        self.index(workspace)?;
        if stack.focus_root(window).map_err(|_| Error::UnknownWindow)? != window {
            return Err(Error::ModalWindow);
        }
        let member = self
            .members
            .iter_mut()
            .flatten()
            .find(|entry| entry.window == window)
            .ok_or(Error::UnknownWindow)?;
        if member.workspace != workspace {
            member.workspace = workspace;
            self.forget_focus(window);
        }
        Ok(())
    }

    /// Drop closed or disconnected windows before reusing membership slots.
    pub fn prune_closed(&mut self, stack: &WindowStack) {
        for index in 0..MAX_WINDOWS {
            if let Some(member) = self.members[index]
                && !stack
                    .windows()
                    .iter()
                    .any(|window| window.id == member.window)
            {
                self.members[index] = None;
                self.forget_focus(member.window);
            }
        }
    }

    /// Enumerate live members and their modal descendants in painter order.
    /// Hidden top-level windows retain their visibility flags.
    pub fn overview<'a>(
        &'a self,
        stack: &'a WindowStack,
        workspace: WorkspaceId,
    ) -> Result<impl DoubleEndedIterator<Item = &'a Window>, Error> {
        self.index(workspace)?;
        Ok(stack.windows().iter().filter(move |window| {
            stack
                .focus_root(window.id)
                .is_ok_and(|root| self.contains_root(root, workspace))
        }))
    }

    /// Remember the top-level identity so closing a modal does not lose focus.
    pub fn remember_focus(&mut self, stack: &WindowStack, window: WindowId) -> Result<(), Error> {
        let root = stack
            .focus_root(window)
            .map_err(|_| Error::UnavailableFocus)?;
        if !self.contains_root(root, self.active()) || stack.focus_target(window).is_err() {
            return Err(Error::UnavailableFocus);
        }
        self.workspaces[self.active].remembered = Some(root);
        Ok(())
    }

    /// Prefer the remembered visible root, otherwise the frontmost visible
    /// member. In either case return the current modal leaf when present.
    pub fn preferred_focus(
        &self,
        stack: &WindowStack,
        workspace: WorkspaceId,
    ) -> Result<Option<WindowId>, Error> {
        let index = self.index(workspace)?;
        if let Some(target) = self.workspaces[index]
            .remembered
            .and_then(|root| stack.focus_target(root).ok())
        {
            return Ok(Some(target));
        }
        Ok(self
            .overview(stack, workspace)?
            .rev()
            .find_map(|window| stack.focus_target(window.id).ok()))
    }

    /// Pick a keyboard focus target from the active workspace. The order
    /// follows top-level membership slots and survives raising windows in
    /// the stack. Modal descendants share their root's slot. Hidden and
    /// closed members are skipped even before the caller prunes closed slots.
    ///
    /// Wrap at either end. With no eligible current focus, start at the
    /// first member in the requested direction. The caller applies focus.
    pub fn next_window(&self, stack: &WindowStack, direction: Direction) -> Option<WindowId> {
        let eligible = self
            .members
            .iter()
            .flatten()
            .filter(|member| member.workspace == self.active())
            .map(|member| member.window)
            .filter(|&id| {
                stack
                    .windows()
                    .iter()
                    .any(|window| window.id == id && window.visible)
            });
        let focused = stack.focused_root();
        let root = match direction {
            Direction::Next => step(eligible, focused),
            Direction::Previous => step(eligible.rev(), focused),
        }?;
        stack.focus_target(root).ok()
    }

    fn contains_root(&self, root: WindowId, workspace: WorkspaceId) -> bool {
        self.members
            .iter()
            .flatten()
            .any(|entry| entry.window == root && entry.workspace == workspace)
    }

    fn index(&self, workspace: WorkspaceId) -> Result<usize, Error> {
        self.ids()
            .position(|id| id == workspace)
            .ok_or(Error::UnknownWorkspace)
    }

    fn forget_focus(&mut self, window: WindowId) {
        for workspace in &mut self.workspaces[..self.count] {
            if workspace.remembered == Some(window) {
                workspace.remembered = None;
            }
        }
    }
}

fn step(
    mut eligible: impl Iterator<Item = WindowId>,
    focused: Option<WindowId>,
) -> Option<WindowId> {
    let first = eligible.next()?;
    if Some(first) != focused {
        let _ = eligible.find(|id| Some(*id) == focused);
    }
    eligible.next().or(Some(first))
}

#[cfg(test)]
mod tests;
