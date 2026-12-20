use super::Vec;
use super::{Madt, Table, madt};
use crate::routing::{Candidate, Error, GsiTarget, IoApic, ObservedIoApic, Polarity, Trigger};

const FIRST: u32 = 0xfec0_0000;
const SECOND: u32 = 0xfec0_1000;

fn controller(id: u8, address: u32, base: u32) -> [u8; 12] {
    let mut bytes = [1, 12, id, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    bytes[4..8].copy_from_slice(&address.to_le_bytes());
    bytes[8..12].copy_from_slice(&base.to_le_bytes());
    bytes
}

fn override_irq(bus: u8, source: u8, gsi: u32, flags: u16) -> [u8; 10] {
    let mut bytes = [2, 10, bus, source, 0, 0, 0, 0, 0, 0];
    bytes[4..8].copy_from_slice(&gsi.to_le_bytes());
    bytes[8..10].copy_from_slice(&flags.to_le_bytes());
    bytes
}

fn table(records: &[&[u8]]) -> Vec<u8> {
    madt(&records.concat())
}

fn parse_candidate(bytes: &[u8]) -> Result<Candidate<'_>, Error> {
    // The permissive MADT decoder must still accept these wire records.
    Candidate::validate(Madt::parse(Table::parse(bytes).unwrap()).unwrap())
}

fn observed(id: u8, address: u32, max: u8) -> ObservedIoApic {
    ObservedIoApic {
        id,
        address,
        max_redirection_entry: max,
    }
}

#[test]
fn q35_pit_override_resolves_with_isa_defaults_and_exact_input() {
    let bytes = table(&[
        &controller(0, FIRST, 0),
        &override_irq(0, 0, 2, 0),
        &override_irq(0, 9, 9, 0x0f),
    ]);
    let candidate = parse_candidate(&bytes).unwrap();
    let controller = IoApic {
        id: 0,
        address: FIRST,
        gsi_base: 0,
    };
    assert!(candidate.controllers().eq([controller]));
    let routing = candidate
        .bind_observations(&[observed(0, FIRST, 23)])
        .unwrap();
    let timer = routing.resolve_isa(0).unwrap();
    assert_eq!(timer.source, 0);
    assert_eq!(
        timer.target,
        GsiTarget {
            controller,
            gsi: 2,
            input: 2
        }
    );
    assert_eq!(
        (timer.polarity, timer.trigger),
        (Polarity::ActiveHigh, Trigger::Edge)
    );
    let sci = routing.resolve_isa(9).unwrap();
    assert_eq!((sci.target.gsi, sci.target.input), (9, 9));
    assert_eq!(
        (sci.polarity, sci.trigger),
        (Polarity::ActiveLow, Trigger::Level)
    );
    let identity = routing.resolve_isa(1).unwrap();
    assert_eq!(identity.target.gsi, 1);
    assert_eq!(
        (identity.polarity, identity.trigger),
        (Polarity::ActiveHigh, Trigger::Edge)
    );
    // Both source spellings can resolve to GSI 2. Authorization and legacy
    // cascade/share policy are outside this value-only resolver.
    assert_eq!(routing.resolve_isa(2).unwrap().target, timer.target);
    assert_eq!(routing.resolve_gsi(23).unwrap().input, 23);
    assert_eq!(routing.resolve_gsi(24), Err(Error::UnknownGsi));
    assert_eq!(routing.resolve_isa(16), Err(Error::InvalidIsaSource));
}

#[test]
fn observations_are_order_independent_and_gsi_gaps_are_not_routes() {
    let bytes = table(&[
        &controller(1, FIRST, 0),
        &controller(2, SECOND, 32),
        &override_irq(0, 1, 35, 0x0d),
    ]);
    let candidate = parse_candidate(&bytes).unwrap();
    let routing = candidate
        .bind_observations(&[observed(2, SECOND, 7), observed(1, FIRST, 23)])
        .unwrap();
    let target = routing.resolve_isa(1).unwrap();
    assert_eq!((target.target.controller.id, target.target.input), (2, 3));
    assert_eq!(
        (target.polarity, target.trigger),
        (Polarity::ActiveHigh, Trigger::Level)
    );
    assert_eq!(routing.resolve_gsi(23).unwrap().controller.id, 1);
    assert_eq!(routing.resolve_gsi(24), Err(Error::UnknownGsi));
    assert_eq!(routing.resolve_gsi(31), Err(Error::UnknownGsi));
    assert_eq!(routing.resolve_gsi(32).unwrap().input, 0);
    assert_eq!(routing.resolve_gsi(39).unwrap().input, 7);
    assert_eq!(routing.resolve_gsi(40), Err(Error::UnknownGsi));
}

