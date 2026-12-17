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
fn receiver_damage_requires_exact_owner_before_decoding() {
    let mut router = InputRouter::new();
    let owner = router.attach().unwrap();
    let other = router.attach().unwrap();
    let mut registry = SurfaceRegistry::new();
    let key = registry
        .attach_for_receiver(&router, owner, descriptor(4))
        .unwrap();
    let shell = registry.attach(descriptor(4)).unwrap();

    assert_eq!(
        registry.accept_damage(key, &[], 1).err(),
        Some(RegistryError::ReceiverRequired)
    );
    assert_eq!(
        registry
            .accept_damage_for_receiver(&router, other, key, &[], 1)
            .err(),
        Some(RegistryError::WrongOwner)
    );
    assert_eq!(
        registry
            .accept_damage_for_receiver(&router, owner, shell, &[], 1)
            .err(),
        Some(RegistryError::WrongOwner)
    );
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let invalid = payload(LARGE_REGION, descriptor(8), &mut storage);
    assert_eq!(
        registry
            .accept_damage_for_receiver(&router, owner, key, invalid, 1)
            .err(),
        Some(RegistryError::Damage(DamageError::Bounds))
    );
    let frame = payload(SMALL_REGION, descriptor(4), &mut storage);
    let queued = registry
        .accept_damage_for_receiver(&router, owner, key, frame, 1)
        .unwrap();
    assert_eq!(
        registry.current_regions(&queued),
        Err(RegistryError::ReceiverRequired)
    );
    assert_eq!(
        registry.current_regions_for_receiver(&router, &queued),
        Ok([SMALL_REGION].as_slice())
    );
    let shell_damage = registry.accept_damage(shell, frame, 1).unwrap();
    assert_eq!(
        registry.current_regions_for_receiver(&router, &shell_damage),
        Err(RegistryError::WrongOwner)
    );
}

