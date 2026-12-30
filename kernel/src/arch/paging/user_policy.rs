//! The optional supervisor protections required by one ordinary boot.
//! Keep per-CPU feature availability distinct from the active control bits.

pub(crate) const PGE: u64 = 1 << 7;
pub(crate) const PCIDE: u64 = 1 << 17;
const SMEP: u64 = 1 << 20;
const SMAP: u64 = 1 << 21;
const IF_AC: u64 = (1 << 9) | (1 << 18);

/// Independent of the optional SMEP/SMAP policy. Native dispatch relies
/// on a plain CR3 reload dropping all local translations for the old root.
#[cfg(any(test, not(feature = "vm-test")))]
pub(crate) fn flushes_on_root_switch(cr4: u64) -> bool {
    cr4 & (PGE | PCIDE) == 0
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Policy {
    pub(crate) smep: bool,
    pub(crate) smap: bool,
}

impl Policy {
    pub(crate) const fn from_leaf7(ebx: u32) -> Self {
        Self {
            smep: ebx & (1 << 7) != 0,
            smap: ebx & (1 << 20) != 0,
        }
    }

    pub(crate) fn active(cr4: u64) -> Self {
        Self {
            smep: cr4 & SMEP != 0,
            smap: cr4 & SMAP != 0,
        }
    }

    /// Never request an unadvertised bit or clear a stronger inherited one.
    /// An AP with optional extra support follows the BSP's user-visible floor.
    pub(crate) fn target(self, available: Self, current: u64) -> Option<u64> {
        if (self.smep && !available.smep) || (self.smap && !available.smap) {
            return None;
        }
        let target = current | if self.smep { SMEP } else { 0 } | if self.smap { SMAP } else { 0 };
        (Self::active(target) == self).then_some(target)
    }

    pub(crate) fn confirms(self, cr4: u64, flags: u64, write_nx: bool) -> bool {
        write_nx && flags & IF_AC == 0 && Self::active(cr4) == self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KERNEL: u64 = (1 << 9) | (1 << 10) | (1 << 16);
    const NEITHER: Policy = Policy::from_leaf7(0);
    const BOTH: Policy = Policy::from_leaf7((1 << 7) | (1 << 20));

    #[test]
    fn each_optional_feature_is_independent_and_preserves_existing_controls() {
        for (leaf, bits, smep, smap) in [
            (0, 0, false, false),
            (1 << 7, SMEP, true, false),
            (1 << 20, SMAP, false, true),
            ((1 << 7) | (1 << 20), SMEP | SMAP, true, true),
        ] {
            let requested = Policy::from_leaf7(leaf);
            assert_eq!(requested, Policy { smep, smap });
            assert_eq!(requested.target(requested, KERNEL), Some(KERNEL | bits));
            assert_eq!(requested.target(BOTH, KERNEL | bits), Some(KERNEL | bits));
            assert!(requested.confirms(KERNEL | bits, 2, true));
        }
    }

    #[test]
    fn a_secondary_cannot_silently_weaken_the_boot_policy_or_its_own() {
        assert_eq!(BOTH.target(NEITHER, KERNEL), None);
        assert_eq!(BOTH.target(Policy::from_leaf7(1 << 7), KERNEL), None);
        assert_eq!(BOTH.target(Policy::from_leaf7(1 << 20), KERNEL), None);
        assert_eq!(NEITHER.target(BOTH, KERNEL), Some(KERNEL));
        assert_eq!(NEITHER.target(BOTH, KERNEL | SMAP), None);
        assert_eq!(NEITHER.target(BOTH, KERNEL | SMEP), None);
    }

    #[test]
    fn optional_protections_cannot_attest_translation_retirement() {
        for controls in [KERNEL, KERNEL | SMEP, KERNEL | SMAP, KERNEL | SMEP | SMAP] {
            let policy = Policy::active(controls);
            assert!(flushes_on_root_switch(controls));
            for retained in [1 << 7, 1 << 17, (1 << 7) | (1 << 17)] {
                let changed = controls | retained;
                assert!(policy.confirms(changed, 2, true));
                assert!(!flushes_on_root_switch(changed));
            }
        }
    }

    #[test]
    fn readback_requires_masked_irqs_closed_user_access_and_write_nx_policy() {
        let active = KERNEL | SMEP | SMAP;
        assert!(!BOTH.confirms(active, 1 << 9, true));
        assert!(!BOTH.confirms(active, 1 << 18, true));
        assert!(!BOTH.confirms(active, 0, false));
        assert!(!BOTH.confirms(active & !SMEP, 0, true));
        assert!(!BOTH.confirms(active & !SMAP, 0, true));
        assert!(!NEITHER.confirms(KERNEL, 1 << 18, true));
    }
}
