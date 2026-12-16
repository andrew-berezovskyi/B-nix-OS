use super::*;

const BAR_BYTES: u64 = 0x2000;
const BARS: [Bar; 6] = [
    Bar::Io,
    Bar::Memory { bytes: BAR_BYTES },
    Bar::Absent,
    Bar::Absent,
    Bar::Absent,
    Bar::Absent,
];

fn capability(config: &mut [u8], at: usize, next: u8, kind: u8, bar: u8, offsets: Range<u32>) {
    let len = if matches!(kind, 2 | 5) { 20 } else { 16 };
    config[at..at + 5].copy_from_slice(&[VENDOR_CAPABILITY, next, len, kind, bar]);
    config[at + 8..at + 12].copy_from_slice(&offsets.start.to_le_bytes());
    config[at + 12..at + 16].copy_from_slice(&(offsets.end - offsets.start).to_le_bytes());
}

fn valid() -> [u8; CONFIG_BYTES] {
    let mut config = [0; CONFIG_BYTES];
    config[0..2].copy_from_slice(&VIRTIO_VENDOR.to_le_bytes());
    config[6] = 0x10;
    config[14] = 0x80;
    config[0x34] = 0x40;
    config[0x40..0x42].copy_from_slice(&[0x11, 0x44]);
    capability(&mut config, 0x44, 0x58, 5, 0, 0..0);
    capability(&mut config, 0x58, 0x68, 1, 1, 0x100..0x138);
    capability(&mut config, 0x68, 0x7c, 2, 0, 0..2);
    capability(&mut config, 0x7c, 0x90, 2, 1, 0x400..0x410);
    config[0x8c] = 4;
    capability(&mut config, 0x90, 0xa0, 3, 1, 0x200..0x201);
    capability(&mut config, 0xa0, 0, 4, 1, 0x300..0x308);
    config
}

#[test]
fn selects_the_first_supported_mmio_capability_and_bounds_queue_notifications() {
    let config = valid();
    let transport = Transport::discover(&config, BARS).unwrap();
    assert_eq!(transport.common.bar(), 1);
    assert_eq!(transport.common.offsets(), 0x100..0x138);
    assert_eq!(transport.isr.offsets(), 0x200..0x201);
    assert_eq!(transport.device.unwrap().offsets(), 0x300..0x308);
    assert_eq!(transport.notify.offset(0), Ok(0x400));
    assert_eq!(transport.notify.offset(3), Ok(0x40c));
    assert_eq!(transport.notify.offset(4), Err(Error::Notify));
    assert_eq!(transport.notify.offset(u16::MAX), Err(Error::Notify));
}

#[test]
fn accepts_optional_device_capability_and_ignores_reserved_bar_numbers() {
    let mut config = valid();
    config[0xa4] = 6;
    config[0x8c] = 0;
    let transport = Transport::discover(&config, BARS).unwrap();
    assert_eq!(transport.device, None);
    assert_eq!(transport.notify.offset(u16::MAX), Ok(0x400));
}

#[test]
fn checks_header_pointer_and_cycle_independently() {
    let mut config = valid();
    config[0x34] = 0x42;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Pointer));
    config[0x34] = 0x40;
    config[0xa1] = 0x44;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Cycle));
    config[14] = 1;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Header));
}

#[test]
fn verifies_snapshot_bounds_lengths_and_record_overlap() {
    let mut config = valid();
    for size in 64..0xb0 {
        assert_eq!(
            Transport::discover(&config[..size], BARS),
            Err(Error::Truncated)
        );
    }
    config[0x7e] = 16;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Truncated));
    config[0x7e] = 24;
    assert_eq!(
        Transport::discover(&config, BARS),
        Err(Error::CapabilityOverlap)
    );
}

#[test]
fn rejects_misaligned_short_unbacked_and_overlapping_regions() {
    let mut config = valid();
    config[0x60] = 1;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Region));
    config[0x60] = 0;
    config[0x64] = 55;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Region));
    config[0x64] = 56;
    config[0xa4] = 2;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Bar));
    config[0xa4] = 1;
    config[0xa8..0xac].copy_from_slice(&0x120_u32.to_le_bytes());
    assert_eq!(
        Transport::discover(&config, BARS),
        Err(Error::RegionOverlap)
    );
    config[0xa8..0xac].copy_from_slice(&(BAR_BYTES as u32 - 4).to_le_bytes());
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Region));
}

#[test]
fn rejects_odd_notification_multiplier_and_missing_required_type() {
    let mut config = valid();
    config[0x8c] = 3;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Notify));
    config[0x8c] = 4;
    config[0x93] = 0xff;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Missing));
}
