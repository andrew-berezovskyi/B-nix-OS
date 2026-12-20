//! Limine Base Revision 3 handoff. Bootloader reclaimable memory stays reserved.

use core::cell::UnsafeCell;
use core::mem::{align_of, size_of};
use core::ptr::{addr_of, read_volatile};

use bnix_memory::FRAME_BYTES;

pub(crate) mod firmware;
pub(crate) mod framebuffer;
mod memory_map_policy;
pub(crate) mod mp;

pub const BASE_REVISION: u64 = 3;
const MAX_REGIONS: u64 = 4096;

#[repr(C)]
struct Request<T> {
    id: [u64; 4],
    revision: u64,
    response: UnsafeCell<*const T>,
}

// SAFETY: Limine writes the response slot before the BSP executes. No Rust
// code writes the generic request header after the handoff.
unsafe impl<T> Sync for Request<T> {}

impl<T: Copy> Request<T> {
    const fn new(kind: [u64; 2]) -> Self {
        Self {
            id: [
                0xc7b1_dd30_df4c_8b88,
                0x0a82_e883_a194_f07b,
                kind[0],
                kind[1],
            ],
            revision: 0,
            response: UnsafeCell::new(core::ptr::null()),
        }
    }

    fn response(&self) -> Result<T, &'static str> {
        self.optional_response()?.ok_or("missing Limine response")
    }

    fn optional_response(&self) -> Result<Option<T>, &'static str> {
        // SAFETY: The slot is static and is never written after handoff.
        let pointer = unsafe { read_volatile(self.response.get()) };
        if pointer.is_null() {
            return Ok(None);
        }
        if !valid_pointer(pointer, 1) {
            return Err("invalid Limine response pointer");
        }
        // SAFETY: The bootloader provides the mapped response for the request's ABI.
        // valid_pointer checks alignment and canonical range, not page-table provenance.
        Ok(Some(unsafe { pointer.read() }))
    }
}

#[repr(transparent)]
struct Revision(UnsafeCell<[u64; 3]>);

// SAFETY: Limine writes the slot before control passes to the sole running CPU.
unsafe impl Sync for Revision {}

#[used]
#[unsafe(link_section = ".limine_requests_start")]
static START: [u64; 4] = [
    0xf6b8_f4b3_9de7_d1ae,
    0xfab9_1a69_40fc_b9cf,
    0x785c_6ed0_15d3_e316,
    0x181e_920a_7852_b9d9,
];

#[used]
#[unsafe(link_section = ".limine_requests")]
static REVISION: Revision = Revision(UnsafeCell::new([
    0xf956_2b2d_5c95_a6c8,
    0x6a7b_3849_4453_6bdc,
    BASE_REVISION,
]));

