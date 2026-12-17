//! Deterministic RGB PNG export using stored DEFLATE blocks.

use std::{fs, path::Path};

pub(super) fn write(path: &Path, width: u32, height: u32, rgba: &[u8]) -> crate::Result {
    fs::write(path, encode(width, height, rgba)?)?;
    Ok(())
}

pub(super) fn encode(width: u32, height: u32, rgba: &[u8]) -> crate::Result<Vec<u8>> {
    encode_pixels(width, height, rgba, false)
}

pub(super) fn encode_alpha(width: u32, height: u32, rgba: &[u8]) -> crate::Result<Vec<u8>> {
    encode_pixels(width, height, rgba, true)
}

fn encode_pixels(width: u32, height: u32, rgba: &[u8], alpha: bool) -> crate::Result<Vec<u8>> {
    if !(1..=1920).contains(&width)
        || !(1..=1080).contains(&height)
        || rgba.len() != width as usize * height as usize * 4
    {
        return Err("preview PNG dimensions do not match its buffer".into());
    }
    let channels = if alpha { 4 } else { 3 };
    let mut rows = Vec::with_capacity((width as usize * channels + 1) * height as usize);
    for row in rgba.chunks_exact(width as usize * 4) {
        rows.push(0);
        for pixel in row.as_chunks::<4>().0 {
            rows.extend_from_slice(&pixel[..channels]);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut chunks = rows.chunks(usize::from(u16::MAX)).peekable();
    while let Some(chunk) = chunks.next() {
        let len = chunk.len() as u16;
        zlib.push(u8::from(chunks.peek().is_none()));
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(chunk);
    }
    let (a, b) = rows.iter().fold((1_u32, 0_u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65_521;
        (a, (b + a) % 65_521)
    });
    zlib.extend((b << 16 | a).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, if alpha { 6 } else { 2 }, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

fn chunk(png: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    png.extend((data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend(tag);
    png.extend(data);
    png.extend(bnix_initramfs::crc32(&png[start..]).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_stream_uses_defined_order_and_verifiable_checksums() {
        let png = encode(1, 1, &[1, 2, 3, 255]).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(
            &png[41..54],
            &[0x78, 1, 1, 4, 0, 251, 255, 0, 1, 2, 3, 0, 14]
        );
        assert_eq!(&png[54..56], &[0, 7]);
        assert_eq!(&png[64..68], b"IEND");
        assert!(encode(2, 1, &[1, 2, 3, 255]).is_err());
    }
}
