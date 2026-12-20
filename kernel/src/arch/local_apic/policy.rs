//! Pure IA32_APIC_BASE and observational agreement checks.

const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
const ENABLE: u64 = 1 << 11;
const BSP: u64 = 1 << 8;

pub(super) fn decode_base(msr: u64, physical_bits: u8, bsp: bool) -> Result<u64, &'static str> {
    if !(32..=52).contains(&physical_bits) {
        return Err("xAPIC physical width unsupported");
    }
    let physical = msr & ADDRESS;
    let expected = ENABLE | if bsp { BSP } else { 0 };
    if msr & !ADDRESS != expected || physical == 0 || physical + 4096 > 1_u64 << physical_bits {
        return Err("unexpected xAPIC base or processor mode");
    }
    Ok(physical)
}

pub(super) fn complete_agreement(mapped: u64, madt: u64, mask: usize, cpus: usize) -> bool {
    mapped != 0
        && mapped == madt
        && (1..usize::BITS as usize).contains(&cpus)
        && mask == (1_usize << cpus) - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_local_apic_requires_enabled_exact_cpu_mode_and_physical_width() {
        let base = 0xfee0_0000;
        assert_eq!(decode_base(base | ENABLE | BSP, 36, true), Ok(base));
        assert_eq!(decode_base(base | ENABLE, 32, false), Ok(base));
        for msr in [
            base | BSP,
            base | ENABLE | BSP | 1 << 10,
            base | ENABLE,
            base | ENABLE | BSP | 1,
            base | ENABLE | BSP | 1 << 63,
            ENABLE | BSP,
            (1 << 36) | ENABLE | BSP,
        ] {
            assert!(decode_base(msr, 36, true).is_err());
        }
        assert!(decode_base(base | ENABLE | BSP, 36, false).is_err());
        assert!(decode_base(base | ENABLE, 31, false).is_err());
        assert!(decode_base(base | ENABLE, 53, false).is_err());
        assert_eq!(
            decode_base(0xffff_f000 | ENABLE, 32, false),
            Ok(0xffff_f000)
        );
    }

    #[test]
    fn authority_requires_the_exact_mapped_address_and_every_cpu() {
        let base = 0xfee0_0000;
        assert!(complete_agreement(base, base, 1, 1));
        assert!(complete_agreement(base, base, 0xff, 8));
        assert!(!complete_agreement(base, base, 0b1011, 4));
        assert!(!complete_agreement(base, base, 0b1_1111, 4));
        assert!(!complete_agreement(base, base + 4096, 15, 4));
        assert!(!complete_agreement(0, 0, 1, 1));
        assert!(!complete_agreement(base, base, 0, 0));
        assert!(!complete_agreement(
            base,
            base,
            usize::MAX,
            usize::BITS as usize
        ));
    }
}
