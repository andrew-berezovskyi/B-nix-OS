//! Heap-backed owner for the verified pair. The allocation-free host
//! validator remains usable without the RootFS alloc feature.

use super::{contract, patch::Verified};
use bnix_rootfs::publication_guard::{HeapError, HeapGuard};

impl Verified<'_> {
    pub(crate) fn heap_guard(&self) -> Result<HeapGuard, HeapError> {
        let partition = contract::geometry();
        HeapGuard::new_heap(
            partition,
            self.state,
            self.current,
            self.previous,
            partition.block_count(),
        )
    }
}
