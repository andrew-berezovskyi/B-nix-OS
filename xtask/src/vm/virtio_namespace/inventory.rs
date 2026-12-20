//! Deterministic read-only inventory images with a cross-directory alias control.

use std::path::Path;

use bnix_gpt::Geometry;
use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode::{self, Metadata},
    inode_index::{self, Entry as IndexEntry},
    space::Extent,
    volume::{self, RootDirectory, child},
};

use super::{FIRST, Result, checkpoint, geometry, id, partition_image, sector};
use crate::vm::virtio_write::Disk;

const DIRECTORIES: u64 = 40;
const FILES_PER_DIRECTORY: u64 = 25;
const FILES: u64 = DIRECTORIES * FILES_PER_DIRECTORY;
const LAST: u64 = 2111;
const VOLUME: [u8; 16] = [7; 16];

pub(crate) fn create_disk(output: &Path, alias: bool) -> Result<Disk> {
    let geometry = geometry(LAST);
    let mut image = partition_image(0x36, LAST);
    let root = id(1);
    let names: Vec<_> = (0..DIRECTORIES)
        .map(|index| format!("dir-{index:02}"))
        .collect();
    let records: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Entry {
            inode: id(FILES + index as u64 + 2),
            kind: Kind::Directory,
            name,
        })
        .collect();

    for (lba, entries) in (4..6).zip(records.chunks(25)) {
        directory::encode(root, entries, sector(&mut image, lba))
            .map_err(|error| format!("inventory root leaf: {error:?}"))?;
    }
    for (index, record) in records.into_iter().enumerate() {
        write_child(&mut image, geometry, index as u64, record, &names, alias)?;
    }
    let mut indexed = Vec::with_capacity((FILES + DIRECTORIES) as usize);
    for index in 0..FILES {
        let location = 128 + index;
        let inode_id = id(index + 2);
        indexed.push(IndexEntry {
            inode: inode_id,
            metadata_lba: location,
        });
        let mut data = &[][..];
        let extent = [Extent {
            start: 1200 + index,
            end: 1201 + index,
        }];
        if index < 2 {
            sector(&mut image, extent[0].start)[0] = if index == 0 { 0xa5 } else { 0x5a };
            data = &extent;
        }
        inode::encode(
            geometry,
            location,
            Metadata {
                inode: inode_id,
                len_bytes: u64::from(index < 2),
                uid: 0,
                gid: 0,
                mode: 0o600,
            },
            data,
            sector(&mut image, location),
        )
        .map_err(|error| format!("inventory regular inode: {error:?}"))?;
    }
    for index in 0..DIRECTORIES {
        indexed.push(IndexEntry {
            inode: id(FILES + index + 2),
            metadata_lba: 1600 + index,
        });
    }
    let indexes = Extent {
        start: 64,
        end: 64 + indexed.len().div_ceil(28) as u64,
    };
    for (lba, entries) in (indexes.start..indexes.end).zip(indexed.chunks(28)) {
        inode_index::encode(geometry, lba, entries, sector(&mut image, lba))
            .map_err(|error| format!("inventory inode index: {error:?}"))?;
    }
    for (slot, root_lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            root_lba,
            RootDirectory {
                inode: root,
                uid: 0,
                gid: 0,
                mode: 0o700,
            },
            &[Extent { start: 4, end: 6 }],
            &[indexes],
            sector(&mut image, root_lba),
        )
        .map_err(|error| format!("inventory root descriptor: {error:?}"))?;
        checkpoint(&mut image, geometry, VOLUME, slot, slot + 1, root_lba)?;
    }
    Disk::create_with_images(output, &image, image.clone())
}

fn write_child(
    image: &mut [u8],
    geometry: Geometry,
    index: u64,
    record: Entry<'_>,
    names: &[String],
    alias: bool,
) -> Result {
    let normal = 1700 + index * 2;
    let leaf = if index == 1 && alias { 1700 } else { normal };
    child::encode(
        geometry,
        1600 + index,
        child::Metadata {
            directory: RootDirectory {
                inode: record.inode,
                uid: 0,
                gid: 0,
                mode: 0o700,
            },
            parent: id(1),
        },
        &[Extent {
            start: leaf,
            end: leaf + 2,
        }],
        sector(image, 1600 + index),
    )
    .map_err(|error| format!("inventory child descriptor: {error:?}"))?;
    let files: Vec<_> = (0..FILES_PER_DIRECTORY)
        .map(|file| Entry {
            inode: id(index * FILES_PER_DIRECTORY + file + 2),
            kind: Kind::File,
            name: &names[file as usize],
        })
        .collect();
    for (lba, entries) in (normal..normal + 2).zip(files.chunks(24)) {
        directory::encode(record.inode, entries, sector(image, lba))
            .map_err(|error| format!("inventory child leaf: {error:?}"))?;
    }
    Ok(())
}

pub(crate) fn check(lines: &[&str], exceptions: &[&str], alias: bool) -> Result {
    let persistent = [
        "BNIX_PERSISTENT_VFS_OK processes=3 roots=distinct file_returns=11 fd_isolation=1 bad_destinations=2 denied=1 denied_reads=0 cursor=unchanged data=verified seek=verified eof=verified retired=3 frames=restored",
        "BNIX_PERSISTENT_VFS_DATA reads=2 exact=1",
    ];
    let evidence: Vec<_> = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("BNIX_PERSISTENT_VFS_"))
        .collect();
    if (alias && !evidence.is_empty()) || (!alias && evidence.as_slice() != persistent) {
        return Err("persistent native descriptor evidence differs".into());
    }
    let outcome = if alias {
        "outcome=refused error=overlap start=1700 end=1702 data_reads=0"
    } else {
        "outcome=matched directories=41 files=1000 file_bytes=2 owned_blocks=1166 mounted=1 vfs_fds=2 nested_bytes=2 data_reads=2 denied=1 denied_reads=0 process_cleanup=1"
    };
    super::verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_INVENTORY ",
        &format!("gpt=matched partition=1 first={FIRST} last={LAST} generation=2 {outcome}"),
    )
}
