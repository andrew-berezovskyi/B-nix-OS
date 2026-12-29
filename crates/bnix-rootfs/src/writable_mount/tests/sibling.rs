use super::*;
use namespace_edit::nested::sibling;

fn siblings() -> Disk {
    let mut disk = nested_write_disk();
    let geometry = disk.geometry();
    let decoded = disk.sectors[5];
    let records = inode_index::Index::parse(geometry, 5, &decoded).unwrap();
    inode_index::encode_entries(
        geometry,
        5,
        records
            .entries()
            .chain(core::iter::once(inode_index::Entry {
                inode: id(6),
                metadata_lba: 15,
            })),
        &mut disk.sectors[5],
    )
    .unwrap();
    directory::encode(
        id(2),
        &[
            Entry {
                inode: id(6),
                kind: Kind::Directory,
                name: "archive",
            },
            Entry {
                inode: id(3),
                kind: Kind::Directory,
                name: "notes",
            },
        ],
        &mut disk.sectors[7],
    )
    .unwrap();
    volume::child::encode(
        geometry,
        15,
        volume::child::Metadata {
            parent: id(2),
            directory: RootDirectory {
                inode: id(6),
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: 0o700,
            },
        },
        &[],
        &mut disk.sectors[15],
    )
    .unwrap();
    disk
}

struct Buffers {
    sectors: [[u8; WIDTH]; 6],
    claims: [Extent; 24],
    previous: [Extent; 24],
    nodes: [inventory::Node; 8],
    jobs: [inventory::DirectoryJob; 4],
}

impl Buffers {
    fn new() -> Self {
        Self {
            sectors: [[0; WIDTH]; 6],
            claims: [EMPTY; 24],
            previous: [EMPTY; 24],
            nodes: [inventory::Node::default(); 8],
            jobs: [inventory::DirectoryJob::default(); 4],
        }
    }
    fn scratch(&mut self, claims: usize) -> namespace_edit::Scratch<'_> {
        let [root, leaf, index, new_leaf, new_index, transfer] = &mut self.sectors;
        namespace_edit::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.claims[..claims],
            previous_claims: &mut self.previous,
            root,
            leaf,
            index,
            new_leaf,
            new_index,
            transfer,
        }
    }
}

#[test]
fn sibling_plan_encodes_both_parents_and_retains_the_file_without_staging() {
    let mut disk = siblings();
    let original = disk.sectors;
    let mut owner = mount(&mut disk);
    let mut root = [0; WIDTH];
    let mut reader = owner.reader(&mut root).unwrap();
    let mut grant = |path| {
        let mut lookup = Lookup::new();
        let scratch = nested_lookup(&mut lookup);
        reader
            .open_parent_for_edit(path, OWNER, scratch.path, scratch.limits)
            .unwrap()
    };
    let source = grant("docs/notes");
    let destination = grant("docs/archive");
    let checkpoint = owner.checkpoint();
    let request = || sibling::Request {
        checkpoint,
        credentials: OWNER,
        source: &source,
        destination: &destination,
        inode: id(4),
        old_name: "report",
        new_name: "stored",
    };
    let mut buffers = Buffers::new();
    let mut extra = [0; WIDTH];
    assert_eq!(
        sibling::prepare(
            owner.device,
            request(),
            &[extent(16, 40)],
            buffers.scratch(24),
            &mut extra,
            8
        )
        .err(),
        Some(namespace_edit::Error::Full)
    );
    assert_eq!(
        sibling::prepare(
            owner.device,
            request(),
            &[],
            buffers.scratch(24),
            &mut extra,
            3
        )
        .err(),
        Some(namespace_edit::Error::Inventory(inventory::Error::Budget))
    );
    assert_eq!(
        sibling::prepare(
            owner.device,
            request(),
            &[],
            buffers.scratch(24),
            &mut extra[..WIDTH - 1],
            8
        )
        .err(),
        Some(namespace_edit::Error::Scratch)
    );
    let mut stale = request();
    stale.inode = id(5);
    assert_eq!(
        sibling::prepare(owner.device, stale, &[], buffers.scratch(24), &mut extra, 8).err(),
        Some(namespace_edit::Error::Stale)
    );
    let planned = sibling::prepare(
        owner.device,
        request(),
        &[],
        buffers.scratch(24),
        &mut extra,
        8,
    )
    .unwrap();
    assert_eq!(planned.checkpoint.generation, id(8));
    assert_eq!(planned.previous.generation, id(7));
    assert_eq!(planned.slot, 1);
    assert_eq!(planned.geometry, owner.device.geometry());
    assert_eq!(planned.transfer.len(), WIDTH);
    assert!(planned.source_leaf.is_none());
    assert_eq!(planned.root_lba, 20);
    let [
        destination_leaf,
        source_parent,
        destination_parent,
        new_index,
    ] = planned.following;
    let replacement = volume::Root::parse(planned.geometry, 20, planned.root).unwrap();
    assert!(replacement.index_extents().eq([extent(19, 20)]));
    let records = inode_index::Index::parse(planned.geometry, 19, new_index).unwrap();
    assert_eq!(records.lookup(id(3)), Some(17));
    assert_eq!(records.lookup(id(6)), Some(18));
    assert_eq!(records.lookup(id(4)), Some(10));
    let source_descriptor =
        volume::child::Child::parse(planned.geometry, 17, source_parent).unwrap();
    assert_eq!(source_descriptor.metadata, source.metadata());
    assert_eq!(source_descriptor.leaf_extents().len(), 0);
    let destination_descriptor =
        volume::child::Child::parse(planned.geometry, 18, destination_parent).unwrap();
    assert_eq!(destination_descriptor.metadata, destination.metadata());
    assert!(destination_descriptor.leaf_extents().eq([extent(16, 17)]));
    let target = directory::Directory::parse(destination_leaf).unwrap();
    assert_eq!(target.owner(), id(6));
    assert_eq!(target.lookup("stored").unwrap().inode, id(4));
    assert_eq!((owner.device.writes, owner.device.flushes), (0, 0));
    assert_eq!(owner.device.sectors, original);
}
