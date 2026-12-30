//! Four-level bootstrap mappings owned by the BSP.

use core::mem::size_of;
use core::ptr::{addr_of, read_volatile, with_exposed_provenance_mut, write_volatile};

use bnix_memory::{FRAME_BYTES, FrameAllocator};

use crate::{arch, boot};

use super::frame_access::FrameAccess;

#[cfg(feature = "vm-test")]
pub(crate) mod display;
mod firmware;
#[cfg(not(any(feature = "vm-test", feature = "storage-service")))]
pub(crate) mod frozen;
#[cfg(any(feature = "vm-test", feature = "storage-service"))]
pub(crate) mod platform_dma;
#[cfg(any(feature = "vm-test", feature = "storage-service"))]
pub(crate) mod platform_mmio;
pub(crate) mod space;
#[cfg(feature = "vm-test")]
pub(crate) mod test;
#[cfg(feature = "vm-test")]
pub(crate) mod user_probe;

const PRESENT: u64 = 1;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const HUGE: u64 = 1 << 7;
const NX: u64 = 1 << 63;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
const ENTRIES: usize = 512;
const WINDOW: u64 = 0xffff_fe00_0000_0000;
const WINDOW_END: u64 = WINDOW + 2 * 1024 * 1024;
#[cfg(feature = "vm-test")]
pub(crate) const TLB_PAGE: u64 = WINDOW_END - 2 * FRAME_BYTES;
#[cfg(feature = "vm-test")]
pub(crate) const TLB_OLD: u64 = 0x6867_7074_4497_185e;
#[cfg(feature = "vm-test")]
pub(crate) const TLB_NEW: u64 = 0x2afb_bf8c_c8e6_a4d3;
pub(super) const HEAP_START: u64 = 0xffff_fe80_0000_0000;
const HEAP_END: u64 = HEAP_START + super::heap::CAPACITY as u64;

#[derive(Clone, Copy)]
pub struct Permissions {
    pub writable: bool,
    pub executable: bool,
}

const RO: Permissions = Permissions {
    writable: false,
    executable: false,
};
const RW: Permissions = Permissions {
    writable: true,
    executable: false,
};
const RX: Permissions = Permissions {
    writable: false,
    executable: true,
};

