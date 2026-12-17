use super::*;
use crate::input::{Buttons, KeyAction, KeyCode, Modifiers, Point};

fn key(code: u8) -> Event {
    Event::Key {
        key: KeyCode::new(code).unwrap(),
        action: KeyAction::Press,
        modifiers: Modifiers::new(0).unwrap(),
    }
}

fn pointer(x: i32) -> Event {
    Event::Motion {
        point: Point { x, y: -1 },
        buttons: Buttons::new(0).unwrap(),
    }
}

fn sync(router: &mut InputRouter) {
    let ticket = router.pending_resync().unwrap().unwrap();
    router.acknowledge_resync(ticket).unwrap();
}

fn dispatch(router: &mut InputRouter) -> (Receiver, Event) {
    let next = router.take_next().unwrap();
    router
        .dispatch(next, |receiver, event| (receiver, event))
        .unwrap()
}

#[test]
fn clipboard_delivery_follows_keyboard_focus_and_disconnect_revokes_source() {
    let mut router = InputRouter::new();
    let producer = router.attach().unwrap();
    let consumer = router.attach().unwrap();
    router.set_focus(Some(producer)).unwrap();
    router.set_capture(Some(consumer)).unwrap();
    assert_eq!(
        router.copy_text(producer, b"draft"),
        Err(clipboard::Error::ResyncRequired)
    );
    sync(&mut router);
    let text = "line\n\u{0457}\t";
    router.copy_text(producer, text.as_bytes()).unwrap();
    assert_eq!(
        router.paste_text(consumer, |_| panic!("capture does not grant focus")),
        Err(clipboard::Error::NotFocused)
    );
    router.set_focus(Some(consumer)).unwrap();
    sync(&mut router);
    router
        .paste_text(consumer, |pasted| assert_eq!(pasted, text))
        .unwrap();
    router.detach(producer).unwrap();
    assert_eq!(
        router.paste_text(consumer, |_| panic!("retired clipboard source")),
        Err(clipboard::Error::Empty)
    );
}

#[test]
fn invalid_clipboard_input_preserves_value_and_lock_erases_it() {
    let mut router = InputRouter::new();
    let owner = router.attach().unwrap();
    router.set_focus(Some(owner)).unwrap();
    sync(&mut router);
    let bytes = [b'a'; clipboard::MAX_TEXT_BYTES];
    router.copy_text(owner, &bytes).unwrap();
    assert_eq!(
        router.copy_text(owner, &[b'b'; clipboard::MAX_TEXT_BYTES + 1]),
        Err(clipboard::Error::TooLong)
    );
    for invalid in [b"\x00".as_slice(), &[0xff][..]] {
        assert_eq!(
            router.copy_text(owner, invalid),
            Err(clipboard::Error::InvalidText)
        );
    }
    router
        .paste_text(owner, |text| assert_eq!(text.as_bytes(), bytes))
        .unwrap();

    let mut sibling = InputRouter::new();
    let sibling_owner = sibling.attach().unwrap();
    sibling.set_focus(Some(sibling_owner)).unwrap();
    sync(&mut sibling);
    assert_eq!(
        sibling.paste_text(sibling_owner, |_| panic!("clipboard is session-local")),
        Err(clipboard::Error::Empty)
    );

    router.set_clipboard_locked(true);
    assert_eq!(router.copy_text(owner, b"x"), Err(clipboard::Error::Locked));
    assert_eq!(
        router.paste_text(owner, |_| panic!("clipboard is locked")),
        Err(clipboard::Error::Locked)
    );
    router.set_clipboard_locked(false);
    assert_eq!(
        router.paste_text(owner, |_| panic!("pre-lock clipboard was cleared")),
        Err(clipboard::Error::Empty)
    );
}