#[used]
#[unsafe(link_section = ".limine_requests")]
static FIRMWARE: Request<Value> = Request::new([0x8c2f_75d9_0bef_28a8, 0x7045_a468_8eac_00c3]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static HHDM: Request<Value> = Request::new([0x48dc_f1cb_8ad2_b852, 0x6398_4e95_9a98_244b]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static MEMORY: Request<MemoryMap> = Request::new([0x67cf_3d9d_378a_806f, 0xe304_acdf_c50c_3c62]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static EXECUTABLE: Request<ExecutableAddress> =
    Request::new([0x71ba_7686_3cc5_5f63, 0xb264_4a48_c516_a487]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static MODULES: Request<Modules> = Request::new([0x3e7e_2797_02be_32af, 0xca1c_4f3b_d128_0cee]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static RSDP: Request<Value> = Request::new([0xc5e7_7b6b_397e_7b43, 0x2763_7845_accd_cf3c]);

#[used]
#[unsafe(link_section = ".limine_requests_end")]
static END: [u64; 2] = [0xadc0_e053_1bb1_0d03, 0x9572_709f_3176_4c62];

#[derive(Clone, Copy)]
#[repr(C)]
struct Value {
    revision: u64,
    value: u64,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct ExecutableAddress {
    revision: u64,
    physical: u64,
    virtual_base: u64,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Modules {
    _revision: u64,
    count: u64,
    files: *const *const ModuleFile,
}

// Stable prefix of the Limine file descriptor. Only the archive is retained.
#[repr(C)]
struct ModuleFile {
    revision: u64,
    address: *const u8,
    size: u64,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct MemoryMap {
    revision: u64,
    count: u64,
    entries: *const *const Region,
}

impl MemoryMap {
    fn region(self, index: usize) -> Result<Region, &'static str> {
        if index as u64 >= self.count || !valid_pointer(self.entries, self.count as usize) {
            return Err("invalid memory map index or pointer");
        }
        // SAFETY: The pinned bootloader provides count pointers in a mapped array.
        let pointer = unsafe { self.entries.add(index).read() };
        if !valid_pointer(pointer, 1) {
            return Err("invalid memory region pointer");
        }
        // SAFETY: Limine supplies the region structure at the validated address.
        Ok(unsafe { pointer.read() })
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Region {
    base: u64,
    length: u64,
    kind: u64,
}

unsafe extern "C" {
    static __kernel_start: u8;
    static __kernel_end: u8;
}

pub struct Info {
    pub hhdm: u64,
    pub kernel_physical: u64,
    pub region_count: u64,
    pub usable_bytes: u64,
    pub framebuffer: Result<Option<framebuffer::Framebuffer>, &'static str>,
    pub initramfs: Initramfs,
    pub(crate) rsdp: u64,
    pub(crate) firmware: Result<firmware::Ranges, &'static str>,
    map: MemoryMap,
}

pub struct Initramfs {
    address: *const u8,
    size: usize,
    pub physical: core::ops::Range<u64>,
}

impl Initramfs {
    /// # Safety
    /// The checked module pages must be mapped at the original HHDM address
    /// and reserved against mutation for the lifetime of the returned slice.
    pub unsafe fn bytes(&self) -> &[u8] {
        // SAFETY: The handoff checked the nonempty length, address and page
        // reservation. The caller establishes the mapping and immutability.
        unsafe { core::slice::from_raw_parts(self.address, self.size) }
    }
}

pub(crate) struct BootMmioPage(u64);

impl BootMmioPage {
    pub(crate) fn physical(&self) -> u64 {
        self.0
    }
}

#[cfg(any(feature = "vm-test", feature = "storage-service"))]
const MAX_MMIO_DENIALS: usize = 128;

#[cfg(any(feature = "vm-test", feature = "storage-service"))]
pub(crate) struct MmioPolicy {
    denied: [(u64, u64); MAX_MMIO_DENIALS],
    count: usize,
}

#[cfg(any(feature = "vm-test", feature = "storage-service"))]
impl MmioPolicy {
    pub(crate) fn admit(&self, physical: u64, physical_limit: u64) -> Option<BootMmioPage> {
        let end = physical.checked_add(FRAME_BYTES)?;
        if physical == 0
            || !page_aligned(physical)
            || end > physical_limit
            || physical == crate::arch::local_apic::mapped_physical()
        {
            return None;
        }
        self.denied[..self.count]
            .iter()
            .all(|&(base, limit)| base >= end || limit <= physical)
            .then_some(BootMmioPage(physical))
    }
}

impl Info {
    /// Preserve only denied ranges while Limine's pointer graph is still mapped.
    /// A full snapshot fails closed without changing ordinary boot.
    ///
    /// # Safety
    /// The BSP calls this once before any AP release and while Limine map
    /// pointers are still accessible.
    #[cfg(any(feature = "vm-test", feature = "storage-service"))]
    pub(crate) unsafe fn snapshot_mmio_policy(&self) -> Option<&'static MmioPolicy> {
        struct Snapshot(UnsafeCell<core::mem::MaybeUninit<MmioPolicy>>);
        // SAFETY: The single BSP initializes the snapshot once before publication.
        // All callers hold only immutable references after that boot transition.
        unsafe impl Sync for Snapshot {}
        static POLICY: Snapshot = Snapshot(UnsafeCell::new(core::mem::MaybeUninit::uninit()));
        let mut policy = MmioPolicy {
            denied: [(0, 0); MAX_MMIO_DENIALS],
            count: 0,
        };
        for index in 0..self.map.count as usize {
            let region = self
                .map
                .region(index)
                .expect("validated immutable Limine entry");
            if region.kind != memory_map_policy::LIMINE_MEMORY_RESERVED {
                *policy.denied.get_mut(policy.count)? = (region.base, region.base + region.length);
                policy.count += 1;
            }
        }
        // SAFETY: The single initialization is guaranteed by the caller.
        Some(unsafe { (&mut *POLICY.0.get()).write(policy) })
    }

    /// Admit a hardware-identified page outside allocator and firmware RAM.
    /// An omitted region or firmware's explicit Reserved type is eligible.
    pub(crate) fn mmio_page(&self, physical: u64, physical_limit: u64) -> Option<BootMmioPage> {
        let end = physical.checked_add(FRAME_BYTES)?;
        if physical == 0 || !page_aligned(physical) || end > physical_limit {
            return None;
        }
        let admitted = (0..self.map.count as usize).all(|index| {
            let region = self
                .map
                .region(index)
                .expect("validated immutable Limine entry");
            memory_map_policy::permits(
                region.base,
                region.base + region.length,
                region.kind,
                physical,
                end,
            )
        });
        admitted.then_some(BootMmioPage(physical))
    }

    pub fn stack_region(&self, rsp: u64) -> Option<(u64, u64)> {
        let stack = rsp.checked_sub(self.hhdm)?;
        // Limine owns the incoming stack in bootloader-reclaimable memory.
        (0..self.map.count as usize)
            .map(|index| self.map.region(index).expect("validated Limine entry"))
            .find(|region| {
                region.kind == 5
                    && page_aligned(region.base)
                    && page_aligned(region.length)
                    && (region.base..region.base + region.length).contains(&stack)
            })
            .map(|region| (region.base, region.base + region.length))
    }

    pub fn physical_regions(&self) -> impl Iterator<Item = bnix_memory::Region> + Clone {
        let map = self.map;
        (0..map.count as usize).map(move |index| {
            let region = map.region(index).expect("validated immutable Limine entry");
            bnix_memory::Region {
                base: region.base,
                length: region.length,
                usable: region.kind == 0,
            }
        })
    }
}

fn upper_canonical(address: u64) -> bool {
    address >= 0xffff_8000_0000_0000
}

fn valid_pointer<T>(pointer: *const T, count: usize) -> bool {
    let length = count
        .checked_mul(size_of::<T>())
        .and_then(|length| length.checked_sub(1));
    let address = pointer.addr();
    address.is_multiple_of(align_of::<T>())
        && upper_canonical(address as u64)
        && length
            .and_then(|length| address.checked_add(length))
            .is_some()
}

fn page_aligned(value: u64) -> bool {
    value.is_multiple_of(FRAME_BYTES)
}

fn initramfs(
    hhdm: u64,
    physical_limit: u64,
    map: MemoryMap,
    executable: core::ops::Range<u64>,
) -> Result<Initramfs, &'static str> {
    let modules = MODULES
        .response()
        .map_err(|_| "initramfs module response missing or invalid")?;
    if modules.count != 1 || !valid_pointer(modules.files, 1) {
        return Err("initramfs requires exactly one Limine module");
    }
    // SAFETY: The Limine response supplies one mapped descriptor pointer.
    let file = unsafe { modules.files.read() };
    if !valid_pointer(file, 1) {
        return Err("invalid initramfs descriptor pointer");
    }
    // SAFETY: Limine supplies the mapped file descriptor with this ABI prefix.
    let ModuleFile {
        revision,
        address,
        size,
    } = unsafe { file.read() };
    if size == 0 || size > bnix_initramfs::MAX_BYTES as u64 {
        return Err("initramfs module size outside boot limit");
    }
    if revision != 0 || !valid_pointer(address, size as usize) {
        return Err("invalid initramfs descriptor or address");
    }
    let start = (address.addr() as u64)
        .checked_sub(hhdm)
        .filter(|&start| start != 0 && page_aligned(start))
        .ok_or("invalid initramfs HHDM address")?;
    let end = start
        .checked_add(size.next_multiple_of(FRAME_BYTES))
        .filter(|&end| end <= physical_limit && hhdm.checked_add(end - 1).is_some())
        .ok_or("invalid initramfs physical bounds")?;
    if start < executable.end && executable.start < end {
        return Err("initramfs overlaps the kernel");
    }
    let mut reserved = false;
    for index in 0..map.count as usize {
        let region = map.region(index)?;
        let limit = region.base + region.length;
        if start < limit && region.base < end {
            if region.kind != 6 {
                return Err("initramfs overlaps a non-module memory region");
            }
            reserved |= region.base <= start && end <= limit;
        }
    }
    if !reserved {
        return Err("initramfs pages are not reserved by Limine");
    }
    Ok(Initramfs {
        address,
        size: size as usize,
        physical: start..end,
    })
}

pub fn inspect(physical_bits: u8) -> Result<Info, &'static str> {
    // SAFETY: Static tag updated exclusively by Limine before kernel handoff.
    let [_, loaded, requested] = unsafe { read_volatile(REVISION.0.get()) };
    if loaded != BASE_REVISION || requested != 0 {
        return Err("unsupported Limine base revision");
    }
    let firmware = FIRMWARE.response()?;
    if firmware.revision != 0 || firmware.value != 2 {
        return Err("kernel requires x86-64 UEFI firmware");
    }
    let hhdm = HHDM.response()?;
    if hhdm.revision != 0 || !upper_canonical(hhdm.value) || !page_aligned(hhdm.value) {
        return Err("invalid Limine HHDM");
    }

    let physical_limit = 1_u64 << physical_bits;
    let executable = EXECUTABLE.response()?;
    let start = addr_of!(__kernel_start).addr() as u64;
    let end = addr_of!(__kernel_end).addr() as u64;
    if executable.revision != 0
        || executable.virtual_base != start
        || !page_aligned(executable.physical)
        || !page_aligned(start)
        || end <= start
    {
        return Err("invalid executable placement");
    }
    let executable_end = executable
        .physical
        .checked_add(end - start)
        .ok_or("executable range overflow")?;

    // Revision 3 supplies a physical RSDP address. ACPI data is not dereferenced here.
    let rsdp = RSDP.response()?;
    if rsdp.revision != 0 || rsdp.value == 0 || rsdp.value > physical_limit - 36 {
        return Err("invalid RSDP address");
    }

    let map = MEMORY.response()?;
    if map.revision != 0
        || map.count > MAX_REGIONS
        || !valid_pointer(map.entries, map.count as usize)
    {
        return Err("invalid Limine memory map");
    }

    let mut usable_bytes = 0_u64;
    let mut last_usable_end = 0;
    let mut previous_base = 0;
    let mut executable_covered = false;
    for index in 0..map.count as usize {
        let region = map.region(index)?;
        let end = region
            .base
            .checked_add(region.length)
            .ok_or("memory region overflow")?;
        if region.base < previous_base || region.length == 0 || end > physical_limit {
            return Err("invalid memory region bounds");
        }
        previous_base = region.base;

        if region.kind == 0 {
            if !page_aligned(region.base)
                || !page_aligned(end)
                || region.base < last_usable_end
                || hhdm.value.checked_add(end - 1).is_none()
                || (region.base < executable_end && end > executable.physical)
                || (region.base < rsdp.value + 36 && end > rsdp.value)
            {
                return Err("invalid usable memory range");
            }
            last_usable_end = end;
            usable_bytes = usable_bytes
                .checked_add(region.length)
                .ok_or("usable memory overflow")?;
        }
        if region.kind == 6 && region.base <= executable.physical && end >= executable_end {
            executable_covered = true;
        }
    }
    if usable_bytes == 0 || !executable_covered {
        return Err("memory map missing usable RAM or executable reservation");
    }
    let initramfs = initramfs(
        hhdm.value,
        physical_limit,
        map,
        executable.physical..executable_end,
    )?;
    Ok(Info {
        hhdm: hhdm.value,
        kernel_physical: executable.physical,
        region_count: map.count,
        usable_bytes,
        framebuffer: framebuffer::from_handoff(map, hhdm.value),
        initramfs,
        rsdp: rsdp.value,
        firmware: firmware::Ranges::inspect(map, rsdp.value),
        map,
    })
}
