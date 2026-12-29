//! Fixed-size read-only projection shared with the actual mounted image test.
//! Only an immutable patch and a reader are accepted; pages never reach a write path.

use super::{contract, report_patch, wire};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::{
    file::Credentials,
    file_write::{self, PlannerScratch, Request, StreamScratch},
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

/// Reuse both inventories after the guard copied its maps. The path lookup
/// uses separately owned index entries and two existing scan sectors.
#[inline(never)]
pub(super) fn check(
    device: &mut impl BlockDevice,
    planner: PlannerScratch<'_>,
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
            if [1105, 1106].get(data_checked) != Some(&destination)
                || report_patch::expected(destination, &mut expected).is_err()
                || proposed != expected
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
    wire::metadata(plan.inode_lba, transfer)?;
    if &stage[1] != transfer {
        return Err("combined-preview-inode");
    }
    wire::index_page(plan.index_lba, 0, 29, transfer)?;
    if new_index != transfer {
        return Err("combined-preview-index");
    }
    wire::root_sector(plan.root_lba, transfer)?;
    if root != transfer {
        return Err("combined-preview-root");
    }
    Ok(Preview {
        stages,
        inode: inode_id,
        offset,
        length,
        data_checked,
        scan: limits.scan,
    })
}
