//! BSP-owned service rows, indexed alongside the execution slots. These
//! require exclusive access and grant no authority over a task or its root.

pub(super) struct ServiceSlots<K, T, const N: usize>([Option<(K, T)>; N]);

#[cfg(any(not(feature = "vm-test"), test))]
/// Borrow just the physical row's stored key. Unlike a copied dispatch ID,
/// this witness excludes retirement and reuse until the reducer consumes it.
/// No reference to the descriptor payload or the service table is exposed.
pub(super) struct SelectedOwner<'row, K> {
    index: usize,
    id: &'row K,
    _local: core::marker::PhantomData<*const ()>,
}

#[cfg(any(not(feature = "vm-test"), test))]
impl<K: Eq> SelectedOwner<'_, K> {
    pub(super) fn index(&self) -> usize {
        self.index
    }

    pub(super) fn confirms(&self, index: usize, id: K) -> bool {
        self.index == index && self.id == &id
    }
}

impl<K: Copy + Eq, T, const N: usize> ServiceSlots<K, T, N> {
    pub(super) const fn new() -> Self {
        Self([const { None }; N])
    }

    pub(super) fn attach(&mut self, index: usize, id: K, files: T) -> bool {
        if !matches!(self.0.get(index), Some(None)) || self.index_of(id).is_some() {
            return false;
        }
        self.0[index] = Some((id, files));
        true
    }

    /// Locate a service owner without borrowing any executing task.
    /// The selected live record must still authenticate the same ID.
    pub(super) fn index_of(&self, id: K) -> Option<usize> {
        self.0
            .iter()
            .position(|row| matches!(row, Some((owner, _)) if *owner == id))
    }

    #[cfg(any(not(feature = "vm-test"), test))]
    pub(super) fn select(&self, id: K) -> Option<SelectedOwner<'_, K>> {
        let index = self.index_of(id)?;
        let (owner, _) = self.0[index].as_ref()?;
        Some(SelectedOwner {
            index,
            id: owner,
            _local: core::marker::PhantomData,
        })
    }

    pub(super) fn owns(&self, index: usize, id: K) -> bool {
        matches!(self.0.get(index), Some(Some((owner, _))) if *owner == id)
    }

    pub(super) fn get(&mut self, index: usize, id: K) -> Option<&mut T> {
        let (owner, value) = self.0.get_mut(index)?.as_mut()?;
        (*owner == id).then_some(value)
    }

    pub(super) fn retire(&mut self, index: usize, id: K) -> bool {
        if !self.owns(index, id) {
            return false;
        }
        self.0[index] = None;
        true
    }

    pub(super) fn matches<R>(&self, live: &[Option<R>; N], identity: impl Fn(&R) -> K) -> bool {
        live.iter().zip(&self.0).all(|(entry, row)| {
            entry.as_ref().map(&identity) == row.as_ref().map(|(owner, _)| *owner)
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }
}

#[cfg(test)]
mod tests;
