//! Fixed-size read-only projection shared with the actual mounted image test.
//! Only an immutable patch and a reader are accepted; pages never reach a write path.

use super::{contract, report_patch, wire};
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_rootfs::{
    Checkpoint,
    file::Credentials,
    file_write::{self, PlannerScratch, Request, StreamScratch},
    inventory,
    publication_guard::Snapshot,
    recover, root_checksum,
    space::Extent,
    volume_read::PathScratch,
};
use contract::{WIDTH, extent};
use core::num::NonZeroU64;

pub(super) const SECTORS: usize = 8;

pub(super) struct Preview {
    pub(super) stages: [u64; 5],
    pub(super) data_checked: usize,
    pub(super) inode: u64,
    pub(super) offset: u64,
    pub(super) length: u64,
    pub(super) scan: u32,
}

/// Pure wire predicate shared by the read-only preview and mounted fixture.
/// The position is a zero-based proposal ordinal, never an acknowledgement.
/// The caller independently checks the protected maps and applicable phase.
pub(super) fn check_stage(
    position: u64,
    block: u64,
    proposed: &[u8],
    expected: &mut [u8; WIDTH],
) -> Result<(), &'static str> {
    const BAD: &str = "combined-wire";
    if block.checked_sub(1105) != Some(position) || proposed.len() != WIDTH {
        return Err(BAD);
    }
    match block {
        1105 | 1106 => report_patch::expected(block, expected)?,
        1107 => wire::metadata(block, expected)?,
        1108 => wire::index_page(block, 0, 29, expected)?,
        1109 => wire::root_sector(block, expected)?,
        _ => return Err(BAD),
    }
    if proposed != expected {
        return Err(BAD);
    }
    Ok(())
}

