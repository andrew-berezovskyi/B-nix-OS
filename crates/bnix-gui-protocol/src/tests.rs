use super::*;

const OFFER_BYTES: [u8; 20] = [
    b'B', b'N', b'X', b'G', 1, 0, 1, 0, 20, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0x02, 0x01,
];

#[test]
fn matches_reference_wire_bytes_in_both_directions() {
    let offer = Handshake::Offer(Versions::new(1, 0x0102).unwrap());
    assert_eq!(offer.encode(), Ok(OFFER_BYTES));
    assert_eq!(Handshake::decode(&OFFER_BYTES), Ok(offer));

    let accepted = [
        b'B', b'N', b'X', b'G', 1, 0, 2, 0, 20, 0, 0, 0, 0, 0, 0, 0, 2, 1, 0, 0,
    ];
    assert_eq!(Handshake::Accept(0x0102).encode(), Ok(accepted));
    assert_eq!(Handshake::decode(&accepted), Ok(Handshake::Accept(0x0102)));
}

#[test]
fn rejects_truncated_trailing_and_excess_frames() {
    for length in 0..HEADER_BYTES {
        assert_eq!(
            Handshake::decode(&OFFER_BYTES[..length]),
            Err(Error::Truncated)
        );
    }
    for length in HEADER_BYTES..HANDSHAKE_BYTES {
        assert_eq!(
            Handshake::decode(&OFFER_BYTES[..length]),
            Err(Error::Length)
        );
    }
    let mut trailing = [0; HANDSHAKE_BYTES + 1];
    trailing[..HANDSHAKE_BYTES].copy_from_slice(&OFFER_BYTES);
    assert_eq!(Handshake::decode(&trailing), Err(Error::Length));
    trailing[8] = (HANDSHAKE_BYTES + 1) as u8;
    assert_eq!(Handshake::decode(&trailing), Err(Error::Length));
    let too_long = [0; MAX_FRAME_BYTES + 1];
    assert_eq!(Handshake::decode(&too_long), Err(Error::Limit));

    let mut overclaim = OFFER_BYTES;
    overclaim[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(Handshake::decode(&overclaim), Err(Error::Limit));
}

#[test]
fn rejects_invalid_headers_and_payloads() {
    for (index, value, error) in [
        (0, 0, Error::Magic),
        (4, 2, Error::FramingVersion),
        (6, 3, Error::UnknownOpcode),
        (12, 1, Error::Reserved),
        (16, 0, Error::VersionRange),
    ] {
        let mut bytes = OFFER_BYTES;
        bytes[index] = value;
        assert_eq!(Handshake::decode(&bytes), Err(error));
    }
    let mut reversed = OFFER_BYTES;
    reversed[16..18].copy_from_slice(&0x0201_u16.to_le_bytes());
    assert_eq!(Handshake::decode(&reversed), Err(Error::VersionRange));
    let mut accepted = Handshake::Accept(1).encode().unwrap();
    accepted[18] = 1;
    assert_eq!(Handshake::decode(&accepted), Err(Error::Reserved));
    accepted[18] = 0;
    accepted[16] = 0;
    assert_eq!(Handshake::decode(&accepted), Err(Error::VersionRange));
    assert_eq!(Handshake::Accept(0).encode(), Err(Error::VersionRange));
}

#[test]
fn negotiates_highest_common_version_and_checks_peer_choice() {
    let current = Versions::new(CURRENT_PROTOCOL, CURRENT_PROTOCOL).unwrap();
    let broader = Versions::new(1, 5).unwrap();
    let future = Versions::new(3, 8).unwrap();
    assert_eq!(current.negotiate(broader), Ok(1));
    assert_eq!(future.negotiate(broader), Ok(5));
    assert_eq!(current.negotiate(future), Err(Error::NoCommonVersion));
    assert_eq!(future.check_selection(5), Ok(()));
    assert_eq!(future.check_selection(2), Err(Error::UnexpectedSelection));
    assert_eq!(future.check_selection(9), Err(Error::UnexpectedSelection));
    assert_eq!(Versions::new(0, 0), Err(Error::VersionRange));
    assert_eq!(Versions::new(5, 4), Err(Error::VersionRange));
}
