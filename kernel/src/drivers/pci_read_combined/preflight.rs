//! Fixed-size read-only projection shared with the actual mounted image test.
//! A byte source, publication method and writable device are deliberately absent.

use super::{contract, wire};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::{
    file::Credentials,
    file_write::{self, PlannerScratch, StreamRequest, StreamScratch},
    volume_read::PathScratch,
};
use contract::{WIDTH, extent};
use core::num::NonZeroU64;

pub(super) const SECTORS: usize = 8;

pub(super) struct Preview {
    pub(super) stages: [u64; 5],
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
    let request = StreamRequest {
        volume: contract::VOLUME,
        generation: NonZeroU64::new(8).unwrap(),
        credentials: Credentials {
            uid: contract::OWNER.uid,
            gid: contract::OWNER.gid,
        },
        name: "report",
        inode: NonZeroU64::new(2).unwrap(),
        offset: 16 * 1024 * 1024 - 2,
        length: 5,
    };
    let plan = file_write::preflight_range_path(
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
    )
    .map_err(|error| match error {
        file_write::PreflightError::Lookup(_) => "combined-preview-lookup",
        file_write::PreflightError::Plan(_) => "combined-preview-plan",
    })?
    .ok_or("combined-preview-empty")?;
    let data = plan.data.ok_or("combined-preview-empty")?;
    if data != extent(1105, 1107) {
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
        inode: request.inode.get(),
        offset: request.offset,
        length: request.length,
        scan: limits.scan,
    })
}
