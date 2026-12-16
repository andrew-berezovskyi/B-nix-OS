extern crate std;

use std::vec;
use std::vec::Vec;

use super::*;

fn seal(bytes: &mut [u8], checksum_offset: usize) {
    bytes[checksum_offset] = 0;
    let total = bytes.iter().copied().fold(0u8, u8::wrapping_add);
    bytes[checksum_offset] = total.wrapping_neg();
}

fn rsdp(rsdt: u32, xsdt: u64) -> [u8; 36] {
    let mut bytes = [0; 36];
    bytes[..8].copy_from_slice(b"RSD PTR ");
    bytes[15] = 2;
    bytes[16..20].copy_from_slice(&rsdt.to_le_bytes());
    bytes[20..24].copy_from_slice(&36u32.to_le_bytes());
    bytes[24..32].copy_from_slice(&xsdt.to_le_bytes());
    seal(&mut bytes[..20], 8);
    seal(&mut bytes, 32);
    bytes
}

fn sdt(signature: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; SDT_HEADER_BYTES];
    bytes[..4].copy_from_slice(signature);
    let length = (bytes.len() + body.len()) as u32;
    bytes[4..8].copy_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(body);
    seal(&mut bytes, 9);
    bytes
}

#[test]
fn prefers_extended_pointer_and_supports_legacy_only_firmware() {
    let address = 0x1_2345_6000;
    assert_eq!(
        root_pointer(&rsdp(0x8000, address)),
        Ok(Root::Xsdt(address))
    );
    assert_eq!(root_pointer(&rsdp(0x8000, 0)), Ok(Root::Rsdt(0x8000)));
    let mut legacy = rsdp(0x8000, 0);
    legacy[15] = 0;
    seal(&mut legacy[..20], 8);
    assert_eq!(root_pointer(&legacy[..20]), Ok(Root::Rsdt(0x8000)));
    assert_eq!(root_pointer(&rsdp(0, 0)), Err(Error::Address));
}

#[test]
fn validates_both_rsdp_checksums_and_bounds_declared_length() {
    let bytes = rsdp(0x8000, 0x9000);
    for end in 0..bytes.len() {
        assert_eq!(root_pointer(&bytes[..end]), Err(Error::Truncated));
    }
    let mut invalid = bytes;
    invalid[9] ^= 1;
    seal(&mut invalid, 32);
    assert_eq!(root_pointer(&invalid), Err(Error::Checksum));
    invalid = bytes;
    invalid[24] ^= 1;
    assert_eq!(root_pointer(&invalid), Err(Error::Checksum));
    for length in [35, MAX_RSDP_BYTES as u32 + 1, u32::MAX] {
        invalid = bytes;
        invalid[20..24].copy_from_slice(&length.to_le_bytes());
        assert_eq!(root_pointer(&invalid), Err(Error::Length));
    }
}

#[test]
fn accepts_unaligned_sdt_storage_and_ignores_adjacent_bytes() {
    let mut bytes = vec![0xff];
    let address = 0x1_0000_1000u64;
    let table = sdt(b"XSDT", &address.to_le_bytes());
    bytes.extend(&table);
    bytes.push(0xff);
    assert_eq!(sdt_length(&bytes[1..]), Ok(table.len()));
    let xsdt = Table::parse(&bytes[1..]).unwrap();
    assert_eq!(xsdt.signature(), *b"XSDT");
    let entries: Vec<_> = xsdt.root_entries(Root::Xsdt(0x8000)).unwrap().collect();
    assert_eq!(entries, [address]);
    assert!(matches!(
        xsdt.root_entries(Root::Rsdt(0x8000)),
        Err(Error::Signature)
    ));
}

#[test]
fn rejects_malformed_table_or_root_entry_array() {
    let valid = sdt(b"RSDT", &0x1_0000u32.to_le_bytes());
    for length in 0..valid.len() {
        assert!(matches!(
            Table::parse(&valid[..length]),
            Err(Error::Truncated)
        ));
    }
    let mut invalid = valid;
    invalid[9] ^= 1;
    assert!(matches!(Table::parse(&invalid), Err(Error::Checksum)));
    invalid[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(sdt_length(&invalid), Err(Error::Length));
    for body in [&[0; 3][..], &vec![0; MAX_ROOT_ENTRIES * 4 + 4]] {
        let invalid = sdt(b"RSDT", body);
        let rsdt = Table::parse(&invalid).unwrap();
        assert!(matches!(
            rsdt.root_entries(Root::Rsdt(0x8000)),
            Err(Error::Length)
        ));
    }
    let invalid = sdt(b"RSDT", &[0; 4]);
    let rsdt = Table::parse(&invalid).unwrap();
    assert!(matches!(
        rsdt.root_entries(Root::Rsdt(0x8000)),
        Err(Error::Address)
    ));
}
