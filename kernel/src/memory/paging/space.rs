//! BSP-owned process roots and checked access to their user mappings.

use core::marker::PhantomData;
use core::ops::Range;
use core::ptr::{with_exposed_provenance, with_exposed_provenance_mut};

use super::{
    ADDRESS, ENTRIES, Error, FRAME_BYTES, FrameAllocator, PRESENT, Permissions, RO, RW, Tables,
    USER, WRITABLE,
};
use crate::{
    arch::{mp, paging},
    memory::frame_access::{AccountedFrames, FrameAccess},
};

#[cfg(not(feature = "vm-test"))]
mod activity;
#[cfg(not(feature = "vm-test"))]
use activity::RootActivity;
#[cfg(not(feature = "vm-test"))]
pub(crate) type ActiveRoot = activity::ActiveBinding<RootIdentity, mp::NativeCpuSlot>;
#[cfg(not(feature = "vm-test"))]
mod identity;
#[cfg(not(feature = "vm-test"))]
pub(crate) use identity::RootIdentity;
#[cfg(not(feature = "vm-test"))]
use identity::RootLifetime;

pub(super) const USER_END: u64 = 0x0000_8000_0000_0000;
const USER_SLOTS: usize = ENTRIES / 2;

/// Owns the root frame and every present lower-half table and data frame.
/// The caller must consume it using the BSP's frame allocator, either by
/// `destroy` or by transferring its final root frame to the retirement lease.
#[must_use]
pub(crate) struct AddressSpace<'kernel> {
    kernel: &'kernel Tables,
    tables: Tables,
    owned_frames: usize,
    #[cfg(not(feature = "vm-test"))]
    activity: RootActivity<RootIdentity, mp::NativeCpuSlot>,
    #[cfg(not(feature = "vm-test"))]
    root_lifetime: RootLifetime,
    bsp_only: PhantomData<*mut ()>,
}

/// The inactive local root has no remaining user mappings. Its last physical
/// frame is still allocated and cannot be reused until this lease releases it.
/// The registry may withdraw its closed reservation before the final free.
#[cfg(not(feature = "vm-test"))]
#[must_use]
pub(crate) struct RetainedRoot<'kernel> {
    kernel: &'kernel Tables,
    identity: RootIdentity,
    physical: u64,
    reclaimed_frames: usize,
    bsp_only: PhantomData<*mut ()>,
}

#[cfg(not(feature = "vm-test"))]
impl RetainedRoot<'_> {
    pub(crate) fn identity(&self) -> RootIdentity {
        self.identity
    }

    pub(crate) fn accounted_frames(&self) -> usize {
        self.reclaimed_frames
            .checked_add(1)
            .expect("retained root frame charge")
    }

    /// The caller has withdrawn the exact registry reservation. Only this
    /// consuming frame lease may return the root to physical allocation.
    pub(crate) fn release(self, frames: &mut impl FrameAccess) -> usize {
        AddressSpace::require_kernel(self.kernel).expect("release inactive retained root");
        let mut remaining = 1;
        AccountedFrames::new(frames, &mut remaining)
            .free(self.physical)
            .expect("owned retained process root");
        assert_eq!(remaining, 0, "retained root frame returned");
        self.accounted_frames()
    }
}

