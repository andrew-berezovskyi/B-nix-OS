use super::*;

const LIMIT: u64 = 0x800000;
const TEXT: u64 = 0x410000;
const DATA: u64 = 0x411000;

fn put(file: &mut [u8], offset: usize, value: u64, count: usize) {
    file[offset..offset + count].copy_from_slice(&value.to_le_bytes()[..count]);
}

fn valid() -> [u8; 0x2010] {
    let mut file = [0; 0x2010];
    file[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    put(&mut file, 16, 2, 2);
    put(&mut file, 18, 62, 2);
    put(&mut file, 20, 1, 4);
    put(&mut file, 24, TEXT, 8);
    put(&mut file, 32, 64, 8);
    put(&mut file, 52, 64, 2);
    put(&mut file, 54, 56, 2);
    put(&mut file, 56, 2, 2);
    for (header, flags, offset, address, file_size, size) in [
        (64, 5, 0x1000, TEXT, 2, 0x1000),
        (120, 6, 0x2000, DATA, 8, 0x1900),
    ] {
        for (field, value, width) in [
            (0, 1, 4),
            (4, flags, 4),
            (8, offset, 8),
            (16, address, 8),
            (32, file_size, 8),
            (40, size, 8),
            (48, 4096, 8),
        ] {
            put(&mut file, header + field, value, width);
        }
    }
    file[0x1000..0x1002].copy_from_slice(&[0x0f, 0x0b]);
    file
}

#[test]
fn describes_static_segments_and_file_backing() {
    let file = valid();
    let image = Image::parse(&file, LIMIT).unwrap();
    let mut segments = image.segments();
    let text = segments.next().unwrap();
    let data = segments.next().unwrap();
    assert_eq!(image.entry(), TEXT);
    assert_eq!(text.bytes, &[0x0f, 0x0b]);
    assert!(text.executable && !text.writable);
    assert!(data.writable && !data.executable);
    assert_eq!(data.bytes.len(), 8);
    assert_eq!(data.memory_bytes, 0x1900);
    assert_eq!(data.pages(), DATA..DATA + 2 * PAGE);
    assert!(segments.next().is_none());
}

#[test]
fn rejects_invalid_headers_and_segment_invariants() {
    for (offset, value, width, error) in [
        (4, 1, 1, Error::Header),
        (5, 2, 1, Error::Header),
        (16, 3, 2, Error::Header),
        (18, 183, 2, Error::Header),
        (32, u64::MAX, 8, Error::HeaderTable),
        (40, 0x2000, 8, Error::HeaderTable),
        (54, 55, 2, Error::HeaderTable),
        (56, 65, 2, Error::HeaderTable),
        (64, 3, 4, Error::Unsupported),
        (68, 7, 4, Error::Permissions),
        (72, 0x3000, 8, Error::FileRange),
        (72, 0x1001, 8, Error::Alignment),
        (80, u64::MAX, 8, Error::Address),
        (96, 0x1001, 8, Error::FileRange),
        (112, 3, 8, Error::Alignment),
        (136, TEXT, 8, Error::Overlap),
        (136, LIMIT, 8, Error::Address),
        (24, TEXT + 2, 8, Error::Entry),
    ] {
        let mut file = valid();
        put(&mut file, offset, value, width);
        assert_eq!(
            Image::parse(&file, LIMIT).err(),
            Some(error),
            "field at {offset}"
        );
    }
    let file = valid();
    for length in [0, 63, 64, 119, 175, 0x1001, 0x2007] {
        assert!(Image::parse(&file[..length], LIMIT).is_err());
    }
}

#[test]
fn accepts_congruent_unaligned_segments_and_bounds_sparse_images() {
    let mut file = valid();
    put(&mut file, 72, 0x1001, 8);
    put(&mut file, 80, TEXT + 1, 8);
    put(&mut file, 104, 2, 8);
    put(&mut file, 24, TEXT + 1, 8);
    assert_eq!(
        Image::parse(&file, LIMIT)
            .unwrap()
            .segments()
            .next()
            .unwrap()
            .pages(),
        TEXT..DATA
    );

    put(&mut file, 160, 0x400000, 8);
    assert_eq!(Image::parse(&file, 1 << 47).err(), Some(Error::Limit));
}
