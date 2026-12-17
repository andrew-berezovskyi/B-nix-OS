//! Bounded workspace selection and painter-order overview for one session.

use crate::window_stack::{MAX_WINDOWS, Window, WindowId, WindowStack};

pub const MAX_WORKSPACES: usize = 8;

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
    OccupiedWorkspace,
    LastWorkspace,
    UnknownWindow,
    TrackedWindow,
    UnavailableFocus,
}

#[derive(Clone, Copy)]
struct Workspace {
    id: WorkspaceId,
    remembered: Option<WindowId>,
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
        };
        self.count += 1;
        Ok(id)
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

    pub fn cycle(&mut self, direction: Direction) -> WorkspaceId {
        self.active = match direction {
            Direction::Previous => (self.active + self.count - 1) % self.count,
            Direction::Next => (self.active + 1) % self.count,
        };
        self.active()
    }

    pub fn track(
        &mut self,
        stack: &WindowStack,
        window: WindowId,
        workspace: WorkspaceId,
    ) -> Result<(), Error> {
        self.index(workspace)?;
        if !stack.windows().iter().any(|entry| entry.id == window) {
            return Err(Error::UnknownWindow);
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

    /// Change only membership. The window identity, ownership and painter
    /// order remain in the compositor's window stack.
    pub fn move_window(
        &mut self,
        stack: &WindowStack,
        window: WindowId,
        workspace: WorkspaceId,
    ) -> Result<(), Error> {
        self.index(workspace)?;
        if !stack.windows().iter().any(|entry| entry.id == window) {
            return Err(Error::UnknownWindow);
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

    /// Enumerate only live members in back-to-front painter order. Hidden
    /// members retain their visibility flag for an overview to handle.
    pub fn overview<'a>(
        &'a self,
        stack: &'a WindowStack,
        workspace: WorkspaceId,
    ) -> Result<impl DoubleEndedIterator<Item = &'a Window>, Error> {
        self.index(workspace)?;
        Ok(stack.windows().iter().filter(move |window| {
            self.members
                .iter()
                .flatten()
                .any(|entry| entry.window == window.id && entry.workspace == workspace)
        }))
    }

    pub fn remember_focus(&mut self, stack: &WindowStack, window: WindowId) -> Result<(), Error> {
        if !self
            .overview(stack, self.active())?
            .any(|entry| entry.id == window && entry.visible)
        {
            return Err(Error::UnavailableFocus);
        }
        self.workspaces[self.active].remembered = Some(window);
        Ok(())
    }

    /// Prefer the saved live visible member, otherwise the frontmost live
    /// visible member. The compositor applies the focus as a separate action.
    pub fn preferred_focus(
        &self,
        stack: &WindowStack,
        workspace: WorkspaceId,
    ) -> Result<Option<WindowId>, Error> {
        let index = self.index(workspace)?;
        let remembered = self.workspaces[index].remembered;
        let mut visible = self
            .overview(stack, workspace)?
            .rev()
            .filter(|window| window.visible);
        let foremost = visible.next().map(|entry| entry.id);
        if let Some(id) = remembered
            && (foremost == Some(id) || visible.any(|entry| entry.id == id))
        {
            return Ok(Some(id));
        }
        Ok(foremost)
    }

    /// Pick a keyboard focus target from the active workspace. The order
    /// follows membership slots and survives raising windows in the stack.
    /// Tracking a new window fills the first free slot. Hidden and closed
    /// members are skipped, even before the caller prunes closed slots.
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
        match direction {
            Direction::Next => step(eligible, stack.focused()),
            Direction::Previous => step(eligible.rev(), stack.focused()),
        }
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
