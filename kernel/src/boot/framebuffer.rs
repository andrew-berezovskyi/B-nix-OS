use core::ptr::{with_exposed_provenance_mut, write_volatile};

use super::{MemoryMap, Request, valid_pointer};

#[derive(Clone, Copy)]
#[repr(C)]
struct Response {
    revision: u64,
    count: u64,
    entries: *const *const Descriptor,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Descriptor {
    address: *mut u32,
    width: u64,
    height: u64,
    pitch: u64,
    bpp: u16,
    model: u8,
    red_size: u8,
    red_shift: u8,
    green_size: u8,
    green_shift: u8,
    blue_size: u8,
    blue_shift: u8,
}

#[used]
#[unsafe(link_section = ".limine_requests")]
static FRAMEBUFFER: Request<Response> =
    Request::new([0x9d58_27dc_d881_dd75, 0xa314_8604_f6fa_b11b]);

pub struct Framebuffer {
    address: usize,
    #[cfg(feature = "vm-test")]
    pub(crate) pages: Option<core::ops::Range<u64>>,
    #[cfg(feature = "vm-test")]
    pub(crate) page_offset: u64,
    pub width: usize,
    pub height: usize,
    pitch: usize,
    shifts: [u8; 3],
}

impl Framebuffer {
    #[cfg(feature = "vm-test")]
    pub(crate) fn diagnostic_pixel(&self) -> u32 {
        (0xaa << self.shifts[0]) | (0xb4 << self.shifts[1]) | (0xa0 << self.shifts[2])
    }

    #[cfg(feature = "vm-test")]
    pub(crate) fn last_visible_pixel_offset(&self) -> u64 {
        ((self.height - 1) * self.pitch + (self.width - 1) * 4) as u64
    }

    pub fn draw_boot_indicator(&self) {
        let width = self.width.min(192);
        let height = self.height.min(12);
        let x_origin = (self.width - width) / 2;
        let y_origin = (self.height - height) / 2;
        let colors: [[u32; 3]; 3] = [[29, 110, 201], [236, 242, 247], [247, 201, 43]];
        for y in y_origin..y_origin + height {
            for x in 0..width {
                let [red, green, blue] = colors[3 * x / width];
                let pixel =
                    (red << self.shifts[0]) | (green << self.shifts[1]) | (blue << self.shifts[2]);
                let address = self.address + y * self.pitch + (x_origin + x) * 4;
                // SAFETY: from_handoff validates the entire pitch-by-height
                // span against the framebuffer mapping and 32-bit alignment.
                unsafe { write_volatile(with_exposed_provenance_mut(address), pixel) };
            }
        }
    }
}

pub(super) fn from_handoff(map: MemoryMap, hhdm: u64) -> Result<Option<Framebuffer>, &'static str> {
    let Some(response) = FRAMEBUFFER.optional_response()? else {
        return Ok(None);
    };
    if response.revision > 1
        || response.count > 16
        || (response.count != 0 && !valid_pointer(response.entries, response.count as usize))
    {
        return Err("invalid framebuffer response");
    }
    if response.count == 0 {
        return Ok(None);
    }
    // SAFETY: Limine provides an array of response.count pointers.
    let pointer = unsafe { response.entries.read() };
    if !valid_pointer(pointer, 1) {
        return Err("invalid framebuffer descriptor pointer");
    }
    // SAFETY: The pinned protocol provides the fixed-layout descriptor prefix.
    let descriptor = unsafe { pointer.read() };
    let shifts = [
        descriptor.red_shift,
        descriptor.green_shift,
        descriptor.blue_shift,
    ];
    if descriptor.model != 1
        || descriptor.bpp != 32
        || [
            descriptor.red_size,
            descriptor.green_size,
            descriptor.blue_size,
        ] != [8; 3]
        || shifts.iter().any(|shift| *shift > 24)
        || shifts[0].abs_diff(shifts[1]) < 8
        || shifts[0].abs_diff(shifts[2]) < 8
        || shifts[1].abs_diff(shifts[2]) < 8
    {
        return Err("unsupported framebuffer pixel format");
    }
    let width_bytes = descriptor
        .width
        .checked_mul(4)
        .ok_or("framebuffer width overflow")?;
    if !valid_pointer(descriptor.address, 1)
        || descriptor.width == 0
        || descriptor.height == 0
        || descriptor.pitch < width_bytes
        || !descriptor.pitch.is_multiple_of(4)
    {
        return Err("invalid framebuffer dimensions or stride");
    }
    let address = descriptor.address.addr() as u64;
    let span = descriptor
        .pitch
        .checked_mul(descriptor.height)
        .ok_or("framebuffer span overflow")?;
    let base = address
        .checked_sub(hhdm)
        .ok_or("framebuffer is outside the HHDM")?;
    address
        .checked_add(span - 1)
        .ok_or("framebuffer address overflow")?;
    let end = base
        .checked_add(span)
        .ok_or("framebuffer physical end overflow")?;

    for index in 0..map.count as usize {
        let region = map.region(index)?;
        if region.kind == 7
            && region.base <= base
            && region
                .base
                .checked_add(region.length)
                .is_some_and(|limit| limit >= end)
        {
            return Ok(Some(Framebuffer {
                address: address as usize,
                #[cfg(feature = "vm-test")]
                pages: {
                    use bnix_memory::FRAME_BYTES;
                    let start = base & !(FRAME_BYTES - 1);
                    let pages = end
                        .checked_next_multiple_of(FRAME_BYTES)
                        .filter(|&limit| {
                            start >= region.base
                                && region
                                    .base
                                    .checked_add(region.length)
                                    .is_some_and(|end| limit <= end)
                        })
                        .map(|limit| start..limit);
                    if let Some(ref pages) = pages {
                        // Even a reserved overlap can describe kernel or
                        // firmware storage. The new aperture must own its
                        // complete page envelope independently.
                        for other in 0..map.count as usize {
                            if other == index {
                                continue;
                            }
                            let entry = map.region(other)?;
                            let limit = entry
                                .base
                                .checked_add(entry.length)
                                .ok_or("invalid framebuffer memory map")?;
                            if entry.base < pages.end && pages.start < limit {
                                return Err("framebuffer page envelope overlaps another region");
                            }
                        }
                    }
                    pages
                },
                #[cfg(feature = "vm-test")]
                page_offset: base % bnix_memory::FRAME_BYTES,
                width: descriptor.width as usize,
                height: descriptor.height as usize,
                pitch: descriptor.pitch as usize,
                shifts,
            }));
        }
    }
    Err("framebuffer span is outside framebuffer memory")
}
