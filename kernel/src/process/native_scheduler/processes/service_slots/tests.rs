//! Host coverage for the scheduler's canonical slot and service identity pairing.

use super::ServiceSlots;
use core::cell::Cell;

#[test]
fn selected_owner_confirms_only_the_registered_row_and_excludes_reuse_until_consumed() {
    struct Descriptor;
    let mut slots = ServiceSlots::<u64, Descriptor, 3>::new();
    assert!(slots.select(91).is_none());
    assert!(slots.attach(2, 91, Descriptor));
    assert!(slots.attach(0, 34, Descriptor));
    {
        let selected = slots.select(91).unwrap();
        assert_eq!(selected.index(), 2);
        assert!(selected.confirms(2, 91));
        assert!(!selected.confirms(0, 91));
        assert!(!selected.confirms(2, 34));
        assert!(!selected.confirms(0, 34));
        assert!(!selected.confirms(usize::MAX, 91));
        assert!(slots.select(34).unwrap().confirms(0, 34));
    }
    assert!(slots.retire(2, 91));
    assert!(slots.select(91).is_none());
    assert!(slots.attach(2, 47, Descriptor));
    let replacement = slots.select(47).unwrap();
    assert!(!replacement.confirms(2, 91));
    assert!(replacement.confirms(2, 47));
}

#[test]
fn admission_rejects_duplicate_identity_occupied_slot_and_invalid_index_without_replacement() {
    let mut slots = ServiceSlots::<u64, u32, 3>::new();
    assert!(slots.is_empty());
    assert!(slots.attach(2, 17, 100));
    assert!(!slots.attach(0, 17, 200));
    assert!(!slots.attach(2, 23, 300));
    assert!(!slots.attach(2, 17, 400));
    assert!(!slots.owns(0, 17));
    assert!(slots.get(0, 17).is_none());
    for index in [3, usize::MAX] {
        assert!(!slots.attach(index, 23, 500));
        assert!(!slots.owns(index, 17));
        assert!(slots.get(index, 17).is_none());
        assert!(!slots.retire(index, 17));
    }
    assert_eq!(slots.get(2, 17).copied(), Some(100));
    assert!(slots.attach(0, 23, 600));
    assert!(slots.matches(&[Some(23), None, Some(17)], |id| *id));
}

#[test]
fn shutdown_requires_matching_records_in_every_slot_before_retiring_any_service() {
    struct Live {
        id: u64,
    }

    let mut services = ServiceSlots::<u64, u32, 3>::new();
    let mut live = [None, None, None];
    let identity = |entry: &Live| entry.id;
    assert!(services.matches(&live, identity));
    live[0] = Some(Live { id: 41 });
    assert!(!services.matches(&live, identity));
    assert!(services.attach(0, 41, 1));
    assert!(services.attach(2, 19, 2));
    assert!(!services.matches(&live, identity));
    live[2] = Some(Live { id: 19 });
    assert!(services.matches(&live, identity));

    live.swap(0, 2);
    assert!(!services.matches(&live, identity));
    live.swap(0, 2);
    live[2] = Some(Live { id: 47 });
    assert!(!services.matches(&live, identity));
    assert!(!services.retire(2, 47));
    assert_eq!(services.get(0, 41).copied(), Some(1));
    assert_eq!(services.get(2, 19).copied(), Some(2));
    live[2] = Some(Live { id: 19 });
    assert!(services.matches(&live, identity));
}

#[test]
fn retired_identity_cannot_access_or_close_a_reused_slot() {
    let mut slots = ServiceSlots::<u64, [Option<u32>; 2], 2>::new();
    assert!(slots.attach(1, 17, [None; 2]));
    slots.get(1, 17).unwrap()[0] = Some(77);
    assert!(!slots.is_empty());
    assert!(slots.retire(1, 17));
    assert!(!slots.retire(1, 17));
    assert!(slots.is_empty());

    assert!(slots.attach(1, 18, [None; 2]));
    assert!(!slots.owns(1, 17));
    assert!(slots.get(1, 17).is_none());
    assert!(!slots.retire(1, 17));
    assert!(slots.owns(1, 18));
    assert_eq!(slots.get(1, 18).copied(), Some([None; 2]));
    assert!(slots.retire(1, 18));
    assert!(slots.is_empty());
}

#[test]
fn rejected_retired_and_still_live_descriptors_are_dropped_exactly_once() {
    struct Files<'a>(&'a Cell<usize>);

    impl Drop for Files<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    let retired = Cell::new(0);
    let rejected = Cell::new(0);
    let remaining = Cell::new(0);
    {
        let mut services = ServiceSlots::<u64, Files<'_>, 2>::new();
        assert!(services.attach(0, 5, Files(&retired)));
        assert!(!services.attach(1, 5, Files(&rejected)));
        assert_eq!(rejected.get(), 1);
        assert!(!services.retire(0, 6));
        assert_eq!(retired.get(), 0);
        assert!(services.retire(0, 5));
        assert_eq!(retired.get(), 1);
        assert!(services.attach(0, 6, Files(&remaining)));
        assert!(!services.retire(0, 5));
        assert_eq!(remaining.get(), 0);
    }
    assert_eq!((retired.get(), rejected.get(), remaining.get()), (1, 1, 1));
}
