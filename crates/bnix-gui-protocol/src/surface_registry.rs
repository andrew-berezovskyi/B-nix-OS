//! Bounded surface attachment generations for a compositor-owned session.

use crate::{
    damage::{Damage, DamageError, Region},
    input_router::{InputRouter, Receiver, RouteError},
    surface::Surface,
};

pub const MAX_SURFACES: usize = 32;

/// A slot and generation local to one registry. The compositor must select
/// the owning session before using a key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SurfaceKey {
    slot: usize,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistryError {
    Capacity,
    GenerationExhausted,
    Stale,
    ReceiverRequired,
    WrongOwner,
    Endpoint(RouteError),
    Damage(DamageError),
}

/// An advisory content cursor. The renderer owns shell, move and resize cursors.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CursorPreference {
    #[default]
    Default,
    Arrow,
    Text,
    Link,
    NotAllowed,
}

#[derive(Clone, Copy)]
struct Attachment {
    generation: u64,
    descriptor: Surface,
    owner: Option<Receiver>,
    cursor: CursorPreference,
}

/// Validated damage remains tied to the original attachment. Recheck it
/// with [SurfaceRegistry::current_regions] or
/// [SurfaceRegistry::current_regions_for_receiver] immediately before use.
pub struct AcceptedDamage {
    key: SurfaceKey,
    damage: Damage,
}

/// Attachment state local to one compositor session. Receiver-aware calls
/// must use that session's own live input router and the endpoint identity
/// authenticated by the caller. Neither local identity is a wire capability.
pub struct SurfaceRegistry {
    slots: [Option<Attachment>; MAX_SURFACES],
    next_generation: Option<u64>,
}

impl Default for SurfaceRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SurfaceRegistry {
    pub const fn new() -> Self {
        Self {
            slots: [None; MAX_SURFACES],
            next_generation: Some(1),
        }
    }

    pub fn attach(&mut self, descriptor: Surface) -> Result<SurfaceKey, RegistryError> {
        self.attach_with_owner(descriptor, None)
    }

    /// Bind a new attachment to an authenticated live receiver.
    pub fn attach_for_receiver(
        &mut self,
        router: &InputRouter,
        owner: Receiver,
        descriptor: Surface,
    ) -> Result<SurfaceKey, RegistryError> {
        router
            .require_live(owner)
            .map_err(RegistryError::Endpoint)?;
        self.attach_with_owner(descriptor, Some(owner))
    }

    fn attach_with_owner(
        &mut self,
        descriptor: Surface,
        owner: Option<Receiver>,
    ) -> Result<SurfaceKey, RegistryError> {
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(RegistryError::Capacity)?;
        self.install(slot, descriptor, owner)
    }

    /// Replace a compositor-owned attachment. Failure leaves it unchanged.
    pub fn replace(
        &mut self,
        key: SurfaceKey,
        descriptor: Surface,
    ) -> Result<SurfaceKey, RegistryError> {
        if self.current_attachment(key)?.owner.is_some() {
            return Err(RegistryError::ReceiverRequired);
        }
        self.install(key.slot, descriptor, None)
    }

    /// Replace a live receiver's exact attachment and reset its cursor.
    pub fn replace_for_receiver(
        &mut self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
        descriptor: Surface,
    ) -> Result<SurfaceKey, RegistryError> {
        self.owned_attachment(router, owner, key)?;
        self.install(key.slot, descriptor, Some(owner))
    }

    /// Reclaim receiver attachments after the session marks those endpoints
    /// disconnected. Unfocused, locked and compositor-owned entries stay.
    /// The caller independently retires any backing resources.
    pub fn prune_disconnected(&mut self, router: &InputRouter) -> usize {
        let mut removed = 0;
        for slot in &mut self.slots {
            if slot
                .and_then(|attachment| attachment.owner)
                .is_some_and(|owner| router.require_live(owner).is_err())
            {
                *slot = None;
                removed += 1;
            }
        }
        removed
    }

    pub fn set_cursor_preference(
        &mut self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
        cursor: CursorPreference,
    ) -> Result<(), RegistryError> {
        let attachment = self.cursor_attachment(router, owner, key)?;
        self.slots[key.slot] = Some(Attachment {
            cursor,
            ..attachment
        });
        Ok(())
    }

    /// Read immediately before resolving the intent of a live hovered surface.
    /// The compositor verifies hit ownership and trusted decoration separately.
    pub fn cursor_preference(
        &self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
    ) -> Result<CursorPreference, RegistryError> {
        Ok(self.cursor_attachment(router, owner, key)?.cursor)
    }