impl<'kernel> AddressSpace<'kernel> {
    pub(crate) fn new(
        kernel: &'kernel Tables,
        frames: &mut impl FrameAccess,
    ) -> Result<Self, Error> {
        Self::require_kernel(kernel)?;
        let mut owned_frames = 0;
        let mut frames = AccountedFrames::new(frames, &mut owned_frames);
        let root = kernel.new_table(&mut frames)?;
        for slot in USER_SLOTS..ENTRIES {
            let entry = kernel.read(kernel.root, slot);
            if entry & USER != 0 {
                frames
                    .free(root)
                    .expect("unpublished process root is owned");
                assert_eq!(owned_frames, 0);
                return Err(Error::InvalidHierarchy);
            }
            kernel.write(root, slot, entry);
        }
        #[cfg(not(feature = "vm-test"))]
        let root_lifetime = match RootLifetime::issue() {
            Some(lifetime) => lifetime,
            None => {
                frames
                    .free(root)
                    .expect("unpublished process root is owned");
                assert_eq!(owned_frames, 0);
                return Err(Error::Control("process root lifetime exhausted"));
            }
        };
        assert_eq!(owned_frames, 1);
        Ok(Self {
            kernel,
            tables: Tables {
                root,
                hhdm: kernel.hhdm,
                physical_limit: kernel.physical_limit,
                #[cfg(any(feature = "vm-test", feature = "storage-service"))]
                mmio_policy: None,
            },
            owned_frames,
            #[cfg(not(feature = "vm-test"))]
            activity: RootActivity::new(root_lifetime.for_root(root)),
            #[cfg(not(feature = "vm-test"))]
            root_lifetime,
            bsp_only: PhantomData,
        })
    }

    fn require_kernel(kernel: &Tables) -> Result<(), Error> {
        // APs also use the shared kernel root with local IRQs masked. Only
        // the verified BSP owns frame allocation and direct-map mutation.
        if mp::native_bsp_slot().is_none()
            || paging::root() != kernel.root
            || !paging::interrupts_disabled()
        {
            return Err(Error::Control(
                "changing process mappings requires the verified BSP, kernel root and disabled interrupts",
            ));
        }
        // This covers construction, each edit and both reclamation stages
        // before the first page-table or frame ownership change.
        #[cfg(not(feature = "vm-test"))]
        if !paging::local_root_flush_enabled() {
            return Err(Error::Control(
                "mapping edits require local CR3 flush policy",
            ));
        }
        Ok(())
    }

    pub(crate) fn require_inactive(&self) -> Result<(), Error> {
        Self::require_kernel(self.kernel)?;
        #[cfg(not(feature = "vm-test"))]
        if !self.activity.inactive(self.identity()) {
            return Err(Error::Control(
                "changing process mappings requires an inactive root",
            ));
        }
        Ok(())
    }