#[test]
fn lock_retires_old_delivery_and_pins_input_to_the_authentication_endpoint() {
    let mut router = InputRouter::new();
    let app = router.attach().unwrap();
    let auth = router.attach().unwrap();
    router.set_focus(Some(app)).unwrap();
    router.set_capture(Some(app)).unwrap();
    sync(&mut router);
    router.copy_text(app, b"draft").unwrap();
    router.enqueue(key(1)).unwrap();
    let old_delivery = router.take_next().unwrap();

    router.lock(auth).unwrap();
    assert_eq!(
        router.dispatch(old_delivery, |_, _| panic!("retired app input")),
        Err(RouteError::StaleDelivery)
    );
    assert_eq!(router.set_focus(Some(app)), Err(RouteError::Locked));
    assert_eq!(router.set_capture(Some(app)), Err(RouteError::Locked));
    assert_eq!(
        router.unlock(app, Some(app)),
        Err(RouteError::WrongLockEndpoint)
    );
    router.set_clipboard_locked(false);
    assert_eq!(
        router.copy_text(auth, b"secret"),
        Err(clipboard::Error::Locked)
    );

    sync(&mut router);
    router.enqueue(key(2)).unwrap();
    router.enqueue(pointer(3)).unwrap();
    assert_eq!(dispatch(&mut router), (auth, key(2)));
    assert_eq!(dispatch(&mut router), (auth, pointer(3)));
    router.unlock(auth, Some(app)).unwrap();
    assert_eq!(router.enqueue(key(4)), Err(RouteError::ResyncRequired));
    sync(&mut router);
    router.enqueue(key(4)).unwrap();
    assert_eq!(dispatch(&mut router), (app, key(4)));
    assert_eq!(
        router.paste_text(app, |_| panic!("clipboard survived lock")),
        Err(clipboard::Error::Empty)
    );
}

#[test]
fn loss_of_the_authentication_endpoint_keeps_ordinary_routes_closed() {
    let mut router = InputRouter::new();
    let app = router.attach().unwrap();
    let auth = router.attach().unwrap();
    router.lock(auth).unwrap();
    sync(&mut router);
    router.lock(auth).unwrap();
    assert_eq!(router.pending_resync(), Ok(None));
    router.detach(auth).unwrap();
    sync(&mut router);
    assert_eq!(router.enqueue(key(1)), Err(RouteError::NoReceiver));
    assert_eq!(router.set_focus(Some(app)), Err(RouteError::Locked));
    let replacement = router.attach().unwrap();
    assert_ne!(replacement, auth);
    assert_eq!(
        router.unlock(auth, Some(app)),
        Err(RouteError::WrongLockEndpoint)
    );
    router.lock(replacement).unwrap();
    assert_eq!(router.lock(app), Err(RouteError::Locked));
    assert_eq!(
        router.unlock(auth, Some(app)),
        Err(RouteError::WrongLockEndpoint)
    );
    router.unlock(replacement, Some(app)).unwrap();
    sync(&mut router);
    router.enqueue(key(2)).unwrap();
    assert_eq!(dispatch(&mut router), (app, key(2)));
}

#[test]
fn routes_keyboard_to_focus_and_pointer_to_capture_then_falls_back() {
    let mut router = InputRouter::new();
    let a = router.attach().unwrap();
    let b = router.attach().unwrap();
    assert_eq!(router.enqueue(key(1)), Err(RouteError::NoReceiver));
    router.set_focus(Some(a)).unwrap();
    router.set_capture(Some(b)).unwrap();
    assert_eq!(router.enqueue(pointer(0)), Err(RouteError::ResyncRequired));
    sync(&mut router);
    router.enqueue(key(1)).unwrap();
    router.enqueue(pointer(9)).unwrap();
    assert_eq!(dispatch(&mut router), (a, key(1)));
    assert_eq!(dispatch(&mut router), (b, pointer(9)));
    router.set_capture(None).unwrap();
    sync(&mut router);
    router.enqueue(pointer(7)).unwrap();
    assert_eq!(dispatch(&mut router), (a, pointer(7)));
}

#[test]
fn focus_and_capture_changes_expire_queued_and_dequeued_events() {
    let mut router = InputRouter::new();
    let a = router.attach().unwrap();
    let b = router.attach().unwrap();
    router.set_focus(Some(a)).unwrap();
    sync(&mut router);
    router.enqueue(key(1)).unwrap();
    router.enqueue(pointer(5)).unwrap();
    let old = router.take_next().unwrap();
    router.set_focus(Some(b)).unwrap();
    let focus_ticket = router.pending_resync().unwrap().unwrap();
    router.set_capture(Some(a)).unwrap();
    assert_eq!(
        router.acknowledge_resync(focus_ticket),
        Err(RouteError::StaleResync)
    );
    assert!(router.take_next().is_none());
    sync(&mut router);
    assert_eq!(
        router.dispatch(old, |_, _| panic!("stale callback")),
        Err(RouteError::StaleDelivery)
    );
    router.enqueue(pointer(6)).unwrap();
    let pointer_at_a = router.take_next().unwrap();
    router.set_capture(None).unwrap();
    sync(&mut router);
    assert_eq!(
        router.dispatch(pointer_at_a, |_, _| panic!("stale captured delivery")),
        Err(RouteError::StaleDelivery)
    );
    router.enqueue(key(2)).unwrap();
    assert_eq!(dispatch(&mut router), (b, key(2)));
}