    pub fn detach(&mut self, key: SurfaceKey) -> Result<(), RegistryError> {
        self.descriptor(key)?;
        self.slots[key.slot] = None;
        Ok(())
    }

    pub fn descriptor(&self, key: SurfaceKey) -> Result<Surface, RegistryError> {
        Ok(self.current_attachment(key)?.descriptor)
    }

    pub(crate) fn receiver_descriptor(
        &self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
    ) -> Result<Surface, RegistryError> {
        Ok(self.owned_attachment(router, owner, key)?.descriptor)
    }

    fn current_attachment(&self, key: SurfaceKey) -> Result<Attachment, RegistryError> {
        self.slots[key.slot]
            .filter(|attachment| attachment.generation == key.generation)
            .ok_or(RegistryError::Stale)
    }

    fn owned_attachment(
        &self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
    ) -> Result<Attachment, RegistryError> {
        router
            .require_live(owner)
            .map_err(RegistryError::Endpoint)?;
        let attachment = self.current_attachment(key)?;
        if attachment.owner != Some(owner) {
            return Err(RegistryError::WrongOwner);
        }
        Ok(attachment)
    }

    fn cursor_attachment(
        &self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
    ) -> Result<Attachment, RegistryError> {
        if router.is_locked() {
            return Err(RegistryError::Endpoint(RouteError::Locked));
        }
        self.owned_attachment(router, owner, key)
    }

    /// Decode damage for a compositor-owned attachment.
    pub fn accept_damage(
        &self,
        key: SurfaceKey,
        bytes: &[u8],
        limit: usize,
    ) -> Result<AcceptedDamage, RegistryError> {
        let attachment = self.current_attachment(key)?;
        if attachment.owner.is_some() {
            return Err(RegistryError::ReceiverRequired);
        }
        Self::decode_damage(key, attachment, bytes, limit)
    }

    /// Verify the authenticated producer before decoding its damage frame.
    /// The local key stays outside the wire frame. A renderer separately
    /// controls visibility and the lifetime of the referenced pixels.
    pub fn accept_damage_for_receiver(
        &self,
        router: &InputRouter,
        owner: Receiver,
        key: SurfaceKey,
        bytes: &[u8],
        limit: usize,
    ) -> Result<AcceptedDamage, RegistryError> {
        let attachment = self.owned_attachment(router, owner, key)?;
        Self::decode_damage(key, attachment, bytes, limit)
    }

    /// Recheck compositor-owned queued damage immediately before use.
    pub fn current_regions<'a>(
        &'a self,
        pending: &'a AcceptedDamage,
    ) -> Result<&'a [Region], RegistryError> {
        if self.current_attachment(pending.key)?.owner.is_some() {
            return Err(RegistryError::ReceiverRequired);
        }
        Ok(pending.damage.regions())
    }

    /// Recheck receiver damage before use, even before disconnect pruning.
    /// Both the attachment and the receiver stay borrowed with the regions.
    pub fn current_regions_for_receiver<'a>(
        &'a self,
        router: &'a InputRouter,
        pending: &'a AcceptedDamage,
    ) -> Result<&'a [Region], RegistryError> {
        let owner = self
            .current_attachment(pending.key)?
            .owner
            .ok_or(RegistryError::WrongOwner)?;
        router
            .require_live(owner)
            .map_err(RegistryError::Endpoint)?;
        Ok(pending.damage.regions())
    }

    fn decode_damage(
        key: SurfaceKey,
        attachment: Attachment,
        bytes: &[u8],
        limit: usize,
    ) -> Result<AcceptedDamage, RegistryError> {
        let damage =
            Damage::decode(bytes, attachment.descriptor, limit).map_err(RegistryError::Damage)?;
        Ok(AcceptedDamage { key, damage })
    }

    fn install(
        &mut self,
        slot: usize,
        descriptor: Surface,
        owner: Option<Receiver>,
    ) -> Result<SurfaceKey, RegistryError> {
        let generation = self
            .next_generation
            .ok_or(RegistryError::GenerationExhausted)?;
        self.next_generation = generation.checked_add(1);
        self.slots[slot] = Some(Attachment {
            generation,
            descriptor,
            owner,
            cursor: CursorPreference::Default,
        });
        Ok(SurfaceKey { slot, generation })
    }
}

#[cfg(test)]
mod tests;