    // The BSP owns &mut AddressSpace. Live native records also require the
    // scheduler's direct-map exclusion. Keep this per-root claim disjoint from
    // the mutable tables and frame count throughout the operation.
    #[cfg(not(feature = "vm-test"))]
    fn reserve_edit(
        activity: &RootActivity<RootIdentity, mp::NativeCpuSlot>,
        identity: RootIdentity,
    ) -> Result<impl Drop + '_, Error> {
        activity.begin_edit(identity).ok_or(Error::Control(
            "changing process mappings requires an inactive root",
        ))
    }

    /// Native execution has its own preflight and restoration boundary.
    /// Mapping, allocation and retirement remain subject to require_kernel.
    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn require_dispatch_idle(&self, owner: mp::NativeCpuSlot) -> Result<(), Error> {
        self.require_dispatch_cpu(owner)?;
        if !self.activity.inactive(self.identity()) {
            return Err(Error::Control("dispatch requires an inactive process root"));
        }
        Ok(())
    }

    #[cfg(not(feature = "vm-test"))]
    fn require_dispatch_cpu(&self, owner: mp::NativeCpuSlot) -> Result<(), Error> {
        if !paging::interrupts_disabled()
            || paging::root() != self.kernel.root
            || !paging::local_root_flush_enabled()
            || crate::arch::syscall::bsp_entry(crate::arch::syscall::EntryPhase::Idle)
                .map(|(slot, _)| slot)
                != Some(owner)
        {
            return Err(Error::Control(
                "dispatch requires an idle CPU and local CR3 flush policy",
            ));
        }
        Ok(())
    }

    /// The exact ledger pin has already been issued. Refusal retains it.
    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn reserve_dispatch(&self, owner: mp::NativeCpuSlot, run: u64) -> Result<(), Error> {
        self.require_dispatch_cpu(owner)?;
        if !self.activity.reserve_dispatch(self.identity(), owner, run) {
            return Err(Error::Control("root dispatch reservation refused"));
        }
        Ok(())
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn verify_dispatch_return(
        &self,
        owner: mp::NativeCpuSlot,
        run: u64,
        failed: bool,
    ) -> Result<(), Error> {
        self.require_dispatch_cpu(owner)?;
        if !self.activity.returned(self.identity(), owner, run, failed) {
            return Err(Error::Control("missing local root return"));
        }
        Ok(())
    }

    /// Only the original CPU can consume the restored scope. The ledger has
    /// accepted the withdrawal but the physical map charge is still live.
    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn withdraw_dispatch(
        &self,
        owner: mp::NativeCpuSlot,
        run: u64,
        failed: bool,
    ) -> bool {
        self.require_dispatch_cpu(owner).is_ok()
            && self
                .activity
                .withdraw_dispatch(self.identity(), owner, run, failed)
    }

    #[cfg(not(feature = "vm-test"))]
    fn verify_activation(slot: mp::NativeCpuSlot, root: u64) {
        assert_eq!(
            mp::native_bsp_slot(),
            Some(slot),
            "root activation lost its CPU owner"
        );
        assert!(
            paging::interrupts_disabled(),
            "root activation returned with IRQs enabled"
        );
        assert!(
            paging::local_root_flush_enabled(),
            "root activation lost local CR3 flush policy"
        );
        assert_eq!(
            paging::root(),
            root,
            "root activation returned under a different CR3"
        );
    }

    fn user_indices(page: u64) -> Result<[usize; 4], Error> {
        if !(FRAME_BYTES..USER_END).contains(&page) {
            return Err(Error::InvalidAddress);
        }
        Tables::indices(page)
    }

    pub(crate) fn map(
        &mut self,
        page: u64,
        permissions: Permissions,
        frames: &mut impl FrameAccess,
    ) -> Result<(), Error> {
        Self::require_kernel(self.kernel)?;
        #[cfg(not(feature = "vm-test"))]
        let _edit = Self::reserve_edit(&self.activity, self.identity())?;
        let indices = Self::user_indices(page)?;
        let before = self.owned_frames;
        let mut frames = AccountedFrames::new(frames, &mut self.owned_frames);
        let result = self
            .tables
            .map_owned(page, indices, permissions, &mut frames, true);
        if result.is_ok() {
            let reserved = self
                .owned_frames
                .checked_sub(before)
                .expect("map owns additional frames");
            assert!((1..=4).contains(&reserved));
        } else {
            assert_eq!(
                self.owned_frames, before,
                "failed map retains its frame count"
            );
        }
        result.map(|_| ())
    }

    pub(crate) fn protect(&mut self, page: u64, permissions: Permissions) -> Result<(), Error> {
        Self::require_kernel(self.kernel)?;
        #[cfg(not(feature = "vm-test"))]
        let _edit = Self::reserve_edit(&self.activity, self.identity())?;
        let indices = Self::user_indices(page)?;
        let (table, entry) = self.user_leaf(indices, false)?;
        self.tables
            .write(table, indices[3], permissions.leaf(entry & ADDRESS)? | USER);
        paging::invalidate(page);
        Ok(())
    }

    pub(crate) fn unmap(&mut self, page: u64, frames: &mut impl FrameAccess) -> Result<(), Error> {
        Self::require_kernel(self.kernel)?;
        #[cfg(not(feature = "vm-test"))]
        let _edit = Self::reserve_edit(&self.activity, self.identity())?;
        let indices = Self::user_indices(page)?;
        let before = self.owned_frames;
        let mut frames = AccountedFrames::new(frames, &mut self.owned_frames);
        let result = self.tables.unmap_owned(page, indices, &mut frames);
        if result.is_ok() {
            let returned = before
                .checked_sub(self.owned_frames)
                .expect("unmap returns owned frames");
            assert!((1..=4).contains(&returned));
            assert!(self.owned_frames >= 1, "unmap retains the owned root");
        } else {
            assert_eq!(
                self.owned_frames, before,
                "failed unmap retains its frame count"
            );
        }
        result
    }

    fn user_leaf(&self, indices: [usize; 4], write: bool) -> Result<(u64, u64), Error> {
        let mut table = self.tables.root;
        let needed = USER | if write { WRITABLE } else { 0 };
        for (level, slot) in indices.into_iter().enumerate() {
            let entry = self.tables.read(table, slot);
            if entry & PRESENT == 0 {
                return Err(Error::NotMapped);
            }
            if entry & needed != needed {
                return Err(Error::AccessDenied);
            }
            if level == 3 {
                return Ok((table, entry));
            }
            table = self.tables.parent(entry)?;
        }
        unreachable!("a four-level walk ends at its leaf")
    }

    fn user_range(address: u64, len: usize) -> Result<Range<u64>, Error> {
        let end = address
            .checked_add(len as u64)
            .ok_or(Error::InvalidAddress)?;
        if !(FRAME_BYTES..USER_END).contains(&address) || end > USER_END {
            return Err(Error::InvalidAddress);
        }
        Ok(address..end)
    }

    fn check_range(&self, address: u64, len: usize, write: bool) -> Result<(), Error> {
        if !paging::interrupts_disabled() {
            return Err(Error::Control(
                "validating user memory requires disabled interrupts",
            ));
        }
        let range = Self::user_range(address, len)?;
        if range.is_empty() {
            return Ok(());
        }
        let first_page = range.start & !(FRAME_BYTES - 1);
        for page in (first_page..range.end).step_by(FRAME_BYTES as usize) {
            self.user_leaf(Self::user_indices(page)?, write)?;
        }
        Ok(())
    }

    /// Copy from readable user pages into a kernel buffer. On validation
    /// failure the entire destination remains untouched.
    pub(crate) fn copy_from_user(&self, address: u64, dst: &mut [u8]) -> Result<(), Error> {
        self.check_range(address, dst.len(), false)?;
        if dst.is_empty() {
            return Ok(());
        }
        // SAFETY: Every user source page is readable. The live kernel slice
        // is disjoint from the owned user frames. The BSP cannot reschedule
        // or mutate the user mappings between validation and the copy.
        unsafe {
            self.with_active(|| {
                paging::copy_user_bytes(
                    dst.as_mut_ptr(),
                    with_exposed_provenance(address as usize),
                    dst.len(),
                )
            })
        }
    }

    /// Validate a writable user range without modifying its contents.
    pub(crate) fn validate_user_write(&self, address: u64, len: usize) -> Result<(), Error> {
        self.check_range(address, len, true)
    }

    /// Copy into writable user pages. Validate the full range before writing
    /// any byte, including when the destination crosses a page boundary.
    pub(crate) fn copy_to_user(&mut self, address: u64, src: &[u8]) -> Result<(), Error> {
        self.check_range(address, src.len(), true)?;
        if src.is_empty() {
            return Ok(());
        }
        // SAFETY: The entire destination is writable user memory in this
        // root. It cannot alias the live kernel slice, and neither mappings
        // nor user code can change during the copy.
        unsafe {
            self.with_active(|| {
                paging::copy_user_bytes(
                    with_exposed_provenance_mut(address as usize),
                    src.as_ptr(),
                    src.len(),
                )
            })
        }
    }

    /// # Safety
    /// The callback must stay on its authorized CPU with interrupts disabled
    /// and return with the same root active. The borrowed kernel mappings and
    /// the process root must stay installed and unchanged for the duration of
    /// the callback. Production process activation remains on the BSP.
    pub(crate) unsafe fn with_active<T>(&self, operation: impl FnOnce() -> T) -> Result<T, Error> {
        // SAFETY: The caller provides the local copy or scoped VM contract.
        // Only dispatch_on below can select the ordinary execution path.
        unsafe {
            self.activate_local(
                #[cfg(not(feature = "vm-test"))]
                None,
                operation,
            )
        }
    }

    /// # Safety
    /// A single native run owns the continuation, CPU grant and execution
    /// pin until control returns. Its context must be removed before the
    /// callback returns. Neither this proof nor a copy can renew a grant.
    #[cfg(not(feature = "vm-test"))]
    pub(crate) unsafe fn dispatch_on<T>(
        &self,
        owner: mp::NativeCpuSlot,
        operation: impl FnOnce(ActiveRoot) -> T,
    ) -> Result<T, Error> {
        // The exact reservation replaces the inactive snapshot here.
        // Only enter_dispatch can consume it, and only on a fresh switch.
        self.require_dispatch_cpu(owner)?;
        // SAFETY: The caller owns the physical dispatch for this slice. The
        // inactive kernel-root preflight above excludes nested task entry.
        unsafe {
            self.activate_local(Some(owner), || {
                let binding = self.active_on(owner).expect("active dispatch root and CPU");
                let result = operation(binding);
                assert_eq!(self.active_on(owner), Some(binding));
                result
            })
        }
    }

    unsafe fn activate_local<T>(
        &self,
        #[cfg(not(feature = "vm-test"))] assigned: Option<mp::NativeCpuSlot>,
        operation: impl FnOnce() -> T,
    ) -> Result<T, Error> {
        let previous = paging::root();
        if !paging::interrupts_disabled()
            || (previous != self.kernel.root && previous != self.tables.root)
        {
            return Err(Error::Control(
                "process access requires its kernel root with interrupts disabled",
            ));
        }
        let switched = previous != self.tables.root;
        #[cfg(not(feature = "vm-test"))]
        let (slot, lease) = {
            // This remains the only ordinary hardware entry authority.
            // Neither a registered secondary nor a supplied slot grants it.
            // A standalone checked copy has no scheduler preflight. Check
            // before taking any lease or making its first CR3 selection.
            if !paging::local_root_flush_enabled() {
                return Err(Error::Control("activation requires local CR3 flush policy"));
            }
            let observed = mp::native_bsp_slot()
                .ok_or(Error::Control("root activation requires the verified BSP"))?;
            let (slot, lease) = match assigned {
                Some(owner) => (
                    owner,
                    self.activity
                        .enter_dispatch(self.identity(), owner, observed, switched),
                ),
                None => (
                    observed,
                    self.activity.enter(self.identity(), observed, switched),
                ),
            };
            (
                slot,
                lease.ok_or(Error::Control("root activation scope is inconsistent"))?,
            )
        };
        if switched {
            // SAFETY: Creation copied the live supervisor entries. The shared
            // kernel borrow keeps those branches in place while this root lives.
            unsafe { paging::switch_root(self.tables.root) };
        }
        #[cfg(not(feature = "vm-test"))]
        Self::verify_activation(slot, self.tables.root);
        let result = operation();
        #[cfg(not(feature = "vm-test"))]
        Self::verify_activation(slot, self.tables.root);
        if switched {
            // SAFETY: The same kernel mappings and live BSP stack are present
            // in the saved kernel root, whose lifetime is still borrowed.
            unsafe { paging::switch_root(previous) };
        }
        #[cfg(not(feature = "vm-test"))]
        {
            Self::verify_activation(slot, previous);
            lease.finish(self.identity(), slot);
        }
        Ok(result)
    }

    pub(crate) fn destroy(self, frames: &mut impl FrameAccess) {
        let mut remaining = self.reclaim_lower_frames(frames);
        AccountedFrames::new(frames, &mut remaining)
            .free(self.tables.root)
            .expect("owned process root");
        assert_eq!(
            remaining, 0,
            "destroy returns the complete context frame count"
        );
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn destroy_retaining_root(
        self,
        frames: &mut impl FrameAccess,
    ) -> RetainedRoot<'kernel> {
        let remaining = self.reclaim_lower_frames(frames);
        RetainedRoot {
            kernel: self.kernel,
            identity: self.identity(),
            physical: self.tables.root,
            reclaimed_frames: self
                .owned_frames
                .checked_sub(remaining)
                .expect("counted lower frame reclamation"),
            bsp_only: PhantomData,
        }
    }

    fn reclaim_lower_frames(&self, frames: &mut impl FrameAccess) -> usize {
        self.require_inactive()
            .expect("destroy inactive process root");
        #[cfg(not(feature = "vm-test"))]
        assert!(
            self.activity.retire(self.identity()),
            "retire exact inactive root lifetime"
        );
        let mut remaining = self.owned_frames;
        let mut frames = AccountedFrames::new(frames, &mut remaining);
        for slot in 0..USER_SLOTS {
            let entry = self.tables.read(self.tables.root, slot);
            if entry & PRESENT != 0 {
                self.tables.write(self.tables.root, slot, 0);
                self.reclaim(
                    self.tables.parent(entry).expect("owned lower table"),
                    2,
                    &mut frames,
                );
            }
        }
        assert_eq!(remaining, 1, "lower reclaim retains only the root frame");
        remaining
    }

    fn reclaim(&self, table: u64, level: usize, frames: &mut impl FrameAccess) {
        for slot in 0..ENTRIES {
            let entry = self.tables.read(table, slot);
            if entry & PRESENT == 0 {
                continue;
            }
            assert_ne!(entry & USER, 0);
            self.tables.write(table, slot, 0);
            if level == 0 {
                let frame = entry & ADDRESS;
                let (direct, direct_table, direct_slot) = self
                    .tables
                    .missing_direct_slot(frame)
                    .expect("owned data frame");
                // The user root is inactive after a flushing CR3 switch. The
                // retired leaf cannot still be executable when RW is restored.
                self.tables
                    .restore_direct_frame(frame, direct, direct_table, direct_slot, frames);
            } else {
                self.reclaim(
                    self.tables.parent(entry).expect("owned lower table"),
                    level - 1,
                    frames,
                );
            }
        }
        frames.free(table).expect("owned lower table frame");
    }

    pub(crate) fn root(&self) -> u64 {
        self.tables.root
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn owned_frame_count(&self) -> usize {
        self.owned_frames
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn identity(&self) -> RootIdentity {
        self.root_lifetime.for_root(self.tables.root)
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn active_on(&self, slot: mp::NativeCpuSlot) -> Option<ActiveRoot> {
        if !paging::interrupts_disabled()
            || mp::native_bsp_slot() != Some(slot)
            || paging::root() != self.tables.root
        {
            return None;
        }
        self.activity.binding(self.identity(), slot)
    }

    pub(crate) fn valid_return(&self, ip: u64, sp: u64) -> bool {
        Self::user_range(ip, 1).is_ok()
            && Self::user_range(sp, 0).is_ok()
            && Self::user_indices(ip & !(FRAME_BYTES - 1))
                .and_then(|indices| self.user_leaf(indices, false))
                .is_ok_and(|(_, leaf)| leaf & super::NX == 0)
    }
}

pub(crate) fn probe(kernel: &Tables, frames: &mut FrameAllocator<'_>) -> Result<(), Error> {
    let available = frames.available();
    let mut space = AddressSpace::new(kernel, frames)?;
    assert_eq!(space.owned_frames, 1);
    let result = (|| {
        let page = FRAME_BYTES;
        let sibling = page + FRAME_BYTES;
        space.map(page, RW, frames)?;
        assert_eq!(space.owned_frames, 5);
        space.map(sibling, RO, frames)?;
        assert_eq!(space.owned_frames, 6);
        space.copy_to_user(page, &[0x31, 0x72])?;
        space.protect(page, RO)?;
        let mut value = [0; 2];
        space.copy_from_user(page, &mut value)?;
        if value != [0x31, 0x72] {
            return Err(Error::InvalidHierarchy);
        }
        space.unmap(page, frames)?;
        assert_eq!(space.owned_frames, 5);
        space.unmap(sibling, frames)?;
        assert_eq!(space.owned_frames, 1);
        Ok(())
    })();
    space.destroy(frames);
    if frames.available() != available {
        return Err(Error::InvalidHierarchy);
    }
    result
}
