//! Independent bounded write-admission guard for a single exclusive volume owner.
//!
//! The caller supplies complete, validated inventory scans from the same
//! exclusive transport. A guard checks reachability and command ordering but
//! cannot itself attest that an acknowledged transport operation is durable.

use bnix_gpt::Geometry;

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

#[derive(Clone, Copy)]
struct Blocks<const WORDS: usize>([u64; WORDS]);

impl<const WORDS: usize> Blocks<WORDS> {
    fn empty() -> Self {
        Self([0; WORDS])
    }

    // The constructor bounds the geometry to the bitmap, and every insertion
    // uses a validated LBA within that geometry.
    fn contains(&self, lba: u64) -> bool {
        let bit = lba as usize;
        self.0[bit / 64] & (1 << (bit % 64)) != 0
    }

    fn insert(&mut self, lba: u64) {
        let bit = lba as usize;
        self.0[bit / 64] |= 1 << (bit % 64);
    }

    fn remove(&mut self, lba: u64) {
        let bit = lba as usize;
        self.0[bit / 64] &= !(1 << (bit % 64));
    }

    fn is_empty(&self) -> bool {
        self.0.iter().all(|&word| word == 0)
    }

    fn inventory(
        geometry: Geometry,
        checkpoint: Checkpoint,
        peer: Checkpoint,
        claims: &[Extent],
    ) -> Result<Self, Error> {
        let mut blocks = Self::empty();
        let mut end = 2;
        for extent in claims {
            if extent.start < end
                || extent.start >= extent.end
                || extent.end > geometry.block_count()
            {
                return Err(Error::Inventory);
            }
            for lba in extent.start..extent.end {
                blocks.insert(lba);
            }
            end = extent.end;
        }
        if !blocks.contains(checkpoint.root_lba) || !blocks.contains(peer.root_lba) {
            return Err(Error::Inventory);
        }
        // inventory::scan reserves the peer root as a distinct single sector;
        // it rejects aliasing it with any actual ownership in this tree.
        blocks.remove(peer.root_lba);
        Ok(blocks)
    }
}

struct Pending<const WORDS: usize> {
    checkpoint: Checkpoint,
    owned: Blocks<WORDS>,
}

/// The owner must fail-stop and retain its transport quarantine after an
/// ambiguous acknowledgement or a guard error. A new guard requires a fresh
/// recovery and both complete inventories.
pub struct Guard<const WORDS: usize> {
    geometry: Geometry,
    snapshot: Snapshot,
    current: Blocks<WORDS>,
    previous: Blocks<WORDS>,
    staged: Blocks<WORDS>,
    pending: Option<Pending<WORDS>>,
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
        if geometry.block_count() > capacity as u64 || geometry.block_count() <= 2 {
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
        Ok(Self {
            geometry,
            snapshot,
            current: Blocks::inventory(geometry, a, b, current)?,
            previous: Blocks::inventory(geometry, b, a, previous)?,
            staged: Blocks::empty(),
            pending: None,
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

    pub fn begin_stage(&mut self, lba: u64) -> Result<(), Error> {
        self.check()?;
        if self.phase != Phase::Staging || self.in_flight.is_some() {
            return self.fail(Error::Order);
        }
        if !(2..self.geometry.block_count()).contains(&lba) {
            return self.fail(Error::Geometry);
        }
        if self.current.contains(lba) || self.previous.contains(lba) {
            return self.fail(Error::Protected);
        }
        if self.staged.contains(lba) {
            return self.fail(Error::Duplicate);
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
        let owned =
            match Blocks::inventory(self.geometry, checkpoint, self.snapshot.current, claims) {
                Ok(owned) => owned,
                Err(error) => return self.fail(error),
            };
        if owned
            .0
            .iter()
            .zip(self.current.0.iter().zip(self.staged.0.iter()))
            .any(|(&next, (&current, &staged))| next & !current != staged)
        {
            return self.fail(Error::Reachability);
        }
        self.reserve_write(Action::Checkpoint)?;
        self.pending = Some(Pending { checkpoint, owned });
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
            Phase::AwaitFinalFlush if self.pending.is_some() => FlushKind::Checkpoint,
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
        let Some(pending) = self.pending.take() else {
            return self.fail(Error::Order);
        };
        if observed
            != (Snapshot {
                slot: 1 - self.snapshot.slot,
                current: pending.checkpoint,
                previous: self.snapshot.current,
            })
        {
            return self.fail(Error::Snapshot);
        }
        self.previous = self.current;
        self.current = pending.owned;
        self.staged = Blocks::empty();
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
