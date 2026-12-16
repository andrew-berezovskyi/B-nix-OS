//! Bounded surface attachment generations for a compositor-owned session.

use crate::{
    damage::{Damage, DamageError, Region},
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
    Damage(DamageError),
}

#[derive(Clone, Copy)]
struct Attachment {
    generation: u64,
    descriptor: Surface,
}

/// Validated damage remains tied to the original attachment. Use
/// `SurfaceRegistry::current_regions` immediately before consuming it.
pub struct AcceptedDamage {
    key: SurfaceKey,
    damage: Damage,
}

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
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(RegistryError::Capacity)?;
        self.install(slot, descriptor)
    }

    /// Replacing storage or changing geometry invalidates the old attachment.
    /// Failure leaves the existing key and descriptor unchanged.
    pub fn replace(
        &mut self,
        key: SurfaceKey,
        descriptor: Surface,
    ) -> Result<SurfaceKey, RegistryError> {
        self.descriptor(key)?;
        self.install(key.slot, descriptor)
    }

    pub fn detach(&mut self, key: SurfaceKey) -> Result<(), RegistryError> {
        self.descriptor(key)?;
        self.slots[key.slot] = None;
        Ok(())
    }

    pub fn descriptor(&self, key: SurfaceKey) -> Result<Surface, RegistryError> {
        self.slots[key.slot]
            .filter(|attachment| attachment.generation == key.generation)
            .map(|attachment| attachment.descriptor)
            .ok_or(RegistryError::Stale)
    }

    /// Decode within the live attachment's dimensions. The key is compositor
    /// state and does not consume any new field in the wire frame.
    pub fn accept_damage(
        &self,
        key: SurfaceKey,
        bytes: &[u8],
        limit: usize,
    ) -> Result<AcceptedDamage, RegistryError> {
        let descriptor = self.descriptor(key)?;
        let damage = Damage::decode(bytes, descriptor, limit).map_err(RegistryError::Damage)?;
        Ok(AcceptedDamage { key, damage })
    }

    /// Recheck queued damage when consuming it. The borrow keeps the
    /// attachment from changing while these regions are in use.
    pub fn current_regions<'a>(
        &'a self,
        pending: &'a AcceptedDamage,
    ) -> Result<&'a [Region], RegistryError> {
        self.descriptor(pending.key)?;
        Ok(pending.damage.regions())
    }

    fn install(&mut self, slot: usize, descriptor: Surface) -> Result<SurfaceKey, RegistryError> {
        let generation = self
            .next_generation
            .ok_or(RegistryError::GenerationExhausted)?;
        self.next_generation = generation.checked_add(1);
        self.slots[slot] = Some(Attachment {
            generation,
            descriptor,
        });
        Ok(SurfaceKey { slot, generation })
    }
}

#[cfg(test)]
mod tests;
