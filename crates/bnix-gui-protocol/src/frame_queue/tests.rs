use super::*;
use crate::{
    damage::{Damage, MAX_DAMAGE_FRAME_BYTES},
    input_router::RouteError,
    surface::{Format, Limits},
};

const REGION: Region = Region {
    x: 1,
    y: 0,
    width: 1,
    height: 2,
};

fn descriptor() -> Surface {
    Surface::new(
        2,
        2,
        9,
        Format::Bgra8888,
        17,
        Limits {
            width: 2,
            height: 2,
            pitch: 9,
            backing_bytes: 17,
        },
        17,
    )
    .unwrap()
}

fn damage(storage: &mut [u8]) -> &[u8] {
    Damage::new(&[REGION], descriptor(), 1)
        .unwrap()
        .encode(storage)
        .unwrap()
}

#[test]
fn validates_exact_backing_and_keeps_invalid_submission_retryable() {
    let mut router = InputRouter::new();
    let receiver = router.attach().unwrap();
    let mut surfaces = SurfaceRegistry::new();
    let surface = surfaces
        .attach_for_receiver(&router, receiver, descriptor())
        .unwrap();
    let mut queue = ReceiverFrames::new(receiver);
    let buffer = queue.attach(&surfaces, &router, surface).unwrap();
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let frame = damage(&mut storage);
    let mut pixels = [7; 20];
    pixels[17..].fill(99);

    assert_eq!(
        queue
            .submit(&surfaces, &router, buffer, &pixels[..16], frame, 1)
            .err(),
        Some(Error::BackingExtent)
    );
    assert!(matches!(
        queue.submit(&surfaces, &router, buffer, &pixels, &[], 1),
        Err(Error::Surface(RegistryError::Damage(_)))
    ));
    let pending = queue
        .submit(&surfaces, &router, buffer, &pixels, frame, 1)
        .unwrap();
    assert_eq!(
        queue
            .submit(&surfaces, &router, buffer, &pixels, frame, 1)
            .err(),
        Some(Error::Buffer(BufferError::Busy))
    );
    let read = queue.begin_read(&surfaces, &router, &pending).unwrap();
    assert_eq!(read.descriptor(), descriptor());
    assert_eq!(read.pixels(), [7; 17]);
    assert!(core::ptr::eq(read.pixels(), &pixels[..17]));
    assert_eq!(read.regions(), [REGION]);
    assert_eq!(
        queue.discard(&pending),
        Err(Error::Buffer(BufferError::StaleCommit))
    );
    assert_eq!(queue.finish_read(read).ok(), Some(buffer));

    let next = queue
        .submit(&surfaces, &router, buffer, &pixels, frame, 1)
        .unwrap();
    assert_eq!(
        queue.begin_read(&surfaces, &router, &pending).err(),
        Some(Error::Buffer(BufferError::StaleCommit))
    );
    assert_eq!(queue.discard(&next), Ok(buffer));
}

#[test]
fn rejects_sibling_queues_even_when_the_underlying_keys_match() {
    let mut router = InputRouter::new();
    let first = router.attach().unwrap();
    let second = router.attach().unwrap();
    let mut surfaces = SurfaceRegistry::new();
    let first_surface = surfaces
        .attach_for_receiver(&router, first, descriptor())
        .unwrap();
    let second_surface = surfaces
        .attach_for_receiver(&router, second, descriptor())
        .unwrap();
    let mut first_queue = ReceiverFrames::new(first);
    let mut second_queue = ReceiverFrames::new(second);
    assert_eq!(
        second_queue.attach(&surfaces, &router, first_surface),
        Err(Error::Surface(RegistryError::WrongOwner))
    );
    let first_buffer = first_queue
        .attach(&surfaces, &router, first_surface)
        .unwrap();
    let second_buffer = second_queue
        .attach(&surfaces, &router, second_surface)
        .unwrap();
    assert_eq!(first_buffer.key, second_buffer.key);

    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let frame = damage(&mut storage);
    assert_eq!(
        second_queue
            .submit(&surfaces, &router, first_buffer, &[1; 17], frame, 1)
            .err(),
        Some(Error::WrongReceiver)
    );
    let queued = first_queue
        .submit(&surfaces, &router, first_buffer, &[1; 17], frame, 1)
        .unwrap();
    assert_eq!(
        second_queue.begin_read(&surfaces, &router, &queued).err(),
        Some(Error::WrongReceiver)
    );
    assert_eq!(second_queue.discard(&queued), Err(Error::WrongReceiver));
    let reading = first_queue.begin_read(&surfaces, &router, &queued).unwrap();
    let (error, reading) = second_queue.finish_read(reading).err().unwrap();
    assert_eq!(error, Error::WrongReceiver);
    assert_eq!(first_queue.finish_read(reading).ok(), Some(first_buffer));
    assert_eq!(second_queue.detach(second_buffer), Ok(()));
}

#[test]
fn retires_same_size_replacements_and_disconnected_attachments() {
    let mut router = InputRouter::new();
    let receiver = router.attach().unwrap();
    let mut surfaces = SurfaceRegistry::new();
    let surface = surfaces
        .attach_for_receiver(&router, receiver, descriptor())
        .unwrap();
    let mut queue = ReceiverFrames::new(receiver);
    let old_buffer = queue.attach(&surfaces, &router, surface).unwrap();
    let mut storage = [0; MAX_DAMAGE_FRAME_BYTES];
    let frame = damage(&mut storage);
    let old = queue
        .submit(&surfaces, &router, old_buffer, &[1; 17], frame, 1)
        .unwrap();
    let new_surface = surfaces
        .replace_for_receiver(&router, receiver, surface, descriptor())
        .unwrap();
    assert_eq!(
        queue.begin_read(&surfaces, &router, &old).err(),
        Some(Error::Surface(RegistryError::Stale))
    );
    assert_eq!(queue.discard(&old), Ok(old_buffer));
    assert_eq!(queue.detach(old_buffer), Ok(()));
    let current = queue.attach(&surfaces, &router, new_surface).unwrap();
    let pending = queue
        .submit(&surfaces, &router, current, &[2; 17], frame, 1)
        .unwrap();

    router.detach(receiver).unwrap();
    assert_eq!(
        queue.begin_read(&surfaces, &router, &pending).err(),
        Some(Error::Surface(RegistryError::Endpoint(
            RouteError::UnknownReceiver
        )))
    );
    queue.begin_shutdown();
    assert!(!queue.shutdown_complete());
    assert_eq!(queue.discard(&pending), Ok(current));
    assert_eq!(queue.detach(current), Ok(()));
    assert!(queue.shutdown_complete());
}
