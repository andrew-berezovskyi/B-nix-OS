//! Checked facts from one EFI PCI I/O BAR resource descriptor.

const QWORD: u8 = 0x8a;
const QWORD_PAYLOAD: usize = 43;
pub const DESCRIPTOR_BYTES: usize = 3 + QWORD_PAYLOAD;
pub const RECORD_BYTES: usize = DESCRIPTOR_BYTES + 2;
const END_TAG: u8 = 0x79;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Memory {
    pub base: u64,
    pub alignment_field: u64,
    pub translation: u64,
    pub length: u64,
    pub width: u64,
    pub flags: u8,
}

impl Memory {
    pub fn prefetchable(self) -> bool {
        self.flags & 6 == 6
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    Length,
    Descriptor,
    Memory,
    EndTag,
    Extent,
}

pub fn memory_record(input: &[u8]) -> Result<Memory, Error> {
    if input.len() != RECORD_BYTES {
        return Err(Error::Length);
    }
    if input[0] != QWORD || input[1..3] != (QWORD_PAYLOAD as u16).to_le_bytes() {
        return Err(Error::Descriptor);
    }
    let end_checksum = input[DESCRIPTOR_BYTES + 1];
    if input[DESCRIPTOR_BYTES] != END_TAG
        || (end_checksum != 0 && input.iter().fold(0_u8, |sum, byte| sum.wrapping_add(*byte)) != 0)
    {
        return Err(Error::EndTag);
    }
    let width = field(input, 6);
    if input[3] != 0 || !matches!(width, 32 | 64) {
        return Err(Error::Memory);
    }
    let base = field(input, 14);
    let length = field(input, 38);
    if base == 0 || length < 16 || !length.is_power_of_two() || !base.is_multiple_of(length) {
        return Err(Error::Extent);
    }
    let end = base.checked_add(length).ok_or(Error::Extent)?;
    if width == 32 && end > 1 << 32 {
        return Err(Error::Extent);
    }
    Ok(Memory {
        base,
        alignment_field: field(input, 22),
        translation: field(input, 30),
        length,
        width,
        flags: input[5],
    })
}

fn field(input: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(input[offset..offset + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(record: &mut [u8; RECORD_BYTES], offset: usize, value: u64) {
        record[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn record(base: u64, size: u64, width: u64) -> [u8; RECORD_BYTES] {
        let mut bytes = [0; RECORD_BYTES];
        bytes[..3].copy_from_slice(&[QWORD, QWORD_PAYLOAD as u8, 0]);
        bytes[5] = 6;
        put(&mut bytes, 6, width);
        put(&mut bytes, 14, base);
        put(&mut bytes, 22, size - 1);
        put(&mut bytes, 38, size);
        bytes[DESCRIPTOR_BYTES] = END_TAG;
        bytes
    }

    #[test]
    fn retains_edk2_alignment_and_translation_as_separate_raw_fields() {
        let mut bytes = record(0x1_2000_0000, 16384, 64);
        put(&mut bytes, 30, 0x200000);
        let bar = memory_record(&bytes).unwrap();
        assert_eq!(
            bar,
            Memory {
                base: 0x1_2000_0000,
                alignment_field: 16383,
                translation: 0x200000,
                length: 16384,
                width: 64,
                flags: 6,
            },
        );
        assert!(bar.prefetchable());
    }

    #[test]
    fn rejects_truncation_unknown_records_and_bad_end_tag_checksum() {
        let mut bytes = record(0x8000_0000, 4096, 32);
        assert_eq!(
            memory_record(&bytes[..RECORD_BYTES - 1]),
            Err(Error::Length)
        );
        bytes[1] = 42;
        assert_eq!(memory_record(&bytes), Err(Error::Descriptor));
        bytes[1] = 43;
        bytes[DESCRIPTOR_BYTES] = 0x78;
        assert_eq!(memory_record(&bytes), Err(Error::EndTag));
        bytes[DESCRIPTOR_BYTES] = END_TAG;
        bytes[DESCRIPTOR_BYTES + 1] = 1;
        assert_eq!(memory_record(&bytes), Err(Error::EndTag));
    }

    #[test]
    fn rejects_io_zero_misaligned_wrapped_and_too_wide_intervals() {
        let mut bytes = record(0x8000_0000, 4096, 32);
        bytes[3] = 1;
        assert_eq!(memory_record(&bytes), Err(Error::Memory));
        for (base, length, width) in [
            (0, 4096, 32),
            (0x8000_0100, 4096, 32),
            (0x8000_0000, 8193, 32),
            (0xffff_ffff_ffff_f000, 4096, 64),
            (0x1_0000_0000, 4096, 32),
        ] {
            assert_eq!(
                memory_record(&record(base, length, width)),
                Err(Error::Extent)
            );
        }
    }
}
