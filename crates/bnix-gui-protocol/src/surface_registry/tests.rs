use super::*;
use crate::{
    damage::MAX_DAMAGE_FRAME_BYTES,
    surface::{Format, Limits},
};

const LIMITS: Limits = Limits {
    width: 8,
    height: 8,
    pitch: 32,
    backing_bytes: 256,
};
const SMALL_REGION: Region = Region {
    x: 0,
    y: 0,
    width: 1,
    height: 1,
};
const LARGE_REGION: Region = Region {
    x: 4,
    y: 4,
    width: 4,
    height: 4,
};

fn descriptor(dim: u32) -> Surface {
    Surface::new(
        dim,
        dim,
        dim * 4,
        Format::Rgba8888,
        u64::from(dim * dim * 4),
        LIMITS,
        256,
    )
    .unwrap()
}

fn payload(region: Region, surface: Surface, output: &mut [u8]) -> &[u8] {
    Damage::new(&[region], surface, 1)
        .unwrap()
        .encode(output)
        .unwrap()
}

#[test]
fn replaces_even_when_new_geometry_matches_old_damage() {
    let mut registry = SurfaceRegistry::new();
    let old = registry.attach(descriptor(8)).unwrap();
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let frame = payload(SMALL_REGION, descriptor(8), &mut storage);
    let queued = registry.accept_damage(old, frame, 1).unwrap();
    assert_eq!(
        registry.current_regions(&queued),
        Ok([SMALL_REGION].as_slice())
    );

    let resized = registry.replace(old, descriptor(4)).unwrap();
    assert_ne!(old, resized);
    assert_eq!(registry.descriptor(old), Err(RegistryError::Stale));
    assert_eq!(
        registry.accept_damage(old, frame, 1).err(),
        Some(RegistryError::Stale)
    );
    assert_eq!(registry.current_regions(&queued), Err(RegistryError::Stale));
    let fresh = registry.accept_damage(resized, frame, 1).unwrap();
    assert_eq!(
        registry.current_regions(&fresh),
        Ok([SMALL_REGION].as_slice())
    );

    let replaced = registry.replace(resized, descriptor(4)).unwrap();
    assert_eq!(registry.current_regions(&fresh), Err(RegistryError::Stale));
    assert_eq!(registry.descriptor(replaced), Ok(descriptor(4)));
}

#[test]
fn invalid_damage_leaves_a_current_attachment_available_for_retry() {
    let mut registry = SurfaceRegistry::new();
    let key = registry.attach(descriptor(4)).unwrap();
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let invalid = payload(LARGE_REGION, descriptor(8), &mut storage);
    assert_eq!(
        registry.accept_damage(key, invalid, 1).err(),
        Some(RegistryError::Damage(DamageError::Bounds))
    );
    let valid = payload(SMALL_REGION, descriptor(4), &mut storage);
    assert_eq!(
        registry.accept_damage(key, valid, 0).err(),
        Some(RegistryError::Damage(DamageError::Count))
    );
    let accepted = registry.accept_damage(key, valid, 1).unwrap();
    assert_eq!(
        registry.current_regions(&accepted),
        Ok([SMALL_REGION].as_slice())
    );
}

#[test]
fn detach_reuses_slots_but_not_identities_and_rejects_stale_mutations() {
    let mut registry = SurfaceRegistry::new();
    let first = registry.attach(descriptor(8)).unwrap();
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let frame = payload(SMALL_REGION, descriptor(8), &mut storage);
    let queued = registry.accept_damage(first, frame, 1).unwrap();
    for _ in 1..MAX_SURFACES {
        registry.attach(descriptor(8)).unwrap();
    }
    assert_eq!(registry.attach(descriptor(4)), Err(RegistryError::Capacity));
    registry.detach(first).unwrap();
    let next = registry.attach(descriptor(4)).unwrap();
    assert_eq!(first.slot, next.slot);
    assert_eq!(registry.current_regions(&queued), Err(RegistryError::Stale));
    assert_ne!(first.generation, next.generation);
    assert_eq!(registry.detach(first), Err(RegistryError::Stale));
    assert_eq!(
        registry.replace(first, descriptor(8)),
        Err(RegistryError::Stale)
    );
    assert_eq!(registry.descriptor(next), Ok(descriptor(4)));
}

#[test]
fn final_generation_is_used_once_without_wrap_and_failed_replace_is_atomic() {
    let mut registry = SurfaceRegistry::new();
    let key = registry.attach(descriptor(4)).unwrap();
    registry.next_generation = Some(u64::MAX);
    let final_key = registry.replace(key, descriptor(8)).unwrap();
    assert_eq!(final_key.generation, u64::MAX);
    assert_eq!(
        registry.replace(final_key, descriptor(4)),
        Err(RegistryError::GenerationExhausted)
    );
    assert_eq!(
        registry.attach(descriptor(4)),
        Err(RegistryError::GenerationExhausted)
    );
    assert_eq!(registry.descriptor(final_key), Ok(descriptor(8)));
    registry.detach(final_key).unwrap();
    assert_eq!(
        registry.attach(descriptor(4)),
        Err(RegistryError::GenerationExhausted)
    );
    assert_eq!(registry.descriptor(final_key), Err(RegistryError::Stale));
}
