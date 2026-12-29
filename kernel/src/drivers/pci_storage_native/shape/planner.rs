//! Private checked loans for the ordinary fixed-range owner. The durable
//! publication guard and the driver's three scan sectors stay with the owner.

use super::{Demand, alloc::vec::Vec};
use bnix_rootfs::{file_write::PlannerScratch, inventory, space::Extent};
use core::{mem, num::NonZeroUsize};

/// Size the reusable scan and loan arrays from trusted profile bounds before
/// either retained tree is read. Each claim bank must also fit the independently
/// scanned prospective tree. The lookup belongs to the mount and cannot grow.
pub(crate) fn publication_demand(
    states: [Demand; 3],
    lookup: usize,
) -> Result<Demand, &'static str> {
    let mut limits = states[0];
    for state in states {
        if state.nodes == 0 || state.jobs == 0 || state.claims == 0 || state.nodes > lookup {
            return Err("native-planner-capacity");
        }
        limits.nodes = limits.nodes.max(state.nodes);
        limits.jobs = limits.jobs.max(state.jobs);
        limits.claims = limits.claims.max(state.claims);
    }
    Ok(limits)
}

pub(crate) struct Banks<'a> {
    pub(crate) nodes: &'a mut Vec<inventory::Node>,
    pub(crate) jobs: &'a mut Vec<inventory::DirectoryJob>,
    pub(crate) current: &'a mut Vec<Extent>,
    pub(crate) previous: &'a mut Vec<Extent>,
}

impl Banks<'_> {
    // The authority is private and holds all four allocations throughout
    // the loan, either here or in Arrays. These tokens are compared only;
    // they are never logged, dereferenced or used to reconstruct a pointer.
    fn origins(&self, limits: Demand) -> Option<[NonZeroUsize; 4]> {
        if limits.nodes == 0
            || limits.jobs == 0
            || limits.claims == 0
            || self.nodes.len() != limits.nodes
            || self.jobs.len() != limits.jobs
            || self.current.len() != limits.claims
            || self.previous.len() != limits.claims
        {
            return None;
        }
        Some([
            NonZeroUsize::new(self.nodes.as_ptr() as usize)?,
            NonZeroUsize::new(self.jobs.as_ptr() as usize)?,
            NonZeroUsize::new(self.current.as_ptr() as usize)?,
            NonZeroUsize::new(self.previous.as_ptr() as usize)?,
        ])
    }
}

/// Bind once at admission to the trusted profile limits and ordered banks.
/// Equal-size current and retained claim buffers have different roles.
pub(crate) struct Enrollment {
    limits: Demand,
    origins: [NonZeroUsize; 4],
}

impl Enrollment {
    pub(crate) fn bind(limits: Demand, banks: Banks<'_>) -> Option<Self> {
        Some(Self {
            limits,
            origins: banks.origins(limits)?,
        })
    }

    pub(crate) fn take(&self, banks: Banks<'_>) -> Option<Arrays> {
        if banks.origins(self.limits)? != self.origins {
            return None;
        }
        Some(Arrays {
            nodes: mem::take(banks.nodes),
            jobs: mem::take(banks.jobs),
            current: mem::take(banks.current),
            previous: mem::take(banks.previous),
        })
    }

    pub(crate) fn restore(&self, banks: Banks<'_>, mut arrays: Arrays) -> bool {
        if banks.nodes.capacity() != 0
            || banks.jobs.capacity() != 0
            || banks.current.capacity() != 0
            || banks.previous.capacity() != 0
            || arrays.banks().origins(self.limits) != Some(self.origins)
        {
            return false;
        }
        *banks.nodes = arrays.nodes;
        *banks.jobs = arrays.jobs;
        *banks.current = arrays.current;
        *banks.previous = arrays.previous;
        true
    }
}

pub(crate) struct Arrays {
    nodes: Vec<inventory::Node>,
    jobs: Vec<inventory::DirectoryJob>,
    current: Vec<Extent>,
    previous: Vec<Extent>,
}

impl Arrays {
    fn banks(&mut self) -> Banks<'_> {
        Banks {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current: &mut self.current,
            previous: &mut self.previous,
        }
    }

    pub(crate) fn scratch(&mut self) -> PlannerScratch<'_> {
        PlannerScratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current,
            previous_claims: &mut self.previous,
        }
    }

    pub(crate) fn identity(&self) -> [(usize, usize, usize); 4] {
        fn allocation<T>(buffer: &Vec<T>) -> (usize, usize, usize) {
            (buffer.as_ptr() as usize, buffer.len(), buffer.capacity())
        }
        [
            allocation(&self.nodes),
            allocation(&self.jobs),
            allocation(&self.current),
            allocation(&self.previous),
        ]
    }
}

#[cfg(test)]
#[path = "planner/tests.rs"]
mod tests;
