use super::*;

#[test]
fn default_record_has_an_independent_byte_fixture() {
    let wire = *b"BNXP\x02\x00\x10\x00\x01\x00\x00\x00\x01\x00\x01\x00";
    let expected = Preferences {
        theme: Theme::Dark,
        locale: Locale::English,
        scale: Scale::IDENTITY,
        reduced_motion: false,
        window_controls: WindowControls::Right,
    };
    assert_eq!(Preferences::default(), expected);
    assert_eq!(expected.encode(), wire);
    assert_eq!(Preferences::decode(&wire), Ok(expected));
}

#[test]
fn round_trip_uses_little_endian_canonical_scale_and_all_enum_values() {
    for theme in [Theme::Light, Theme::Dark, Theme::HighContrast] {
        for locale in [Locale::English, Locale::Ukrainian] {
            for reduced_motion in [false, true] {
                let expected = Preferences {
                    theme,
                    locale,
                    scale: Scale::new(257, 256).unwrap(),
                    reduced_motion,
                    window_controls: WindowControls::Left,
                };
                let mut wire = expected.encode();
                assert_eq!(&wire[12..], &[1, 1, 0, 1]);
                assert_eq!(Preferences::decode(&wire), Ok(expected));
                wire[12..].copy_from_slice(&[2, 2, 0, 2]);
                let decoded = Preferences::decode(&wire).unwrap();
                assert_eq!(decoded, expected);
                assert_eq!(decoded.encode(), expected.encode());
            }
        }
    }
}

#[test]
fn rejects_bad_length_version_magic_reserved_flags_and_values() {
    let wire = Preferences::default().encode();
    assert_eq!(Preferences::decode(&wire[..15]), Err(Error::Length));
    assert_eq!(Preferences::decode(&[0; 17]), Err(Error::Length));
    for (index, byte, expected) in [
        (0, b'A', Error::Magic),
        (5, 1, Error::Version),
        (6, 17, Error::Length),
        (8, 3, Error::Theme),
        (9, 2, Error::Locale),
        (10, 2, Error::Reserved),
        (11, 2, Error::WindowControls),
        (12, 0, Error::Scale),
        (14, 0, Error::Scale),
    ] {
        let mut bad = wire;
        bad[index] = byte;
        assert_eq!(Preferences::decode(&bad), Err(expected));
    }
}

#[test]
fn reads_legacy_records_as_right_and_preserves_all_prior_choices_on_upgrade() {
    let mut legacy = *b"BNXP\x01\x00\x10\x00\x00\x01\x01\x00\x03\x00\x02\x00";
    let preferences = Preferences::decode(&legacy).unwrap();
    assert_eq!(preferences.theme, Theme::Light);
    assert_eq!(preferences.locale, Locale::Ukrainian);
    assert_eq!(preferences.scale.ratio(), (3, 2));
    assert!(preferences.reduced_motion);
    assert_eq!(preferences.window_controls, WindowControls::Right);
    assert_eq!(preferences.encode()[4], 2);
    legacy[11] = 1;
    assert_eq!(Preferences::decode(&legacy), Err(Error::Reserved));
}

#[test]
fn validates_scales_including_fractional_presets_and_extremes() {
    assert_eq!(Scale::new(1, 2).unwrap().ratio(), (1, 2));
    assert_eq!(Scale::new(4, 1).unwrap().ratio(), (4, 1));
    assert_eq!(Scale::new(1024, 1023).unwrap().ratio(), (1024, 1023));
    assert_eq!(Scale::new(3, 1).unwrap().ratio(), (3, 1));
    for (percent, ratio) in [
        (100, (1, 1)),
        (125, (5, 4)),
        (150, (3, 2)),
        (175, (7, 4)),
        (200, (2, 1)),
    ] {
        assert_eq!(Scale::new(percent, 100).unwrap().ratio(), ratio);
    }
    for (top, bottom) in [
        (0, 0),
        (1, 0),
        (1, 3),
        (5, 1),
        (1025, 1024),
        (1024, 1025),
        (u16::MAX, u16::MAX),
    ] {
        assert_eq!(Scale::new(top, bottom), Err(Error::Scale));
    }
}
