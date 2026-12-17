use super::*;

fn report() -> [u8; REPORT_BYTES] {
    let mut bytes = [0; REPORT_BYTES];
    bytes[..HEADER_BYTES].copy_from_slice(HEADER);
    for (index, entry) in bytes[HEADER_BYTES..]
        .chunks_exact_mut(ENTRY_BYTES)
        .enumerate()
    {
        let id = index as u64 + 1;
        entry[..8].copy_from_slice(&id.to_le_bytes());
        entry[8..16].copy_from_slice(&(id * 513).to_le_bytes());
        entry[16..].fill(id as u8);
    }
    bytes
}

#[test]
fn decodes_fixed_order_and_exact_byte_counts_for_base_content() {
    let files = decode(&report()).unwrap();
    for (index, file) in files.iter().enumerate() {
        let id = index as u64 + 1;
        assert_eq!(file.id.get(), id);
        assert_eq!(file.component, Component::Base);
        assert_eq!(file.bytes, id * 513);
        assert_eq!(file.sha256, [id as u8; 32]);
    }
}

#[test]
fn rejects_noncanonical_or_oversized_reports() {
    let original = report();
    assert_eq!(decode(&original[..REPORT_BYTES - 1]), Err(Error::Size));
    for (offset, value, error) in [
        (0, 0, Error::Format),
        (8, 2, Error::Format),
        (15, 1, Error::Format),
        (HEADER_BYTES + ENTRY_BYTES, 1, Error::Order),
        (HEADER_BYTES + ENTRY_BYTES * 3, 0, Error::Order),
    ] {
        let mut bytes = original;
        bytes[offset] = value;
        assert_eq!(decode(&bytes), Err(error));
    }
    for length in [0, MAX_ESP_BYTES, u64::MAX] {
        let mut bytes = original;
        bytes[HEADER_BYTES + 8..HEADER_BYTES + 16].copy_from_slice(&length.to_le_bytes());
        assert_eq!(decode(&bytes), Err(Error::Length));
    }
}
