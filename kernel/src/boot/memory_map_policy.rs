//! MMIO admission policy for the pinned Limine memory-map ABI.

pub(super) const LIMINE_MEMORY_RESERVED: u64 = 1;

pub(crate) fn permits(region_base: u64, region_end: u64, kind: u64, page: u64, end: u64) -> bool {
    region_base >= end || region_end <= page || kind == LIMINE_MEMORY_RESERVED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reserved_can_overlap_hardware_aperture() {
        assert!(permits(0x1800, 0x3000, 1, 0x2000, 0x3000));
        for kind in [0, 2, 3, 4, 5, 6, 7, 8, u64::MAX] {
            assert!(!permits(0x1800, 0x3000, kind, 0x2000, 0x3000));
            assert!(!permits(0x2800, 0x4000, kind, 0x2000, 0x3000));
            assert!(permits(0x1000, 0x2000, kind, 0x2000, 0x3000));
            assert!(permits(0x3000, 0x4000, kind, 0x2000, 0x3000));
        }
    }
}