/// Reuse both inventories after the guard copied its maps. The path lookup
/// uses separately owned index entries and two existing scan sectors.
#[inline(never)]
pub(super) fn check(
    device: &mut impl BlockDevice,
    retained: Snapshot,
    mut planner: PlannerScratch<'_>,
    path: PathScratch<'_>,
    sectors: &mut [[u8; WIDTH]],
) -> Result<Preview, &'static str> {
    let limits = contract::resources(9);
    if sectors.len() != SECTORS
        || path.index.len() != limits.lookup
        || planner.nodes.len() != limits.planner.nodes
        || planner.jobs.len() != limits.planner.jobs
        || planner.current_claims.len() != limits.planner.claims
        || planner.previous_claims.len() != limits.previous_claims
    {
        return Err("combined-preview-capacity");
    }
    let (fixed, stage) = sectors.split_at_mut(SECTORS - 2);
    let [root, leaf, index, inode, new_index, transfer] = fixed else {
        return Err("combined-preview-capacity");
    };
    let request = Request {
        volume: contract::VOLUME,
        generation: NonZeroU64::new(8).unwrap(),
        credentials: Credentials {
            uid: contract::OWNER.uid,
            gid: contract::OWNER.gid,
        },
        name: "report",
        inode: NonZeroU64::new(2).unwrap(),
        offset: 16 * 1024 * 1024 - 2,
        bytes: b"RANGE",
    };
    let offset = request.offset;
    let length = request.bytes.len() as u64;
    let inode_id = request.inode.get();
    let mut data_checked = 0;
    let mut expected = [0u8; WIDTH];
    let plan = file_write::preview_range_path(
        device,
        request,
        path,
        limits.path,
        &[],
        StreamScratch {
            nodes: planner.nodes,
            jobs: planner.jobs,
            current_claims: planner.current_claims,
            previous_claims: planner.previous_claims,
            root,
            leaf,
            index,
            inode,
            new_index,
            transfer,
            stage: stage.as_flattened_mut(),
        },
        limits.scan,
        |destination, proposed| {
            if data_checked >= 2
                || check_stage(data_checked as u64, destination, proposed, &mut expected).is_err()
            {
                return false;
            }
            data_checked += 1;
            true
        },
    )
    .map_err(|error| match error {
        file_write::PreviewError::Prepare(file_write::PreflightError::Lookup(_)) => {
            "combined-preview-lookup"
        }
        file_write::PreviewError::Prepare(file_write::PreflightError::Plan(_)) => {
            "combined-preview-plan"
        }
        file_write::PreviewError::OldRead(_) | file_write::PreviewError::ShortOldRead { .. } => {
            "combined-preview-read"
        }
        file_write::PreviewError::Rejected => "combined-preview-data",
    })?
    .ok_or("combined-preview-empty")?;
    let data = plan.data.ok_or("combined-preview-empty")?;
    if data_checked != 2 || data != extent(1105, 1107) {
        return Err("combined-preview-data");
    }
    let stages = [
        data.start,
        data.end - 1,
        plan.inode_lba,
        plan.index_lba,
        plan.root_lba,
    ];
    // Independent wire encoding covers all bytes, including unused tails.
    // The separate report source projection already checked the two inputs.
    check_stage(2, plan.inode_lba, &stage[1], transfer).map_err(|_| "combined-preview-inode")?;
    check_stage(3, plan.index_lba, new_index, transfer).map_err(|_| "combined-preview-index")?;
    check_stage(4, plan.root_lba, root, transfer).map_err(|_| "combined-preview-root")?;
    // Reuse the transfer page for the candidate record and the obsolete
    // leaf for recovery scratch. The real selected slot stays on the reader.
    let generation = retained
        .current
        .generation
        .get()
        .checked_add(1)
        .and_then(NonZeroU64::new)
        .ok_or("combined-preview-generation")?;
    let candidate = Checkpoint {
        volume: retained.current.volume,
        generation,
        root_lba: plan.root_lba,
        root_checksum: root_checksum(root),
    };
    candidate
        .encode(device.geometry(), transfer)
        .map_err(|_| "combined-preview-encode")?;
    verify_pair(device, retained, transfer, root, leaf)?;
    // These four pages are dead after preparation and checkpoint recovery.
    // Reuse the exact mounted scratch budget. The proposed data sectors are
    // already inspected separately; inventory only needs reachable metadata.
    let [spare, proposed_inode] = stage else {
        return Err("combined-preview-capacity");
    };
    let mut pages = [leaf, index, inode, spare];
    scan_pair(
        &mut ProjectedTree {
            device,
            inode: proposed_inode,
            index: new_index,
            root,
        },
        Snapshot {
            slot: retained.slot ^ 1,
            current: candidate,
            previous: retained.current,
        },
        &mut planner,
        &mut pages,
    )?;
    // Restore both *actual* ownership prefixes for the existing mount gate.
    // A failed scan aborts admission; the caller still returns both banks.
    scan_pair(device, retained, &mut planner, &mut pages)?;
    // Inventory follows the previously captured roots. It cannot detect that
    // either slot changed during those scans. Bind the actual pair again.
    super::SnapshotReads::new(device).verify_pair(retained)?;
    Ok(Preview {
        stages,
        inode: inode_id,
        offset,
        length,
        data_checked,
        scan: limits.scan,
    })
}

// A private two-sector overlay, never a writable backend. Recovery reads the
// proposed slot and planned root from memory. The retained slot and its exact
// root still come from the exclusive reader. No other LBA is in this view.
struct Prospective<'a, D> {
    device: &'a mut D,
    record: &'a [u8; WIDTH],
    root: &'a [u8; WIDTH],
}

impl<D: BlockDevice> BlockDevice for Prospective<'_, D> {
    type Error = ();

    fn geometry(&self) -> Geometry {
        self.device.geometry()
    }

    fn read_blocks(&mut self, range: core::ops::Range<u64>, out: &mut [u8]) -> Result<usize, ()> {
        if out.len() != WIDTH || range.end.checked_sub(range.start) != Some(1) {
            return Err(());
        }
        match range.start {
            0 => out.copy_from_slice(self.record),
            1109 => out.copy_from_slice(self.root),
            1 | 3 => return self.device.read_blocks(range, out).map_err(|_| ()),
            _ => return Err(()),
        }
        Ok(WIDTH)
    }
}