#[test]
fn fifo_wraps_and_overflow_forces_explicit_current_epoch_recovery() {
    let mut router = InputRouter::new();
    let receiver = router.attach().unwrap();
    router.set_focus(Some(receiver)).unwrap();
    sync(&mut router);
    let cap = MAX_QUEUED as i32;
    for x in 0..cap {
        router.enqueue(pointer(x)).unwrap();
    }
    for x in 0..cap / 2 {
        assert_eq!(dispatch(&mut router), (receiver, pointer(x)));
    }
    for x in cap..cap + cap / 2 {
        router.enqueue(pointer(x)).unwrap();
    }
    for x in cap / 2..cap + cap / 2 {
        assert_eq!(dispatch(&mut router), (receiver, pointer(x)));
    }
    assert!(router.take_next().is_none());
    router.enqueue(key(1)).unwrap();
    let old = router.take_next().unwrap();
    for x in 0..cap {
        router.enqueue(pointer(x)).unwrap();
    }
    assert_eq!(router.enqueue(key(2)), Err(RouteError::Overflow));
    assert_eq!(router.enqueue(key(3)), Err(RouteError::ResyncRequired));
    assert!(router.take_next().is_none());
    let ticket = router.pending_resync().unwrap().unwrap();
    router.acknowledge_resync(ticket).unwrap();
    assert_eq!(
        router.acknowledge_resync(ticket),
        Err(RouteError::StaleResync)
    );
    assert_eq!(
        router.dispatch(old, |_, _| panic!("expired by overflow")),
        Err(RouteError::StaleDelivery)
    );
    router.enqueue(key(3)).unwrap();
    assert_eq!(dispatch(&mut router), (receiver, key(3)));
}

#[test]
fn active_teardown_and_slot_reuse_cannot_redirect_a_stale_event() {
    let mut router = InputRouter::new();
    let original = router.attach().unwrap();
    router.set_focus(Some(original)).unwrap();
    router.set_capture(Some(original)).unwrap();
    sync(&mut router);
    router.enqueue(key(1)).unwrap();
    router.enqueue(pointer(1)).unwrap();
    let stale = router.take_next().unwrap();
    router.detach(original).unwrap();
    let replacement = router.attach().unwrap();
    assert_eq!(original.slot, replacement.slot);
    assert_ne!(original, replacement);
    assert_eq!(
        router.set_focus(Some(original)),
        Err(RouteError::UnknownReceiver)
    );
    assert_eq!(
        router.set_capture(Some(original)),
        Err(RouteError::UnknownReceiver)
    );
    assert_eq!(router.detach(original), Err(RouteError::UnknownReceiver));
    assert!(router.take_next().is_none());
    router.set_focus(Some(replacement)).unwrap();
    sync(&mut router);
    assert_eq!(
        router.dispatch(stale, |_, _| panic!("redirected old event")),
        Err(RouteError::StaleDelivery)
    );
    router.enqueue(pointer(4)).unwrap();
    assert_eq!(dispatch(&mut router), (replacement, pointer(4)));
}

#[test]
fn identities_and_route_epochs_never_wrap() {
    let mut router = InputRouter::new();
    let a = router.attach().unwrap();
    for _ in 1..MAX_RECEIVERS {
        router.attach().unwrap();
    }
    assert_eq!(router.attach(), Err(RouteError::ReceiversFull));
    router.set_focus(Some(a)).unwrap();
    sync(&mut router);
    router.enqueue(key(1)).unwrap();
    let delivery = router.take_next().unwrap();
    router.next_receiver = Some(u64::MAX);
    router.epoch = Some(u64::MAX);
    assert_eq!(router.detach(a), Err(RouteError::EpochExhausted));
    assert_eq!(router.pending_resync(), Err(RouteError::EpochExhausted));
    let last = router.attach().unwrap();
    assert_eq!(last.generation, u64::MAX);
    assert_eq!(
        router.set_focus(Some(last)),
        Err(RouteError::EpochExhausted)
    );
    assert_eq!(router.enqueue(key(2)), Err(RouteError::EpochExhausted));
    assert_eq!(
        router.dispatch(delivery, |_, _| panic!("expired by exhaustion")),
        Err(RouteError::StaleDelivery)
    );
    router.detach(last).unwrap();
    assert_eq!(router.attach(), Err(RouteError::ReceiverExhausted));
}