#[test]
fn queued_receiver_damage_expires_on_replacement_and_disconnect_before_prune() {
    let mut router = InputRouter::new();
    let owner = router.attach().unwrap();
    let auth = router.attach().unwrap();
    let mut registry = SurfaceRegistry::new();
    let original = registry
        .attach_for_receiver(&router, owner, descriptor(4))
        .unwrap();
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let frame = payload(SMALL_REGION, descriptor(4), &mut storage);
    let obsolete = registry
        .accept_damage_for_receiver(&router, owner, original, frame, 1)
        .unwrap();
    let current = registry
        .replace_for_receiver(&router, owner, original, descriptor(4))
        .unwrap();
    assert_eq!(
        registry.current_regions_for_receiver(&router, &obsolete),
        Err(RegistryError::Stale)
    );
    let pending = registry
        .accept_damage_for_receiver(&router, owner, current, frame, 1)
        .unwrap();

    router.lock(auth).unwrap();
    assert_eq!(
        registry.current_regions_for_receiver(&router, &pending),
        Ok([SMALL_REGION].as_slice())
    );
    router.detach(owner).unwrap();
    let replacement = router.attach().unwrap();
    assert_eq!(
        registry.current_regions_for_receiver(&router, &pending),
        Err(RegistryError::Endpoint(RouteError::UnknownReceiver))
    );
    assert_eq!(
        registry
            .accept_damage_for_receiver(&router, replacement, current, frame, 1)
            .err(),
        Some(RegistryError::WrongOwner)
    );
    assert_eq!(registry.prune_disconnected(&router), 1);
    assert_eq!(
        registry.current_regions_for_receiver(&router, &pending),
        Err(RegistryError::Stale)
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

#[test]
fn cursor_preference_uses_exact_live_owner_and_resets_on_replacement() {
    let mut router = InputRouter::new();
    let owner = router.attach().unwrap();
    let other = router.attach().unwrap();
    let mut registry = SurfaceRegistry::new();
    let key = registry
        .attach_for_receiver(&router, owner, descriptor(8))
        .unwrap();
    let sibling = registry
        .attach_for_receiver(&router, other, descriptor(8))
        .unwrap();
    let shell = registry.attach(descriptor(8)).unwrap();
    assert_eq!(
        registry.cursor_preference(&router, owner, key),
        Ok(CursorPreference::Default)
    );

    for cursor in [
        CursorPreference::Arrow,
        CursorPreference::Text,
        CursorPreference::Link,
        CursorPreference::NotAllowed,
        CursorPreference::Default,
        CursorPreference::Text,
    ] {
        registry
            .set_cursor_preference(&router, owner, key, cursor)
            .unwrap();
        assert_eq!(registry.cursor_preference(&router, owner, key), Ok(cursor));
    }
    assert_eq!(
        registry.set_cursor_preference(&router, other, key, CursorPreference::Link),
        Err(RegistryError::WrongOwner)
    );
    assert_eq!(
        registry.cursor_preference(&router, owner, shell),
        Err(RegistryError::WrongOwner)
    );
    assert_eq!(
        registry.cursor_preference(&router, other, sibling),
        Ok(CursorPreference::Default)
    );
    assert_eq!(
        registry.replace(key, descriptor(4)),
        Err(RegistryError::ReceiverRequired)
    );
    assert_eq!(
        registry.replace_for_receiver(&router, other, key, descriptor(4)),
        Err(RegistryError::WrongOwner)
    );

    let fresh = registry
        .replace_for_receiver(&router, owner, key, descriptor(8))
        .unwrap();
    assert_ne!(fresh, key);
    assert_eq!(
        registry.cursor_preference(&router, owner, key),
        Err(RegistryError::Stale)
    );
    assert_eq!(
        registry.set_cursor_preference(&router, owner, key, CursorPreference::Link),
        Err(RegistryError::Stale)
    );
    assert_eq!(
        registry.cursor_preference(&router, owner, fresh),
        Ok(CursorPreference::Default)
    );
    assert_eq!(
        registry.cursor_preference(&router, other, fresh),
        Err(RegistryError::WrongOwner)
    );
}

#[test]
fn lock_suppresses_preference_access_without_treating_live_receivers_as_disconnected() {
    let mut router = InputRouter::new();
    let owner = router.attach().unwrap();
    let auth = router.attach().unwrap();
    let mut registry = SurfaceRegistry::new();
    let surface = registry
        .attach_for_receiver(&router, owner, descriptor(8))
        .unwrap();
    registry
        .set_cursor_preference(&router, owner, surface, CursorPreference::Link)
        .unwrap();
    router.set_focus(Some(auth)).unwrap();
    assert_eq!(
        registry.cursor_preference(&router, owner, surface),
        Ok(CursorPreference::Link)
    );
    assert_eq!(registry.prune_disconnected(&router), 0);

    router.lock(auth).unwrap();
    assert_eq!(
        registry.cursor_preference(&router, owner, surface),
        Err(RegistryError::Endpoint(RouteError::Locked))
    );
    assert_eq!(
        registry.set_cursor_preference(&router, owner, surface, CursorPreference::Arrow),
        Err(RegistryError::Endpoint(RouteError::Locked))
    );
    assert_eq!(registry.prune_disconnected(&router), 0);
    router.unlock(auth, None).unwrap();
    assert_eq!(
        registry.cursor_preference(&router, owner, surface),
        Ok(CursorPreference::Link)
    );
}

#[test]
fn disconnected_endpoints_cannot_read_replace_or_rebind_prior_surface_slots() {
    let mut router = InputRouter::new();
    let old = router.attach().unwrap();
    let sibling = router.attach().unwrap();
    let mut registry = SurfaceRegistry::new();
    let former = registry
        .attach_for_receiver(&router, old, descriptor(4))
        .unwrap();
    let unrelated = registry
        .attach_for_receiver(&router, sibling, descriptor(8))
        .unwrap();
    registry
        .set_cursor_preference(&router, old, former, CursorPreference::NotAllowed)
        .unwrap();
    registry
        .set_cursor_preference(&router, sibling, unrelated, CursorPreference::Text)
        .unwrap();
    router.detach(old).unwrap();
    let replacement = router.attach().unwrap();
    assert_ne!(old, replacement);
    assert_eq!(
        registry.cursor_preference(&router, old, former),
        Err(RegistryError::Endpoint(RouteError::UnknownReceiver))
    );
    assert_eq!(
        registry.attach_for_receiver(&router, old, descriptor(4)),
        Err(RegistryError::Endpoint(RouteError::UnknownReceiver))
    );
    assert_eq!(
        registry.replace_for_receiver(&router, old, former, descriptor(4)),
        Err(RegistryError::Endpoint(RouteError::UnknownReceiver))
    );
    assert_eq!(
        registry.cursor_preference(&router, replacement, former),
        Err(RegistryError::WrongOwner)
    );
    assert_eq!(registry.prune_disconnected(&router), 1);
    assert_eq!(registry.prune_disconnected(&router), 0);
    let fresh = registry
        .attach_for_receiver(&router, replacement, descriptor(4))
        .unwrap();
    assert_eq!(fresh.slot, former.slot);
    assert_ne!(fresh, former);
    assert_eq!(
        registry.cursor_preference(&router, replacement, former),
        Err(RegistryError::Stale)
    );
    assert_eq!(
        registry.cursor_preference(&router, replacement, fresh),
        Ok(CursorPreference::Default)
    );
    assert_eq!(
        registry.cursor_preference(&router, sibling, unrelated),
        Ok(CursorPreference::Text)
    );

    let mut fresh_router = InputRouter::new();
    let fresh_owner = fresh_router.attach().unwrap();
    let mut fresh_registry = SurfaceRegistry::new();
    let new_session_surface = fresh_registry
        .attach_for_receiver(&fresh_router, fresh_owner, descriptor(4))
        .unwrap();
    assert_eq!(fresh_owner, old);
    assert_eq!(new_session_surface, former);
    assert_eq!(
        fresh_registry.cursor_preference(&fresh_router, fresh_owner, new_session_surface),
        Ok(CursorPreference::Default)
    );
}