/// Recovery may accept a single surviving checkpoint. This projection must
/// instead select the new page and retain the *complete* prior selected point.
/// No other staged pages, allocation summaries or durability are inferred.
pub(super) fn verify_pair(
    device: &mut impl BlockDevice,
    retained: Snapshot,
    record: &[u8; WIDTH],
    root: &[u8; WIDTH],
    scratch: &mut [u8; WIDTH],
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    if geometry != contract::geometry()
        || retained.slot != 1
        || retained.current.volume != contract::VOLUME
        || retained.previous.volume != contract::VOLUME
        || retained.current.generation.get() != 8
        || contract::expected_slot(retained.current, retained.previous) != Some(retained.slot)
    {
        return Err("combined-preview-retained");
    }
    let proposed =
        Checkpoint::decode(geometry, record).map_err(|_| "combined-preview-checkpoint")?;
    let canonical = wire::checkpoint_for_slot(9, u64::from(retained.slot ^ 1), scratch)
        .map_err(|_| "combined-preview-checkpoint")?;
    if proposed != canonical
        || root != scratch
        || contract::expected_slot(proposed, retained.current) != Some(retained.slot ^ 1)
    {
        return Err("combined-preview-checkpoint");
    }
    let observed = recover(
        &mut Prospective {
            device,
            record,
            root,
        },
        scratch,
    )
    .map_err(|_| "combined-preview-recovery")?;
    if observed.slot != (retained.slot ^ 1)
        || observed.checkpoint != proposed
        || observed.other.ok() != Some(retained.current)
    {
        return Err("combined-preview-peer");
    }
    Ok(())
}

/// Metadata-only overlay for the generation-nine inventory. Never consult
/// unallocated destinations on the backing reader. The retained generation
/// keeps its own root, first index page and original report inode.
struct ProjectedTree<'a, D> {
    device: &'a mut D,
    inode: &'a [u8; WIDTH],
    index: &'a [u8; WIDTH],
    root: &'a [u8; WIDTH],
}

impl<D: BlockDevice> BlockDevice for ProjectedTree<'_, D> {
    type Error = ();

    fn geometry(&self) -> Geometry {
        self.device.geometry()
    }

    fn read_blocks(&mut self, range: core::ops::Range<u64>, out: &mut [u8]) -> Result<usize, ()> {
        if out.len() != WIDTH || range.end.checked_sub(range.start) != Some(1) {
            return Err(());
        }
        match range.start {
            1107 => out.copy_from_slice(self.inode),
            1108 => out.copy_from_slice(self.index),
            1109 => out.copy_from_slice(self.root),
            3..=1104 => return self.device.read_blocks(range, out).map_err(|_| ()),
            _ => return Err(()),
        }
        Ok(WIDTH)
    }
}

// Use the same complete pair predicate for a proposal overlay or a reader of
// physically staged sectors. Return both summaries with their root pages and
// claim prefixes still in the supplied scratch. On error neither is usable.
// A claim bank includes its companion's root. Generation eight paired with
// root 1109 therefore needs a fresh scan, even though its own bytes are old.
#[inline(never)]
pub(super) fn scan_pair(
    device: &mut impl BlockDevice,
    pair: Snapshot,
    banks: &mut PlannerScratch<'_>,
    pages: &mut [&mut [u8; WIDTH]; 4],
) -> Result<[inventory::Summary; 2], &'static str> {
    let limits = contract::resources(9);
    let [root, peer_root, leaf, inode] = pages;
    let mut scan = |point, other, claims: &mut [Extent], page: &mut [u8]| {
        inventory::scan(
            device,
            point,
            Some(other),
            inventory::Scratch {
                nodes: banks.nodes,
                jobs: banks.jobs,
                claims,
                root: page,
                leaf: *leaf,
                inode: *inode,
            },
            limits.scan,
        )
        .map_err(|_| "combined-preview-inventory")
    };
    let active = scan(pair.current, pair.previous, banks.current_claims, *root)?;
    let retained = scan(
        pair.previous,
        pair.current,
        banks.previous_claims,
        *peer_root,
    )?;
    let selected =
        contract::TreeView::from_scan(pair.current, *root, &active, banks.current_claims)?;
    let peer =
        contract::TreeView::from_scan(pair.previous, *peer_root, &retained, banks.previous_claims)?;
    contract::check_views(device.geometry(), pair.slot, &selected, &peer, &limits)?;
    Ok([active, retained])
}

