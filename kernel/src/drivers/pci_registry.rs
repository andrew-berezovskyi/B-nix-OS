//! Bounded bookkeeping for independently authorized PCI resource claims.
//!
//! Bus enumeration and identity observation never confer a claim. A trusted
//! driver supplies its verified endpoint identity and exclusively reserved
//! resources. A lease records those resources until that driver independently
//! proves teardown. This module does not observe or modify any PCI device.

use core::num::NonZeroU64;

use super::{Bdf, NO_VENDOR};

const MEMORY_RANGES: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Identity {
    pub address: Bdf,
    pub vendor: u16,
    pub device: u16,
}

/// An exclusive reservation of all endpoint positions on this inclusive
/// subordinate bus span. Ordinary shared bus membership reserves no route.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ExclusiveRoute {
    pub first: u8,
    pub last: u8,
}

impl ExclusiveRoute {
    fn contains(self, bus: u8) -> bool {
        (self.first..=self.last).contains(&bus)
    }

    fn overlaps(self, other: Self) -> bool {
        self.first <= other.last && other.first <= self.last
    }
}

/// An exclusive, half-open physical PCI memory aperture. Port I/O and
/// shared routing observations are outside this memory-resource model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MemoryRange {
    pub start: u64,
    pub end: u64,
}

impl MemoryRange {
    fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Resources {
    pub endpoint: Identity,
    pub route: Option<ExclusiveRoute>,
    pub memory: [Option<MemoryRange>; MEMORY_RANGES],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ClaimError {
    InvalidIdentity,
    InvalidRoute,
    InvalidMemory,
    DuplicateEndpoint,
    RouteConflict,
    MemoryConflict,
    Capacity,
    GenerationExhausted,
}

impl Resources {
    fn validate(self) -> Result<(), ClaimError> {
        let address = self.endpoint.address;
        if address.selector(0).is_none() || self.endpoint.vendor == NO_VENDOR {
            return Err(ClaimError::InvalidIdentity);
        }
        if let Some(route) = self.route {
            if route.first == 0 || !route.contains(address.bus) {
                return Err(ClaimError::InvalidRoute);
            }
        }
        for (index, range) in self.memory.iter().enumerate() {
            let Some(range) = range else { continue };
            if range.start >= range.end
                || self.memory[..index]
                    .iter()
                    .flatten()
                    .any(|other| range.overlaps(*other))
            {
                return Err(ClaimError::InvalidMemory);
            }
        }
        Ok(())
    }

    fn check_conflict(self, other: Self) -> Result<(), ClaimError> {
        // The physical BDF is unique even if later configuration reads
        // describe a different endpoint identity at the same position.
        if self.endpoint.address == other.endpoint.address {
            return Err(ClaimError::DuplicateEndpoint);
        }
        if self
            .route
            .is_some_and(|route| route.contains(other.endpoint.address.bus))
            || other
                .route
                .is_some_and(|route| route.contains(self.endpoint.address.bus))
            || matches!((self.route, other.route), (Some(a), Some(b)) if a.overlaps(b))
        {
            return Err(ClaimError::RouteConflict);
        }
        if self.memory.iter().flatten().any(|range| {
            other
                .memory
                .iter()
                .flatten()
                .any(|other| range.overlaps(*other))
        }) {
            return Err(ClaimError::MemoryConflict);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Claim {
    registry: NonZeroU64,
    generation: NonZeroU64,
    slot: usize,
}

impl Claim {
    pub(super) fn generation(self) -> NonZeroU64 {
        self.generation
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Entry {
    claim: Claim,
    resources: Resources,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ReleaseError {
    Foreign,
    Stale,
}

pub(crate) struct Registry<const N: usize> {
    identity: NonZeroU64,
    next_generation: NonZeroU64,
    entries: [Option<Entry>; N],
}

impl<const N: usize> Registry<N> {
    /// The trusted lifecycle owner supplies a distinct registry identity for
    /// each live authority. Tokens remain internal to that owner/boot.
    pub(crate) fn new(identity: NonZeroU64) -> Self {
        Self {
            identity,
            next_generation: NonZeroU64::MIN,
            entries: [None; N],
        }
    }

    pub(crate) fn active_count(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub(super) fn claim(&mut self, resources: Resources) -> Result<Claim, ClaimError> {
        resources.validate()?;
        for entry in self.entries.iter().flatten() {
            resources.check_conflict(entry.resources)?;
        }
        let slot = self
            .entries
            .iter()
            .position(Option::is_none)
            .ok_or(ClaimError::Capacity)?;
        let next = self
            .next_generation
            .checked_add(1)
            .ok_or(ClaimError::GenerationExhausted)?;
        let claim = Claim {
            registry: self.identity,
            generation: self.next_generation,
            slot,
        };
        self.entries[slot] = Some(Entry { claim, resources });
        self.next_generation = next;
        Ok(claim)
    }

    /// Retire only after independent device reset, command/BAR/MMIO/DMA
    /// release and relevant configuration restoration have succeeded.
    /// This method performs no hardware action. An uncertain driver
    /// cleanup must retain the claim and fail closed.
    pub(super) fn retire(&mut self, claim: Claim) -> Result<Resources, ReleaseError> {
        if claim.registry != self.identity {
            return Err(ReleaseError::Foreign);
        }
        let entry = self
            .entries
            .get_mut(claim.slot)
            .filter(|entry| entry.is_some_and(|entry| entry.claim == claim))
            .ok_or(ReleaseError::Stale)?;
        Ok(entry.take().expect("verified active claim").resources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(bus: u8, device: u8, start: u64, end: u64) -> Resources {
        Resources {
            endpoint: Identity {
                address: Bdf {
                    bus,
                    device,
                    function: 0,
                },
                vendor: 0x1af4,
                device: 0x1042,
            },
            route: None,
            memory: [
                Some(MemoryRange { start, end }),
                None,
                None,
                None,
                None,
                None,
            ],
        }
    }

    #[test]
    fn shared_bus_and_vendor_device_id_do_not_conflict() {
        let mut registry = Registry::<2>::new(NonZeroU64::MIN);
        let a = resource(1, 0, 0x1000, 0x2000);
        let b = resource(1, 1, 0x2000, 0x3000);
        let first = registry.claim(a).unwrap();
        let second = registry.claim(b).unwrap();
        assert_eq!(first.generation().get(), 1);
        assert_eq!(second.generation().get(), 2);
        assert_eq!(registry.active_count(), 2);
        assert_eq!(registry.retire(first).unwrap(), a);
        assert_eq!(registry.retire(second).unwrap(), b);
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn exclusive_route_and_memory_conflicts_are_atomic() {
        let mut registry = Registry::<3>::new(NonZeroU64::MIN);
        let mut owner = resource(2, 0, 0x1000, 0x2000);
        owner.route = Some(ExclusiveRoute { first: 2, last: 4 });
        owner.memory[1] = Some(MemoryRange {
            start: 0x4000,
            end: 0x5000,
        });
        let first = registry.claim(owner).unwrap();
        let before = registry.entries;
        let next = registry.next_generation;
        let mut alias = resource(2, 0, 0x9000, 0xa000);
        alias.endpoint.vendor = 0x8086;
        assert_eq!(registry.claim(alias), Err(ClaimError::DuplicateEndpoint));
        assert_eq!(
            registry.claim(resource(4, 7, 0x8000, 0x9000)),
            Err(ClaimError::RouteConflict)
        );
        let mut crossing = resource(5, 0, 0x8000, 0x9000);
        crossing.route = Some(ExclusiveRoute { first: 4, last: 5 });
        assert_eq!(registry.claim(crossing), Err(ClaimError::RouteConflict));
        assert_eq!(
            registry.claim(resource(5, 0, 0x4fff, 0x5001)),
            Err(ClaimError::MemoryConflict)
        );
        assert_eq!(registry.entries, before);
        assert_eq!(registry.next_generation, next);

        let independent = resource(5, 0, 0x5000, 0x6000);
        let second = registry.claim(independent).unwrap();
        // Conversely an exclusive claim cannot absorb an existing shared-bus
        // endpoint. After its exact retirement the route becomes available.
        let mut covering = resource(6, 0, 0x7000, 0x8000);
        covering.route = Some(ExclusiveRoute { first: 5, last: 6 });
        assert_eq!(registry.claim(covering), Err(ClaimError::RouteConflict));
        assert_eq!(registry.retire(second).unwrap(), independent);
        assert!(registry.claim(covering).is_ok());
        assert_eq!(registry.retire(first).unwrap(), owner);
    }

    #[test]
    fn invalid_resources_and_capacity_preserve_generation_and_entries() {
        let mut registry = Registry::<1>::new(NonZeroU64::MIN);
        let valid = resource(1, 0, 0x1000, 0x2000);
        let mut invalid = valid;
        invalid.endpoint.address.function = 8;
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidIdentity));
        invalid = valid;
        invalid.endpoint.vendor = NO_VENDOR;
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidIdentity));
        invalid = valid;
        invalid.route = Some(ExclusiveRoute { first: 2, last: 3 });
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidRoute));
        invalid.route = Some(ExclusiveRoute { first: 1, last: 0 });
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidRoute));
        invalid.route = Some(ExclusiveRoute { first: 0, last: 1 });
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidRoute));
        invalid = valid;
        invalid.memory[1] = Some(MemoryRange {
            start: 0x1fff,
            end: 0x3000,
        });
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidMemory));
        invalid.memory[1] = Some(MemoryRange {
            start: u64::MAX,
            end: 0,
        });
        assert_eq!(registry.claim(invalid), Err(ClaimError::InvalidMemory));
        assert_eq!(registry.active_count(), 0);
        let first = registry.claim(valid).unwrap();
        assert_eq!(first.generation().get(), 1);
        let before = registry.entries;
        assert_eq!(
            registry.claim(resource(1, 1, 0x2000, 0x3000)),
            Err(ClaimError::Capacity)
        );
        assert_eq!(registry.active_count(), 1);
        assert_eq!(registry.entries, before);
        assert_eq!(registry.next_generation.get(), 2);
        assert_eq!(registry.retire(first), Ok(valid));
        registry.next_generation = NonZeroU64::MAX;
        assert_eq!(registry.claim(valid), Err(ClaimError::GenerationExhausted));
        assert_eq!(registry.active_count(), 0);
        assert_eq!(registry.next_generation, NonZeroU64::MAX);
    }

    #[test]
    fn stale_and_foreign_tokens_cannot_retire_current_resources() {
        let resources = resource(1, 0, 0x1000, 0x2000);
        let mut first = Registry::<1>::new(NonZeroU64::MIN);
        let mut second = Registry::<1>::new(NonZeroU64::new(2).unwrap());
        let old = first.claim(resources).unwrap();
        let foreign = second.claim(resources).unwrap();
        assert_eq!(first.retire(foreign), Err(ReleaseError::Foreign));
        assert_eq!(first.active_count(), 1);
        assert_eq!(first.retire(old).unwrap(), resources);
        let replacement = first.claim(resources).unwrap();
        assert_eq!(replacement.generation().get(), 2);
        let snapshot = first.entries;
        assert_eq!(first.retire(old), Err(ReleaseError::Stale));
        assert_eq!(first.entries, snapshot);
        assert_eq!(first.retire(replacement), Ok(resources));
        assert_eq!(first.retire(replacement), Err(ReleaseError::Stale));
        assert_eq!(second.retire(foreign), Ok(resources));
    }
}
