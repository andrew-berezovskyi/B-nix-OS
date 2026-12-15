use core::arch::asm;
use core::arch::x86_64::__cpuid;

pub struct Features {
    pub physical_bits: u8,
    pub virtual_bits: u8,
    pub sse2: bool,
    pub xsave: bool,
}

pub fn detect() -> Result<Features, &'static str> {
    // SAFETY: CPUID is defined on x86-64, and each optional leaf is checked before use.
    let (extended, basic, address) = unsafe {
        if __cpuid(0).eax < 1 || __cpuid(0x8000_0000).eax < 0x8000_0008 {
            return Err("missing CPUID feature leaves");
        }
        (__cpuid(0x8000_0001), __cpuid(1), __cpuid(0x8000_0008))
    };
    const LONG_MODE_AND_NX: u32 = (1 << 29) | (1 << 20);
    if extended.edx & LONG_MODE_AND_NX != LONG_MODE_AND_NX {
        return Err("CPU must support long mode and NX");
    }

    let cr4: u64;
    // SAFETY: Reading CR4 at CPL0 does not change processor state.
    unsafe { asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags)) };
    let physical_bits = address.eax as u8;
    let virtual_bits = (address.eax >> 8) as u8;
    if !(32..=52).contains(&physical_bits) || virtual_bits < 48 || cr4 & (1 << 12) != 0 {
        return Err("unsupported physical width or paging mode");
    }

    Ok(Features {
        physical_bits,
        virtual_bits,
        sse2: basic.edx & (1 << 26) != 0,
        xsave: basic.ecx & (1 << 26) != 0,
    })
}