#[cfg(test)]
mod tests {
    use super::super::super::{FIRST, TAG, initial_image, sector};
    use super::*;

    struct Reader(Vec<u8>);

    impl BlockDevice for Reader {
        type Error = ();

        fn geometry(&self) -> Geometry {
            contract::geometry()
        }

        fn read_blocks(
            &mut self,
            range: core::ops::Range<u64>,
            out: &mut [u8],
        ) -> Result<usize, ()> {
            assert_eq!(range.end, range.start + 1);
            assert!(
                range.start < 1105,
                "no staged sector can come from the reader"
            );
            let start = (FIRST + range.start) as usize * WIDTH;
            out.copy_from_slice(&self.0[start..start + WIDTH]);
            Ok(WIDTH)
        }
    }

    #[test]
    fn combined_scale_preview_scans_both_trees_with_their_proposed_peer_root() {
        let mut media = Reader(initial_image(TAG));
        let mut root = [0; WIDTH];
        let mut index = [0; WIDTH];
        let mut inode = [0; WIDTH];
        wire::root_sector(1109, &mut root).unwrap();
        wire::index_page(1108, 0, 29, &mut index).unwrap();
        wire::metadata(1107, &mut inode).unwrap();
        let old = recover(&mut media, &mut [0; WIDTH]).unwrap();
        let original = Snapshot {
            slot: old.slot,
            current: old.checkpoint,
            previous: old.other.unwrap(),
        };
        let next = Snapshot {
            slot: 0,
            current: Checkpoint {
                volume: contract::VOLUME,
                generation: NonZeroU64::new(9).unwrap(),
                root_lba: 1109,
                root_checksum: root_checksum(&root),
            },
            previous: original.current,
        };
        let demand = contract::resources(9).planner;
        let mut banks = PlannerScratch {
            nodes: &mut vec![inventory::Node::default(); demand.nodes],
            jobs: &mut vec![inventory::DirectoryJob::default(); demand.jobs],
            current_claims: &mut vec![extent(0, 0); demand.claims],
            previous_claims: &mut vec![extent(0, 0); demand.claims],
        };
        let mut pages = [[0u8; WIDTH]; 4];
        let pages = &mut pages.each_mut();
        scan_pair(&mut media, original, &mut banks, pages).unwrap();
        let before = banks.current_claims[..1021].to_vec();
        let peer = banks.previous_claims[..1021].to_vec();
        let mut projection = ProjectedTree {
            device: &mut media,
            inode: &inode,
            index: &index,
            root: &root,
        };
        scan_pair(&mut projection, next, &mut banks, pages).unwrap();
        assert_eq!(banks.previous_claims[0], extent(3, 4));
        assert!(banks.previous_claims[..1021].contains(&extent(1109, 1110)));
        // A well-formed inode with the same length and extent count but a
        // displaced replacement run must fail the independent ownership map.
        let mut moved = [0; WIDTH];
        bnix_rootfs::inode::encode(
            contract::geometry(),
            1107,
            bnix_rootfs::inode::Metadata {
                inode: NonZeroU64::new(2).unwrap(),
                uid: contract::OWNER.uid,
                gid: contract::OWNER.gid,
                mode: 0o640,
                len_bytes: 32 * 1024 * 1024,
            },
            &[
                extent(70000, 102767),
                extent(1200, 1202),
                extent(2001, 34768),
            ],
            &mut moved,
        )
        .unwrap();
        projection.inode = &moved;
        assert_eq!(
            scan_pair(&mut projection, next, &mut banks, pages),
            Err("combined-metadata")
        );
        // The proposed tree no longer reaches the previous report inode;
        // the retained scan must still observe a damaged original sector.
        projection.inode = &inode;
        sector(&mut projection.device.0, 90)[0] ^= 1;
        assert_eq!(
            scan_pair(&mut projection, next, &mut banks, pages),
            Err("combined-preview-inventory")
        );
        sector(&mut projection.device.0, 90)[0] ^= 1;
        scan_pair(&mut media, original, &mut banks, pages).unwrap();
        assert_eq!(&banks.current_claims[..1021], before);
        assert_eq!(&banks.previous_claims[..1021], peer);
    }
}