impl Permissions {
    fn leaf(self, physical: u64) -> Result<u64, Error> {
        if self.writable && self.executable {
            return Err(Error::WriteExecute);
        }
        Ok(physical
            | PRESENT
            | if self.writable { WRITABLE } else { 0 }
            | if self.executable { 0 } else { NX })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidAddress,
    OutsideWindow,
    AlreadyMapped,
    NotMapped,
    WriteExecute,
    OutOfFrames,
    InvalidHierarchy,
    InvalidBootMapping,
    AccessDenied,
    Control(&'static str),
    Rendezvous(&'static str),
}

pub struct Tables {
    root: u64,
    hhdm: u64,
    physical_limit: u64,
    #[cfg(any(feature = "vm-test", feature = "storage-service"))]
    mmio_policy: Option<&'static boot::MmioPolicy>,
}

unsafe extern "C" {
    static __kernel_start: u8;
    static __text_start: u8;
    static __rodata_start: u8;
    static __data_start: u8;
    static __kernel_end: u8;
}

impl Tables {
    /// # Safety
    /// Call once on the BSP with IRQs disabled, while the Limine HHDM permits
    /// access to allocator-owned frames. The validated HHDM and the current
    /// stack must remain mapped after activation.
    pub unsafe fn install(
        info: &boot::Info,
        frames: &mut FrameAllocator<'_>,
        physical_bits: u8,
        limine_rsp: u64,
        multiprocessor: &boot::mp::Boot,
    ) -> Result<Self, Error> {
        let previous_root = arch::paging::root();
        let mut tables = Self {
            root: 0,
            hhdm: info.hhdm,
            physical_limit: 1 << physical_bits,
            #[cfg(any(feature = "vm-test", feature = "storage-service"))]
            mmio_policy: if multiprocessor.cpus().len() == 1 {
                // SAFETY: This unique BSP install still owns the Limine mappings.
                unsafe { info.snapshot_mmio_policy() }
            } else {
                None
            },
        };
        tables.root = tables.new_table(frames)?;

        let stacks = arch::exceptions::guarded_stacks();
        let ap_stacks = arch::mp::guarded_stacks();
        if info.stack_region(limine_rsp).is_none()
            || !(stacks[0].0 + FRAME_BYTES..stacks[0].1).contains(&arch::paging::stack_pointer())
        {
            return Err(Error::InvalidBootMapping);
        }
        for region in info.physical_regions().filter(|region| region.usable) {
            tables.map_direct_range(
                region.base.max(FRAME_BYTES),
                region.base + region.length,
                frames,
            )?;
        }
        for physical in info
            .initramfs
            .physical
            .clone()
            .step_by(FRAME_BYTES as usize)
        {
            let page = tables.direct(physical)?;
            tables.map_boot_page(page, physical, RO, frames)?;
            let (_, leaf) = tables.lookup(page)?;
            if leaf & (ADDRESS | PRESENT | WRITABLE | NX | USER) != physical | PRESENT | NX {
                return Err(Error::InvalidBootMapping);
            }
        }

        if let Ok(ranges) = &info.firmware {
            tables.install_firmware(ranges, frames)?;
        }

        let kernel = addr_of!(__kernel_start).addr() as u64;
        let text = addr_of!(__text_start).addr() as u64;
        let rodata = addr_of!(__rodata_start).addr() as u64;
        let data = addr_of!(__data_start).addr() as u64;
        let end = addr_of!(__kernel_end).addr() as u64;
        for (start, end, permissions) in [
            (kernel, text, RO),
            (text, rodata, RX),
            (rodata, data, RO),
            (data, end, RW),
        ] {
            for page in (start..end).step_by(FRAME_BYTES as usize) {
                if stacks
                    .iter()
                    .chain(&ap_stacks)
                    .any(|&(guard, _)| guard == page)
                {
                    continue;
                }
                let physical = info.kernel_physical + (page - kernel);
                tables.map_boot_page(page, physical, permissions, frames)?;
            }
        }

        for (guard, top) in stacks.into_iter().chain(ap_stacks) {
            if guard < data
                || top > end
                || guard + FRAME_BYTES >= top
                || tables.lookup(guard) != Err(Error::NotMapped)
            {
                return Err(Error::InvalidBootMapping);
            }
            for page in (guard + FRAME_BYTES..top).step_by(FRAME_BYTES as usize) {
                if tables.lookup(page)?.1 & (PRESENT | WRITABLE | NX | USER)
                    != (PRESENT | WRITABLE | NX)
                {
                    return Err(Error::InvalidBootMapping);
                }
            }
        }
        if tables.lookup(limine_rsp & !(FRAME_BYTES - 1)) != Err(Error::NotMapped) {
            return Err(Error::InvalidBootMapping);
        }

        tables.install_local_apic(info, frames)?;

        #[cfg(feature = "vm-test")]
        if display::ENABLED {
            tables.install_display(info, frames)?;
        }

        // SAFETY: The root maps all AP stacks except their guards and retains
        // immutable kernel image mappings. The BSP still has the Limine root.
        unsafe { arch::mp::rendezvous(multiprocessor, tables.root) }.map_err(Error::Rendezvous)?;

        // SAFETY: The new hierarchy maps the kernel, CPU descriptor storage,
        // fault stacks, active bootstrap stack, and writable table storage.
        unsafe { arch::paging::activate(tables.root) }.map_err(Error::Control)?;
        if arch::paging::root() != tables.root
            || previous_root == tables.root
            || !arch::paging::protections_enabled()
        {
            return Err(Error::InvalidBootMapping);
        }
        arch::serial::line(format_args!(
            "BNIX_VMM_READY root={:#x} previous={previous_root:#x} nxe=1 wp=1",
            tables.root
        ));
        arch::serial::line(format_args!("BNIX_STACKS_READY guards=5 limine=unmapped"));
        Ok(tables)
    }

    fn direct(&self, physical: u64) -> Result<u64, Error> {
        if physical >= self.physical_limit || !physical.is_multiple_of(FRAME_BYTES) {
            return Err(Error::InvalidAddress);
        }
        let page = self
            .hhdm
            .checked_add(physical)
            .ok_or(Error::InvalidAddress)?;
        Self::indices(page)?;
        Ok(page)
    }

    fn indices(page: u64) -> Result<[usize; 4], Error> {
        if !page.is_multiple_of(FRAME_BYTES)
            || (0x0000_8000_0000_0000..0xffff_8000_0000_0000).contains(&page)
        {
            return Err(Error::InvalidAddress);
        }
        Ok([39, 30, 21, 12].map(|shift| ((page >> shift) & 0x1ff) as usize))
    }

    fn window_indices(page: u64) -> Result<[usize; 4], Error> {
        let indices = Self::indices(page)?;
        if !(WINDOW..WINDOW_END).contains(&page) {
            return Err(Error::OutsideWindow);
        }
        Ok(indices)
    }

    fn entry(&self, table: u64, slot: usize) -> *mut u64 {
        debug_assert!(slot < ENTRIES);
        with_exposed_provenance_mut((self.hhdm + table) as usize + slot * size_of::<u64>())
    }

    fn read(&self, table: u64, slot: usize) -> u64 {
        // SAFETY: Walking starts at the owned root and follows only entries
        // installed as pointers to allocated tables. Slots are within bounds.
        unsafe { read_volatile(self.entry(table, slot)) }
    }

    fn write(&self, table: u64, slot: usize, value: u64) {
        // SAFETY: The BSP owns these writable HHDM table pages. Volatile
        // accesses avoid holding Rust references while hardware updates A/D.
        unsafe { write_volatile(self.entry(table, slot), value) };
    }

    fn new_table(&self, frames: &mut impl FrameAccess) -> Result<u64, Error> {
        let frame = frames.allocate().ok_or(Error::OutOfFrames)?;
        self.clear_new_table(frame);
        Ok(frame)
    }

    /// The private callers hold an exclusively allocated, unpublished frame.
    fn clear_new_table(&self, frame: u64) {
        // SAFETY: The frame was just allocated exclusively and is mapped RW
        // through the HHDM. A zero entry is the architectural empty entry.
        unsafe { self.entry(frame, 0).write_bytes(0, ENTRIES) };
    }

    fn parent(&self, entry: u64) -> Result<u64, Error> {
        let address = entry & ADDRESS;
        if entry & HUGE != 0 || address == 0 || address >= self.physical_limit {
            return Err(Error::InvalidHierarchy);
        }
        Ok(address)
    }

    fn path(&self, indices: [usize; 4]) -> Result<[u64; 4], Error> {
        let mut path = [self.root; 4];
        for level in 0..3 {
            let entry = self.read(path[level], indices[level]);
            if entry & PRESENT == 0 {
                return Err(Error::NotMapped);
            }
            path[level + 1] = self.parent(entry)?;
        }
        Ok(path)
    }

    fn leaf_table(
        &self,
        indices: [usize; 4],
        frames: &mut impl FrameAccess,
        user: bool,
    ) -> Result<u64, Error> {
        let flags = PRESENT | WRITABLE | if user { USER } else { 0 };
        let mut table = self.root;
        for level in 0..3 {
            let entry = self.read(table, indices[level]);
            if entry & PRESENT != 0 {
                if (entry & USER != 0) != user {
                    return Err(Error::InvalidHierarchy);
                }
                table = self.parent(entry)?;
                continue;
            }
            // Reserve all missing tables before clearing or linking them.
            // OOM preserves both the original hierarchy and the allocator.
            let count = 3 - level;
            let branch = match count {
                1 => frames.allocate_batch::<1>().map(|[first]| [first, 0, 0]),
                2 => frames
                    .allocate_batch::<2>()
                    .map(|[first, second]| [first, second, 0]),
                3 => frames.allocate_batch::<3>(),
                _ => unreachable!("a leaf table has at most three missing parents"),
            }
            .ok_or(Error::OutOfFrames)?;
            for &frame in &branch[..count] {
                self.clear_new_table(frame);
            }
            for i in 0..count - 1 {
                self.write(branch[i], indices[level + i + 1], branch[i + 1] | flags);
            }
            self.write(table, indices[level], branch[0] | flags);
            return Ok(branch[count - 1]);
        }
        Ok(table)
    }

    fn map_boot_page(
        &self,
        page: u64,
        physical: u64,
        permissions: Permissions,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        self.map_boot_leaf(page, physical, permissions.leaf(physical)?, frames)
    }

    /// Install only an independently hardware-identified classic xAPIC page.
    /// Unsupported mode, PAT, or excluded memory keeps the ordinary parked
    /// PIC policy; an explicit APIC VM profile still requires its mapping.
    fn install_local_apic(
        &self,
        info: &boot::Info,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        #[cfg(feature = "vm-test")]
        let required = arch::apic::ENABLED;
        #[cfg(not(feature = "vm-test"))]
        let required = false;
        #[cfg(feature = "vm-test")]
        if platform_mmio::PROBE {
            if required {
                return Err(Error::Control(
                    "scoped and permanent xAPIC mapping profiles conflict",
                ));
            }
            // This isolated VM proves the same hardware page's temporary
            // mapping lifetime. A permanent alias would invalidate its test.
            return Ok(());
        }
        let candidate = (|| {
            let hardware = arch::local_apic::detect(true)?;
            let physical = hardware.physical();
            let aperture = info
                .mmio_page(physical, self.physical_limit)
                .ok_or("xAPIC page excluded by boot memory authority")?;
            let direct = self
                .direct(physical)
                .map_err(|_| "xAPIC direct alias address invalid")?;
            if direct == arch::local_apic::VIRTUAL_PAGE
                || self.lookup(direct) != Err(Error::NotMapped)
                || self.lookup(arch::local_apic::VIRTUAL_PAGE) != Err(Error::NotMapped)
            {
                return Err("xAPIC mapping would alias existing boot mapping");
            }
            Ok((hardware, aperture))
        })();
        let (hardware, aperture) = match candidate {
            Ok(candidate) => candidate,
            Err(reason) if required => return Err(Error::Control(reason)),
            Err(reason) => {
                arch::serial::line(format_args!("BNIX_LAPIC_MAPPING_UNAVAILABLE {reason}"));
                return Ok(());
            }
        };
        self.map_uc_mmio_page(arch::local_apic::VIRTUAL_PAGE, aperture, frames)?;
        // SAFETY: The exact hardware-selected physical page passed boot MMIO
        // exclusion, allocation-independent alias checks, PTE readback and
        // PAT validation. It remains permanently shared in all kernel roots.
        unsafe { arch::local_apic::publish_mapping(hardware, self.root) };
        Ok(())
    }

    fn map_uc_mmio_page(
        &self,
        page: u64,
        aperture: boot::BootMmioPage,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        const PWT_PCD: u64 = (1 << 3) | (1 << 4);
        let physical = aperture.physical();
        if self.lookup(self.direct(physical)?) != Err(Error::NotMapped) {
            return Err(Error::InvalidBootMapping);
        }
        let leaf = RW.leaf(physical)? | PWT_PCD;
        self.map_boot_leaf(page, physical, leaf, frames)?;
        self.verify_uc_mmio_page(page, physical)
    }

    fn verify_uc_mmio_page(&self, page: u64, physical: u64) -> Result<(), Error> {
        const PWT_PCD: u64 = (1 << 3) | (1 << 4);
        const PAT: u64 = 1 << 7;
        let leaf = RW.leaf(physical)? | PWT_PCD;
        if self.lookup(self.direct(physical)?) != Err(Error::NotMapped)
            || self.lookup(page)?.1 & (ADDRESS | PRESENT | WRITABLE | USER | NX | PAT | PWT_PCD)
                != leaf
        {
            return Err(Error::InvalidBootMapping);
        }
        Ok(())
    }

    fn map_boot_leaf(
        &self,
        page: u64,
        physical: u64,
        leaf: u64,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        if (WINDOW..WINDOW_END).contains(&page)
            || (HEAP_START - FRAME_BYTES..=HEAP_END).contains(&page)
            || !physical.is_multiple_of(FRAME_BYTES)
            || physical >= self.physical_limit
        {
            return Err(Error::InvalidBootMapping);
        }
        let indices = Self::indices(page)?;
        let table = self.leaf_table(indices, frames, false)?;
        if self.read(table, indices[3]) & PRESENT != 0 {
            return Err(Error::AlreadyMapped);
        }
        self.write(table, indices[3], leaf);
        Ok(())
    }

    fn map_direct_range(
        &self,
        first: u64,
        end: u64,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        for physical in (first..end).step_by(FRAME_BYTES as usize) {
            self.map_boot_page(self.direct(physical)?, physical, RW, frames)?;
        }
        Ok(())
    }

    fn lookup(&self, page: u64) -> Result<(u64, u64), Error> {
        let indices = Self::indices(page)?;
        let table = self.path(indices)?[3];
        let entry = self.read(table, indices[3]);
        if entry & PRESENT == 0 {
            return Err(Error::NotMapped);
        }
        Ok((table, entry))
    }

    /// Move a fresh frame from its writable direct mapping into the managed
    /// window. The frame is zeroed and its direct alias is absent at publication.
    pub fn map(
        &mut self,
        page: u64,
        permissions: Permissions,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<u64, Error> {
        let indices = Self::window_indices(page)?;
        self.map_owned(page, indices, permissions, frames, false)
    }

    fn map_owned(
        &mut self,
        page: u64,
        indices: [usize; 4],
        permissions: Permissions,
        frames: &mut impl FrameAccess,
        user: bool,
    ) -> Result<u64, Error> {
        if user && (page == 0 || page >= 0x0000_8000_0000_0000) {
            return Err(Error::InvalidAddress);
        }
        let leaf = permissions.leaf(0)? | if user { USER } else { 0 };
        match self.lookup(page) {
            Ok(_) => return Err(Error::AlreadyMapped),
            Err(Error::NotMapped) => {}
            Err(error) => return Err(error),
        }
        let frame = frames.allocate().ok_or(Error::OutOfFrames)?;
        let result = (|| {
            let direct = self.direct(frame)?;
            let direct_indices = Self::indices(direct)?;
            let (direct_table, entry) = self.lookup(direct)?;
            if entry & (ADDRESS | PRESENT | WRITABLE | USER | NX)
                != (frame | PRESENT | WRITABLE | NX)
            {
                return Err(Error::InvalidHierarchy);
            }
            let table = self.leaf_table(indices, frames, user)?;
            // SAFETY: This newly allocated data frame is mapped writable, with
            // no live references. Initialize it before removing the direct map.
            unsafe { self.entry(frame, 0).write_bytes(0, ENTRIES) };
            self.write(direct_table, direct_indices[3], 0);
            arch::paging::invalidate(direct);
            self.write(table, indices[3], leaf | frame);
            arch::paging::invalidate(page);
            Ok(frame)
        })();
        if result.is_err() {
            frames.free(frame).expect("unpublished frame is owned");
        }
        result
    }

    /// The caller must retire references that rely on permissions being removed.
    pub fn protect(&mut self, page: u64, permissions: Permissions) -> Result<(), Error> {
        let indices = Self::window_indices(page)?;
        let (table, entry) = self.lookup(page)?;
        self.write(table, indices[3], permissions.leaf(entry & ADDRESS)?);
        arch::paging::invalidate(page);
        Ok(())
    }

    #[cfg(feature = "vm-test")]
    /// Retire an owned window mapping. The caller must have ended all access
    /// through it. The direct mapping is restored before the frame is freed.
    pub fn unmap(&mut self, page: u64, frames: &mut FrameAllocator<'_>) -> Result<(), Error> {
        let indices = Self::window_indices(page)?;
        self.unmap_owned(page, indices, frames)
    }

    fn unmap_owned(
        &mut self,
        page: u64,
        indices: [usize; 4],
        frames: &mut impl FrameAccess,
    ) -> Result<(), Error> {
        self.unmap_fenced(page, indices, frames, |_, _| Ok(()))
    }

    fn unmap_fenced<T>(
        &mut self,
        page: u64,
        indices: [usize; 4],
        frames: &mut impl FrameAccess,
        before_reuse: impl FnOnce(&Self, u64) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let path = self.path(indices)?;
        let entry = self.read(path[3], indices[3]);
        if entry & PRESENT == 0 {
            return Err(Error::NotMapped);
        }
        let frame = entry & ADDRESS;
        let (direct, direct_table, direct_slot) = self.missing_direct_slot(frame)?;
        self.write(path[3], indices[3], 0);
        let mut prune_from = 4;
        for level in (1..=3).rev() {
            if (0..ENTRIES).any(|slot| self.read(path[level], slot) & PRESENT != 0) {
                break;
            }
            self.write(path[level - 1], indices[level - 1], 0);
            prune_from = level;
        }
        // Invalidate the executable alias before restoring a writable one.
        arch::paging::invalidate(page);
        // The boot probe fences the detached direct and managed aliases.
        // On refusal leave the data and every pruned table allocated. There
        // is no restoration or retry after an unconfirmed remote operation.
        let receipt = before_reuse(self, direct)?;
        for table in &path[prune_from..] {
            frames.free(*table).expect("empty window table is owned");
        }
        self.restore_direct_frame(frame, direct, direct_table, direct_slot, frames);
        Ok(receipt)
    }

    fn restore_direct_frame(
        &self,
        frame: u64,
        direct: u64,
        table: u64,
        slot: usize,
        frames: &mut impl FrameAccess,
    ) {
        self.write(
            table,
            slot,
            RW.leaf(frame).expect("fixed direct permissions"),
        );
        arch::paging::invalidate(direct);
        frames.free(frame).expect("owned mapping frame");
    }

    fn missing_direct_slot(&self, frame: u64) -> Result<(u64, u64, usize), Error> {
        let direct = self.direct(frame)?;
        let indices = Self::indices(direct)?;
        // An owned data mapping removes the direct leaf, retaining its table.
        let table = self.path(indices)?[3];
        if self.read(table, indices[3]) & PRESENT != 0 {
            return Err(Error::InvalidHierarchy);
        }
        Ok((direct, table, indices[3]))
    }

    /// The arena never releases its backing frames to general allocation.
    /// The shared heap mapping is already complete before firmware discovery.
    /// Read only the mapping metadata; do not dereference a revoked HHDM alias.
    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn retired_heap_aliases(&self) -> Result<[u64; 2], Error> {
        if arch::paging::root() != self.root
            || !arch::paging::interrupts_disabled()
            || !arch::paging::local_root_flush_enabled()
            || HEAP_END - HEAP_START < 2 * FRAME_BYTES
        {
            return Err(Error::InvalidHierarchy);
        }
        let alias = |heap: u64| {
            let (_, entry) = self.lookup(heap)?;
            // Reject a huge, PAT-selected or global leaf. Hardware A/D
            // bits may already have changed while the heap was initialized.
            const GLOBAL: u64 = 1 << 8;
            if entry & (PRESENT | WRITABLE | USER | NX | HUGE | GLOBAL) != (PRESENT | WRITABLE | NX)
            {
                return Err(Error::InvalidHierarchy);
            }
            let (direct, _, _) = self.missing_direct_slot(entry & ADDRESS)?;
            Ok(direct)
        };
        let pages = [alias(HEAP_START)?, alias(HEAP_START + FRAME_BYTES)?];
        if pages[0] == pages[1] {
            return Err(Error::InvalidHierarchy);
        }
        Ok(pages)
    }

    pub(super) fn map_heap(&mut self, frames: &mut FrameAllocator<'_>) -> Result<(), Error> {
        if self.lookup(HEAP_START - FRAME_BYTES) != Err(Error::NotMapped)
            || self.lookup(HEAP_END) != Err(Error::NotMapped)
        {
            return Err(Error::InvalidBootMapping);
        }
        self.map_owned_range(HEAP_START, HEAP_END, frames)
    }

    fn map_owned_range(
        &mut self,
        start: u64,
        end: u64,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        for page in (start..end).step_by(FRAME_BYTES as usize) {
            let result = Self::indices(page)
                .and_then(|indices| self.map_owned(page, indices, RW, frames, false));
            if let Err(error) = result {
                for old in (start..page).step_by(FRAME_BYTES as usize) {
                    self.unmap_owned(old, Self::indices(old)?, frames)?;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    #[cfg(feature = "vm-test")]
    pub(crate) fn probe_remote_tlb(
        &mut self,
        frames: &mut FrameAllocator<'_>,
        cpus: &boot::mp::Boot,
    ) -> Result<(), Error> {
        const OTHER: u64 = TLB_PAGE + FRAME_BYTES;
        if cpus.cpus().len() < 2 {
            return Err(Error::Control("remote TLB probe requires an AP"));
        }
        let available = frames.available();
        self.map(TLB_PAGE, RW, frames)?;
        if let Err(error) = self.map(OTHER, RW, frames) {
            self.unmap(TLB_PAGE, frames)?;
            return Err(error);
        }
        // SAFETY: Both mappings are exclusively owned by this disposable BSP
        // fixture. No AP may read until its per-CPU request is published.
        unsafe {
            write_volatile(
                with_exposed_provenance_mut::<u64>(TLB_PAGE as usize),
                TLB_OLD,
            );
            write_volatile(with_exposed_provenance_mut::<u64>(OTHER as usize), TLB_NEW);
        }
        self.protect(TLB_PAGE, RO)?;
        self.protect(OTHER, RO)?;
        let pinned = frames.available();
        // Keep both old and new owned leaves live through every AP acknowledgement.
        // An interrupted probe halts the guest with both frames quarantined.
        let replace = || {
            let read_leaf = |page| self.lookup(page).map_err(|_| "missing TLB test leaf");
            let (old_table, old) = read_leaf(TLB_PAGE)?;
            let (other_table, new) = read_leaf(OTHER)?;
            self.write(old_table, (TLB_PAGE >> 12) as usize & 511, new);
            self.write(other_table, (OTHER >> 12) as usize & 511, old);
            arch::paging::invalidate(TLB_PAGE);
            arch::paging::invalidate(OTHER);
            Ok(())
        };
        if arch::tlb_shootdown::ENABLED {
            arch::tlb_shootdown::run_bsp(cpus, replace)
        } else {
            arch::apic::run_bsp(cpus, replace)
        }
        .map_err(Error::Control)?;
        if arch::tlb_shootdown::ENABLED && (pinned >= available || frames.available() != pinned) {
            return Err(Error::InvalidHierarchy);
        }
        self.unmap(TLB_PAGE, frames)?;
        self.unmap(OTHER, frames)?;
        if frames.available() != available
            || self.lookup(TLB_PAGE) != Err(Error::NotMapped)
            || self.lookup(OTHER) != Err(Error::NotMapped)
        {
            return Err(Error::InvalidHierarchy);
        }
        let count = cpus.cpus().len();
        let aps = count - 1;
        if arch::tlb_shootdown::ENABLED {
            let ipis = 2 * aps;
            let checked = 2 * ipis;
            arch::serial::line(format_args!(
                "BNIX_AP_TLB_RANGE_OK cpus={count} aps={aps} pages=2 epochs=2 ipis={ipis} stale={checked} updated={checked} stale_rejected={aps} frames=restored"
            ));
        } else {
            arch::serial::line(format_args!(
                "BNIX_APIC_TLB_OK cpus={count} warm={aps} stale={aps} invalidated={aps} updated={aps} frames=restored"
            ));
        }
        Ok(())
    }

    pub fn probe(
        &mut self,
        frames: &mut FrameAllocator<'_>,
        #[cfg(not(feature = "vm-test"))] topology: &boot::mp::Boot,
    ) -> Result<(), Error> {
        let available = frames.available();
        self.map(WINDOW, RW, frames)?;
        self.protect(WINDOW, RO)?;
        #[cfg(feature = "vm-test")]
        self.unmap(WINDOW, frames)?;
        #[cfg(not(feature = "vm-test"))]
        let acknowledgments = {
            // This supervisor-only boot window is never executable. From
            // registration to acknowledgment peers use only their permanent
            // stacks, boot descriptors and control data, never either alias.
            let path = Self::window_indices(WINDOW)?;
            self.unmap_fenced(WINDOW, path, frames, |tables, direct| {
                for page in [WINDOW, direct] {
                    if tables.lookup(page) != Err(Error::NotMapped) {
                        return Err(Error::InvalidHierarchy);
                    }
                }
                // The window was locally invalidated at detach; repeat the
                // earlier direct revocation with both leaves now absent.
                arch::paging::invalidate(direct);
                arch::mp::flush_boot_probe(topology, tables.root, WINDOW, direct)
                    .map_err(Error::Rendezvous)
            })?
        };
        if frames.available() != available || self.lookup(0) != Err(Error::NotMapped) {
            return Err(Error::InvalidHierarchy);
        }
        #[cfg(not(feature = "vm-test"))]
        {
            let cpus = topology.cpus().len();
            let aps = cpus - 1;
            arch::serial::line(format_args!(
                "BNIX_BOOT_TLB_BARRIER_OK cpus={cpus} aps={aps} pages=1 aliases=2 generation=1 acknowledgments={acknowledgments} irq=masked"
            ));
        }
        Ok(())
    }
}