#[test]
fn duplicate_controller_identity_or_page_and_lapic_alias_are_invalid() {
    for duplicate in [controller(1, SECOND, 24), controller(2, FIRST, 24)] {
        let bytes = table(&[&controller(1, FIRST, 0), &duplicate]);
        assert_eq!(
            parse_candidate(&bytes).err(),
            Some(Error::DuplicateController)
        );
    }
    for address in [0, FIRST + 1, 0xfee0_0000] {
        let bytes = table(&[&controller(1, address, 0)]);
        assert_eq!(parse_candidate(&bytes).err(), Some(Error::IoApicAddress));
    }
    let mut override_address = [5, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    override_address[4..12].copy_from_slice(&u64::from(SECOND).to_le_bytes());
    let bytes = table(&[&controller(1, SECOND, 0), &override_address]);
    assert_eq!(parse_candidate(&bytes).err(), Some(Error::IoApicAddress));
    let empty = table(&[]);
    assert_eq!(parse_candidate(&empty).err(), Some(Error::NoControllers));
}

#[test]
fn malformed_known_wire_fields_do_not_change_the_general_decoder() {
    let mut io = controller(1, FIRST, 0);
    io[3] = 1;
    let bytes = table(&[&io]);
    assert_eq!(parse_candidate(&bytes).err(), Some(Error::Reserved));

    let mut padded = controller(1, FIRST, 0).to_vec();
    padded[1] = 13;
    padded.push(0);
    let bytes = table(&[&padded]);
    assert_eq!(parse_candidate(&bytes).err(), Some(Error::RecordLength));

    for record in [
        &[0, 8, 0, 0, 3, 0, 0, 0][..],
        &[5, 12, 1, 0, 0, 0, 0xe0, 0xfe, 0, 0, 0, 0][..],
        &[9, 16, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0][..],
    ] {
        let bytes = table(&[&controller(1, FIRST, 0), record]);
        assert_eq!(parse_candidate(&bytes).err(), Some(Error::Reserved));
    }
    for record in [
        &[0, 9, 0, 0, 1, 0, 0, 0, 0][..],
        &[2, 11, 0, 0, 2, 0, 0, 0, 0, 0, 0][..],
        &[5, 13, 0, 0, 0, 0, 0xe0, 0xfe, 0, 0, 0, 0, 0][..],
        &[9, 17, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0][..],
    ] {
        let bytes = table(&[&controller(1, FIRST, 0), record]);
        assert_eq!(parse_candidate(&bytes).err(), Some(Error::RecordLength));
    }
}

#[test]
fn invalid_isa_source_reserved_encodings_and_duplicate_override_are_refused() {
    for invalid in [override_irq(1, 0, 2, 0), override_irq(0, 16, 2, 0)] {
        let bytes = table(&[&controller(1, FIRST, 0), &invalid]);
        assert_eq!(parse_candidate(&bytes).err(), Some(Error::InvalidIsaSource));
    }
    for flags in [2, 8, 16, 0x8000, 0xffff] {
        let invalid = override_irq(0, 0, 2, flags);
        let bytes = table(&[&controller(1, FIRST, 0), &invalid]);
        assert_eq!(
            parse_candidate(&bytes).err(),
            Some(Error::InvalidOverrideFlags)
        );
    }
    let entry = override_irq(0, 0, 2, 0);
    let bytes = table(&[&controller(1, FIRST, 0), &entry, &entry]);
    assert_eq!(
        parse_candidate(&bytes).err(),
        Some(Error::DuplicateOverride)
    );
}

#[test]
fn complete_exact_observation_set_is_required() {
    let bytes = table(&[&controller(1, FIRST, 0), &controller(2, SECOND, 24)]);
    let candidate = parse_candidate(&bytes).unwrap();
    for invalid in [&[][..], &[observed(1, FIRST, 23)][..]] {
        assert_eq!(
            candidate.bind_observations(invalid).err(),
            Some(Error::ObservationCount)
        );
    }
    for invalid in [
        [observed(3, FIRST, 23), observed(2, SECOND, 23)],
        [observed(1, SECOND, 23), observed(2, SECOND, 23)],
    ] {
        assert_eq!(
            candidate.bind_observations(&invalid).err(),
            Some(Error::ObservationIdentity)
        );
    }
    assert_eq!(
        candidate
            .bind_observations(&[observed(1, FIRST, 23), observed(1, FIRST, 23)])
            .err(),
        Some(Error::DuplicateObservation)
    );
}

#[test]
fn observed_windows_reject_overlap_overflow_and_unknown_override() {
    let bytes = table(&[&controller(1, FIRST, 0), &controller(2, SECOND, 23)]);
    let candidate = parse_candidate(&bytes).unwrap();
    assert_eq!(
        candidate
            .bind_observations(&[observed(1, FIRST, 23), observed(2, SECOND, 0)])
            .err(),
        Some(Error::GsiOverlap)
    );

    let bytes = table(&[&controller(1, FIRST, u32::MAX - 1)]);
    let candidate = parse_candidate(&bytes).unwrap();
    let routing = candidate
        .bind_observations(&[observed(1, FIRST, 1)])
        .unwrap();
    assert_eq!(routing.resolve_gsi(u32::MAX).unwrap().input, 1);
    assert_eq!(
        candidate.bind_observations(&[observed(1, FIRST, 2)]).err(),
        Some(Error::GsiOverflow)
    );

    let bytes = table(&[&controller(1, FIRST, 0), &override_irq(0, 0, 24, 0)]);
    let candidate = parse_candidate(&bytes).unwrap();
    assert_eq!(
        candidate.bind_observations(&[observed(1, FIRST, 23)]).err(),
        Some(Error::UnknownGsi)
    );
}

#[test]
fn io_sapic_alternative_cannot_be_silently_ignored_by_apic_candidate() {
    let mut sapic = [0; 16];
    sapic[..2].copy_from_slice(&[6, 16]);
    let bytes = table(&[&controller(1, FIRST, 0), &sapic]);
    assert_eq!(
        parse_candidate(&bytes).err(),
        Some(Error::UnsupportedController)
    );
}

#[test]
fn full_controller_identity_space_and_maximum_input_remain_bounded() {
    let controllers: Vec<_> = (0..=u8::MAX)
        .map(|id| controller(id, FIRST + u32::from(id) * 4096, u32::from(id) * 256))
        .collect();
    let records: Vec<_> = controllers.iter().map(|record| record.as_slice()).collect();
    let bytes = table(&records);
    let candidate = parse_candidate(&bytes).unwrap();
    assert_eq!(candidate.controllers().count(), 256);
    let observations: Vec<_> = (0..=u8::MAX)
        .rev()
        .map(|id| observed(id, FIRST + u32::from(id) * 4096, u8::MAX))
        .collect();
    let routing = candidate.bind_observations(&observations).unwrap();
    let first = routing.resolve_gsi(0).unwrap();
    assert_eq!((first.controller.id, first.input), (0, 0));
    let last = routing.resolve_gsi(65_535).unwrap();
    assert_eq!((last.controller.id, last.input), (u8::MAX, u8::MAX));
    assert_eq!(routing.resolve_gsi(65_536), Err(Error::UnknownGsi));
}

#[test]
fn reserved_madt_flags_and_zero_lapic_override_reject_routing_only() {
    let mut bytes = table(&[&controller(1, FIRST, 0)]);
    bytes[40..44].copy_from_slice(&2u32.to_le_bytes());
    super::seal(&mut bytes, 9);
    assert_eq!(parse_candidate(&bytes).err(), Some(Error::Reserved));
    let zero_override = [5, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let bytes = table(&[&controller(1, FIRST, 0), &zero_override]);
    assert_eq!(parse_candidate(&bytes).err(), Some(Error::LocalApicAddress));
}
