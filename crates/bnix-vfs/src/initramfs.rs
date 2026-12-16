//! Read-only file handles over the validated immutable boot archive.

use bnix_initramfs::Archive;
use core::convert::Infallible;

use crate::ReadFile;

pub struct ArchiveFile<'a> {
    bytes: &'a [u8],
}

impl<'a> ArchiveFile<'a> {
    /// Open a canonical absolute path in the supplied archive.
    pub fn open(archive: &Archive<'a>, path: &str) -> Option<Self> {
        archive.file(path).map(|bytes| Self { bytes })
    }
}

impl ReadFile for ArchiveFile<'_> {
    type Error = Infallible;

    fn length(&mut self) -> Result<u64, Self::Error> {
        Ok(self.bytes.len() as u64)
    }

    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error> {
        let Some(input) = usize::try_from(offset)
            .ok()
            .and_then(|offset| self.bytes.get(offset..))
        else {
            return Ok(0);
        };
        let count = input.len().min(output.len());
        output[..count].copy_from_slice(&input[..count]);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use bnix_initramfs::{MAGIC, crc32};

    use super::*;
    use crate::{Descriptors, Seek};

    #[test]
    fn opens_real_validated_archive_and_reads_exact_file_contents() {
        const PATH: &[u8; 9] = b"etc/motd2";
        const PAYLOAD: &[u8; 7] = b"ready!\n";
        let mut data = [0; 12 + 8 + PATH.len() + PAYLOAD.len() + 4];
        data[..8].copy_from_slice(MAGIC);
        data[8..12].copy_from_slice(&1_u32.to_le_bytes());
        data[12..14].copy_from_slice(&(PATH.len() as u16).to_le_bytes());
        data[16..20].copy_from_slice(&(PAYLOAD.len() as u32).to_le_bytes());
        let tail = data.len() - 4;
        data[20..20 + PATH.len()].copy_from_slice(PATH);
        data[20 + PATH.len()..tail].copy_from_slice(PAYLOAD);
        let checksum = crc32(&data[..tail]);
        data[tail..].copy_from_slice(&checksum.to_le_bytes());
        let archive = Archive::parse(&data).unwrap();

        assert!(ArchiveFile::open(&archive, "/etc").is_none());
        assert!(ArchiveFile::open(&archive, "/etc/../etc/motd2").is_none());
        let mut descriptors = Descriptors::<ArchiveFile<'_>, 1>::new();
        let descriptor = descriptors
            .insert(ArchiveFile::open(&archive, "/etc/motd2").unwrap())
            .ok()
            .unwrap();
        let mut output = [b'?'; 8];
        assert_eq!(descriptors.seek(descriptor, Seek::Absolute(2)), Ok(2));
        assert_eq!(descriptors.read(descriptor, &mut output), Ok(5));
        assert_eq!(output, *b"ady!\n???");
        assert_eq!(descriptors.read(descriptor, &mut output), Ok(0));
    }
}
