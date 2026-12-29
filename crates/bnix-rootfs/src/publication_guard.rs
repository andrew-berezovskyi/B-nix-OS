//! Independent bounded write-admission guard for a single exclusive volume owner.
//!
//! The caller supplies complete, validated inventory scans from the same
//! exclusive transport. A guard checks reachability and command ordering but
//! cannot itself attest that an acknowledged transport operation is durable.

use bnix_gpt::Geometry;

#[cfg(feature = "alloc")]
use alloc::vec::Vec;

use crate::{Checkpoint, space::Extent};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub slot: u8,
    pub current: Checkpoint,
    pub previous: Checkpoint,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub writes: u64,
    pub flushes: u64,
    pub commits: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Geometry,
    Snapshot,
    Inventory,
    Reachability,
    Order,
    Protected,
    Duplicate,
    Overflow,
    Poisoned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlushKind {
    Root,
    Checkpoint,
}

impl Counts {
    /// Match an exact publication prefix before submitting a barrier. Each
    /// entry counts staged sectors only, followed by one checkpoint sector.
    /// Counts reflect acknowledged operations. This does not grant access
    /// to a sector or replace the guard's phase and in-flight checks.
    pub fn expected_flush(self, stages: &[u64]) -> Option<FlushKind> {
        let index = usize::try_from(self.commits).ok()?;
        let (&current, previous) = stages.get(..=index)?.split_last()?;
        if current == 0 || previous.contains(&0) {
            return None;
        }
        let writes = previous
            .iter()
            .try_fold(self.commits, |sum, &n| sum.checked_add(n))?;
        let root = writes.checked_add(current)?;
        let checkpoint = root.checked_add(1)?;
        let barriers = self.commits.checked_mul(2)?;
        match (self.writes, self.flushes.checked_sub(barriers)?) {
            (n, 0) if n == root => Some(FlushKind::Root),
            (n, 1) if n == checkpoint => Some(FlushKind::Checkpoint),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Staging,
    AwaitCheckpoint,
    AwaitFinalFlush,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Stage(u64),
    Checkpoint,
    Flush(FlushKind),
}

struct Blocks<B>(B);

impl<B: AsRef<[u64]> + AsMut<[u64]>> Blocks<B> {
    // The constructor bounds the geometry to the bitmap, and every insertion
    // uses a validated LBA within that geometry.
    fn contains(&self, lba: u64) -> bool {
        let bit = lba as usize;
        self.0.as_ref()[bit / 64] & (1 << (bit % 64)) != 0
    }

    fn insert(&mut self, lba: u64) {
        let bit = lba as usize;
        self.0.as_mut()[bit / 64] |= 1 << (bit % 64);
    }

    fn remove(&mut self, lba: u64) {
        let bit = lba as usize;
        self.0.as_mut()[bit / 64] &= !(1 << (bit % 64));
    }

    fn clear(&mut self) {
        self.0.as_mut().fill(0);
    }

    fn is_empty(&self) -> bool {
        self.0.as_ref().iter().all(|&word| word == 0)
    }

    fn load_inventory(
        &mut self,
        geometry: Geometry,
        checkpoint: Checkpoint,
        peer: Checkpoint,
        claims: &[Extent],
    ) -> Result<(), Error> {
        self.clear();
        let mut end = 2;
        for extent in claims {
            if extent.start < end
                || extent.start >= extent.end
                || extent.end > geometry.block_count()
            {
                return Err(Error::Inventory);
            }
            for lba in extent.start..extent.end {
                self.insert(lba);
            }
            end = extent.end;
        }
        if !self.contains(checkpoint.root_lba) || !self.contains(peer.root_lba) {
            return Err(Error::Inventory);
        }
        // inventory::scan reserves the peer root as a distinct single sector;
        // it rejects aliasing it with any actual ownership in this tree.
        self.remove(peer.root_lba);
        Ok(())
    }
}

/// Inline publication guard with an allocation-free fixed bitmap capacity.
pub type Guard<const WORDS: usize> = GuardCore<[u64; WORDS]>;

/// Publication guard with exactly sized fallibly allocated bitmap backing.
#[cfg(feature = "alloc")]
pub type HeapGuard = GuardCore<Vec<u64>>;

/// Initialization errors specific to the opt-in heap-backed guard.
#[cfg(feature = "alloc")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeapError {
    Guard(Error),
    Allocation,
}

/// The owner must fail-stop and retain its transport quarantine after an
/// ambiguous acknowledgement or a guard error. A new guard requires a fresh
/// recovery and both complete inventories. Public construction is available
/// only through the inline and opt-in owned backing types.
#[doc(hidden)]
pub struct GuardCore<B> {
    geometry: Geometry,
    snapshot: Snapshot,
    current: Blocks<B>,
    previous: Blocks<B>,
    staged: Blocks<B>,
    pending: Blocks<B>,
    pending_checkpoint: Option<Checkpoint>,
    phase: Phase,
    in_flight: Option<Action>,
    poisoned: bool,
    counts: Counts,
}

impl<const WORDS: usize> Guard<WORDS> {
    pub fn new(
        geometry: Geometry,
        snapshot: Snapshot,
        current: &[Extent],
        previous: &[Extent],
    ) -> Result<Self, Error> {
        let capacity = WORDS.checked_mul(64).ok_or(Error::Geometry)?;
        validate_snapshot(geometry, snapshot, capacity as u64)?;
        Self::with_storage(geometry, snapshot, current, previous, [[0; WORDS]; 4])
    }
}

#[cfg(feature = "alloc")]
impl HeapGuard {
    /// Allocate four backing banks up front within the caller's block cap.
    /// All subsequent validation, staging and acknowledgements reuse them.
    pub fn new_heap(
        geometry: Geometry,
        snapshot: Snapshot,
        current: &[Extent],
        previous: &[Extent],
        max_blocks: u64,
    ) -> Result<Self, HeapError> {
        validate_snapshot(geometry, snapshot, max_blocks).map_err(HeapError::Guard)?;
        let blocks = usize::try_from(geometry.block_count())
            .map_err(|_| HeapError::Guard(Error::Geometry))?;
        let words = blocks.div_ceil(64);
        let allocate = || -> Result<Vec<u64>, HeapError> {
            let mut bank = Vec::new();
            bank.try_reserve_exact(words)
                .map_err(|_| HeapError::Allocation)?;
            bank.resize(words, 0);
            Ok(bank)
        };
        Self::with_storage(
            geometry,
            snapshot,
            current,
            previous,
            [allocate()?, allocate()?, allocate()?, allocate()?],
        )
        .map_err(HeapError::Guard)
    }
}

fn validate_snapshot(geometry: Geometry, snapshot: Snapshot, capacity: u64) -> Result<(), Error> {
    if geometry.block_count() > capacity || geometry.block_count() <= 2 {
        return Err(Error::Geometry);
    }
    let a = snapshot.current;
    let b = snapshot.previous;
    if snapshot.slot > 1
        || a.volume == [0; 16]
        || a.volume != b.volume
        || a.generation <= b.generation
        || a.root_lba == b.root_lba
        || !(2..geometry.block_count()).contains(&a.root_lba)
        || !(2..geometry.block_count()).contains(&b.root_lba)
    {
        return Err(Error::Snapshot);
    }
    Ok(())
}

impl<B: AsRef<[u64]> + AsMut<[u64]>> GuardCore<B> {
    fn with_storage(
        geometry: Geometry,
        snapshot: Snapshot,
        current_claims: &[Extent],
        previous_claims: &[Extent],
        storage: [B; 4],
    ) -> Result<Self, Error> {
        let [mut current, mut previous, staged, pending] = storage.map(Blocks);
        current.load_inventory(
            geometry,
            snapshot.current,
            snapshot.previous,
            current_claims,
        )?;
        previous.load_inventory(
            geometry,
            snapshot.previous,
            snapshot.current,
            previous_claims,
        )?;
        Ok(Self {
            geometry,
            snapshot,
            current,
            previous,
            staged,
            pending,
            pending_checkpoint: None,
            phase: Phase::Staging,
            in_flight: None,
            poisoned: false,
            counts: Counts::default(),
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn poison(&mut self) {
        self.poisoned = true;
    }

    pub fn finish(&self) -> Result<Counts, Error> {
        self.check()?;
        if self.phase != Phase::Staging || !self.staged.is_empty() || self.in_flight.is_some() {
            return Err(Error::Order);
        }
        Ok(self.counts)
    }

    /// Observe the current stage checks without reserving a request, changing
    /// the maps, or poisoning the owner. Success describes one block at this
    /// instant only. The caller still checks the proposed sequence and contents
    /// and must use `begin_stage` for every actual operation.
    pub fn check_stage(&self, lba: u64) -> Result<(), Error> {
        self.check()?;
        if self.phase != Phase::Staging || self.in_flight.is_some() {
            return Err(Error::Order);
        }
        if !(2..self.geometry.block_count()).contains(&lba) {
            return Err(Error::Geometry);
        }
        if self.current.contains(lba) || self.previous.contains(lba) {
            return Err(Error::Protected);
        }
        if self.staged.contains(lba) {
            return Err(Error::Duplicate);
        }
        if self.counts.writes == u64::MAX {
            return Err(Error::Overflow);
        }
        Ok(())
    }

    pub fn begin_stage(&mut self, lba: u64) -> Result<(), Error> {
        if let Err(error) = self.check_stage(lba) {
            return self.fail(error);
        }
        self.reserve_write(Action::Stage(lba))
    }

    /// Read-only prospective validation may take place after the first flush
    /// and before beginning the checkpoint write. Invalid candidates poison.
    pub fn checkpoint_candidate(&mut self, slot: u64, sector: &[u8]) -> Result<Checkpoint, Error> {
        self.check()?;
        if self.phase != Phase::AwaitCheckpoint || self.in_flight.is_some() {
            return self.fail(Error::Order);
        }
        let Ok(candidate) = Checkpoint::decode(self.geometry, sector) else {
            return self.fail(Error::Snapshot);
        };
        if slot != u64::from(1 - self.snapshot.slot)
            || candidate.volume != self.snapshot.current.volume
            || self.snapshot.current.generation.get().checked_add(1)
                != Some(candidate.generation.get())
            || !self.staged.contains(candidate.root_lba)
        {
            return self.fail(Error::Snapshot);
        }
        Ok(candidate)
    }

    /// The candidate inventory must be validated by the caller after the root
    /// FLUSH, reserving the current root as its peer. All newly owned blocks
    /// must equal the acknowledged staged set: no old-only resurrection and
    /// no unreachable or unstaged new blocks.
    pub fn begin_checkpoint(
        &mut self,
        slot: u64,
        sector: &[u8],
        claims: &[Extent],
    ) -> Result<(), Error> {
        let checkpoint = self.checkpoint_candidate(slot, sector)?;
        if let Err(error) =
            self.pending
                .load_inventory(self.geometry, checkpoint, self.snapshot.current, claims)
        {
            return self.fail(error);
        }
        if self
            .pending
            .0
            .as_ref()
            .iter()
            .zip(
                self.current
                    .0
                    .as_ref()
                    .iter()
                    .zip(self.staged.0.as_ref().iter()),
            )
            .any(|(&next, (&current, &staged))| next & !current != staged)
        {
            return self.fail(Error::Reachability);
        }
        self.reserve_write(Action::Checkpoint)?;
        self.pending_checkpoint = Some(checkpoint);
        Ok(())
    }

    /// Only call for an exact, successful transport write.
    pub fn ack_write(&mut self, lba: u64) -> Result<(), Error> {
        self.check()?;
        match self.in_flight {
            Some(Action::Stage(expected)) if expected == lba => self.staged.insert(lba),
            Some(Action::Checkpoint) if lba == u64::from(1 - self.snapshot.slot) => {
                self.phase = Phase::AwaitFinalFlush;
            }
            _ => return self.fail(Error::Order),
        }
        self.counts.writes += 1;
        self.in_flight = None;
        Ok(())
    }

    pub fn begin_flush(&mut self) -> Result<FlushKind, Error> {
        self.check()?;
        if self.in_flight.is_some() {
            return self.fail(Error::Order);
        }
        let kind = match self.phase {
            Phase::Staging if !self.staged.is_empty() => FlushKind::Root,
            Phase::AwaitFinalFlush if self.pending_checkpoint.is_some() => FlushKind::Checkpoint,
            _ => return self.fail(Error::Order),
        };
        if self.counts.flushes == u64::MAX
            || kind == FlushKind::Checkpoint && self.counts.commits == u64::MAX
        {
            return self.fail(Error::Overflow);
        }
        self.in_flight = Some(Action::Flush(kind));
        Ok(kind)
    }

    /// Only call after the actual successful root publication barrier.
    pub fn ack_root_flush(&mut self) -> Result<(), Error> {
        self.check()?;
        if self.in_flight != Some(Action::Flush(FlushKind::Root)) {
            return self.fail(Error::Order);
        }
        self.counts.flushes += 1;
        self.in_flight = None;
        self.phase = Phase::AwaitCheckpoint;
        Ok(())
    }

    /// Only call after the actual successful final barrier and an exact
    /// transport recovery read of both checkpoints and their root sectors.
    pub fn ack_final_flush(&mut self, observed: Snapshot) -> Result<(), Error> {
        self.check()?;
        if self.in_flight != Some(Action::Flush(FlushKind::Checkpoint)) {
            return self.fail(Error::Order);
        }
        let Some(pending) = self.pending_checkpoint else {
            return self.fail(Error::Order);
        };
        if observed
            != (Snapshot {
                slot: 1 - self.snapshot.slot,
                current: pending,
                previous: self.snapshot.current,
            })
        {
            return self.fail(Error::Snapshot);
        }
        // The former previous bank is reusable only after the exact final
        // recovery observation. Rotate the ownership banks without cloning or
        // allocating, and clear the discarded tree and acknowledged stages.
        core::mem::swap(&mut self.previous, &mut self.current);
        core::mem::swap(&mut self.current, &mut self.pending);
        self.staged.clear();
        self.pending.clear();
        self.pending_checkpoint = None;
        self.snapshot = observed;
        self.counts.flushes += 1;
        self.counts.commits += 1;
        self.in_flight = None;
        self.phase = Phase::Staging;
        Ok(())
    }

    fn reserve_write(&mut self, action: Action) -> Result<(), Error> {
        if self.counts.writes == u64::MAX {
            return self.fail(Error::Overflow);
        }
        self.in_flight = Some(action);
        Ok(())
    }

    fn check(&self) -> Result<(), Error> {
        if self.poisoned {
            return Err(Error::Poisoned);
        }
        Ok(())
    }

    fn fail<T>(&mut self, error: Error) -> Result<T, Error> {
        self.poison();
        Err(error)
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "alloc"))]
mod heap_tests;
