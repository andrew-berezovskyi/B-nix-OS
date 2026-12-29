//! Ordinary continuations own a 512-byte FXSAVE image and separate FS/GS.
//! Optional user instructions are fixed by the boot CPU's advertised ABI.

const CR0_EM_TS: u64 = (1 << 2) | (1 << 3);
const CR0_MP_NE: u64 = (1 << 1) | (1 << 5);
const CR4_OSFXSR_XMMEXCPT: u64 = (1 << 9) | (1 << 10);
const CR4_FSGSBASE: u64 = 1 << 16;
const CR4_OSXSAVE: u64 = 1 << 18;
const EFER_FFXSR: u64 = 1 << 14;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Controls {
    pub(crate) cr0: u64,
    pub(crate) cr4: u64,
    pub(crate) efer: u64,
}

impl Controls {
    /// Preserve unrelated CPU policy. In particular do not infer a wider
    /// context format even when this CPU supports XSAVE or additional ISA.
    pub(crate) fn legacy(self, fsgsbase: bool) -> Self {
        let cr4 = (self.cr4 & !(CR4_FSGSBASE | CR4_OSXSAVE)) | CR4_OSFXSR_XMMEXCPT;
        Self {
            cr0: (self.cr0 & !CR0_EM_TS) | CR0_MP_NE,
            cr4: if fsgsbase { cr4 | CR4_FSGSBASE } else { cr4 },
            efer: self.efer & !EFER_FFXSR,
        }
    }

    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn parked(self, fsgsbase: bool, selectors: [u16; 2], bases: [u64; 2]) -> bool {
        self == self.legacy(fsgsbase) && selectors == [0; 2] && bases == [0; 2]
    }
}

#[cfg(any(not(feature = "vm-test"), test))]
pub(crate) fn compatible(bsp_fsgsbase: bool, local_fsgsbase: bool) -> bool {
    !bsp_fsgsbase || local_fsgsbase
}

#[cfg(test)]
mod tests {
    use super::*;

    const INHERITED: Controls = Controls {
        cr0: (1 << 31) | (1 << 16) | CR0_EM_TS,
        cr4: (1 << 20) | (1 << 21) | CR4_OSXSAVE | CR4_FSGSBASE,
        efer: (1 << 11) | (1 << 10) | 1 | EFER_FFXSR,
    };

    #[test]
    fn secondary_uses_the_boot_feature_floor() {
        assert!(compatible(false, false));
        assert!(compatible(false, true));
        assert!(!compatible(true, false));
        assert!(compatible(true, true));
        for enabled in [true, false] {
            let state = INHERITED.legacy(enabled);
            assert_eq!(state.cr0, (1 << 31) | (1 << 16) | CR0_MP_NE);
            assert_eq!(
                state.cr4,
                (1 << 20)
                    | (1 << 21)
                    | CR4_OSFXSR_XMMEXCPT
                    | if enabled { CR4_FSGSBASE } else { 0 }
            );
            assert_eq!(state.efer, (1 << 11) | (1 << 10) | 1);
            assert!(state.parked(enabled, [0; 2], [0; 2]));
            assert!(!state.parked(!enabled, [0; 2], [0; 2]));
        }
    }

    #[test]
    fn every_owned_control_bit_and_both_tls_components_are_checked() {
        let state = INHERITED.legacy(false);
        let matches = |actual: Controls| actual.parked(false, [0; 2], [0; 2]);
        for bit in [1, 2, 3, 5] {
            assert!(!matches(Controls {
                cr0: state.cr0 ^ (1 << bit),
                ..state
            }));
        }
        for bit in [9, 10, 16, 18] {
            assert!(!matches(Controls {
                cr4: state.cr4 ^ (1 << bit),
                ..state
            }));
        }
        assert!(!matches(Controls {
            efer: state.efer | EFER_FFXSR,
            ..state
        }));
        assert!(!state.parked(false, [0x10, 0], [0, 0]));
        assert!(!state.parked(false, [0, 0x10], [0, 0]));
        assert!(!state.parked(false, [0, 0], [1, 0]));
        assert!(!state.parked(false, [0, 0], [0, 1]));
    }
}
