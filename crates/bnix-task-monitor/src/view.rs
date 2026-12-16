//! Fixed-capacity view state for validated Task Monitor snapshots.

use core::num::{NonZeroU32, NonZeroU64};

use crate::{Process, Snapshot};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    pub pid: NonZeroU32,
    pub generation: NonZeroU64,
}

impl From<Process> for Identity {
    fn from(process: Process) -> Self {
        Self {
            pid: process.pid,
            generation: process.generation,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    pub process: Process,
    pub cpu_basis_points: Option<u128>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sort {
    Pid,
    CpuUsage,
    ResidentBytes,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewCapacity;

pub struct View<const CAPACITY: usize> {
    rows: [Option<Row>; CAPACITY],
    count: usize,
    selected: Option<Identity>,
}

impl<const CAPACITY: usize> Default for View<CAPACITY> {
    fn default() -> Self {
        Self {
            rows: [None; CAPACITY],
            count: 0,
            selected: None,
        }
    }
}

impl<const CAPACITY: usize> View<CAPACITY> {
    /// Replace rows from one validated snapshot. Oversized snapshots leave
    /// the current rows, ordering and selection intact.
    pub fn refresh(
        &mut self,
        current: &Snapshot<'_>,
        previous: Option<&Snapshot<'_>>,
        sort: Sort,
    ) -> Result<(), ViewCapacity> {
        let processes = current.processes();
        let count = processes.len();
        if count > CAPACITY {
            return Err(ViewCapacity);
        }
        for (slot, process) in self.rows.iter_mut().zip(processes) {
            let cpu_basis_points =
                previous.and_then(|earlier| current.cpu_basis_points_since(earlier, process.pid));
            *slot = Some(Row {
                process,
                cpu_basis_points,
            });
        }
        self.rows[count..self.count.max(count)].fill(None);
        self.count = count;
        self.sort(sort);
        if let Some(identity) = self.selected
            && !self.contains(identity)
        {
            self.selected = None;
        }
        Ok(())
    }

    /// Sort available metric values descending, with unavailable values
    /// last. Equal values always use ascending PID as a tie break.
    pub fn sort(&mut self, sort: Sort) {
        self.rows[..self.count].sort_unstable_by(|lhs, rhs| {
            let lhs = lhs.expect("populated view row");
            let rhs = rhs.expect("populated view row");
            let metric = match sort {
                Sort::Pid => core::cmp::Ordering::Equal,
                Sort::CpuUsage => rhs.cpu_basis_points.cmp(&lhs.cpu_basis_points),
                Sort::ResidentBytes => rhs.process.resident_bytes.cmp(&lhs.process.resident_bytes),
            };
            metric.then_with(|| lhs.process.pid.cmp(&rhs.process.pid))
        });
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = Row> + '_ {
        self.rows[..self.count]
            .iter()
            .map(|row| row.expect("populated view row"))
    }

    pub const fn selected(&self) -> Option<Identity> {
        self.selected
    }

    /// Select only a displayed identity. An invalid selection request
    /// does not clear an existing selection.
    pub fn select(&mut self, identity: Identity) -> bool {
        if !self.contains(identity) {
            return false;
        }
        self.selected = Some(identity);
        true
    }

    fn contains(&self, identity: Identity) -> bool {
        self.rows()
            .any(|row| Identity::from(row.process) == identity)
    }
}

#[cfg(test)]
mod tests;
