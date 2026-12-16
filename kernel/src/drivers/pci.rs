//! Read-only PCI configuration enumeration for the single-BSP q35 VM probe.

#[cfg(not(test))]
use core::arch::asm;

const ENABLE: u32 = 1 << 31;
const NO_VENDOR: u16 = 0xffff;
const MULTIFUNCTION: u8 = 1 << 7;
const CAPABILITY_LIST: u32 = 1 << 20;
const TARGET: Bdf = Bdf {
    bus: 0,
    device: 6,
    function: 0,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Bdf {
    bus: u8,
    device: u8,
    function: u8,
}

impl Bdf {
    fn selector(self, offset: u8) -> Option<u32> {
        if self.device >= 32 || self.function >= 8 || !offset.is_multiple_of(4) {
            return None;
        }
        Some(
            ENABLE
                | (u32::from(self.bus) << 16)
                | (u32::from(self.device) << 11)
                | (u32::from(self.function) << 8)
                | u32::from(offset),
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Endpoint {
    vendor: u16,
    device: u16,
    header: u8,
    capabilities: bool,
}

/// Visit every present function reachable directly on the root bus.
fn scan_root(mut read: impl FnMut(Bdf, u8) -> u32) -> Option<Endpoint> {
    let mut target = None;
    for device in 0..32 {
        let first = Bdf {
            bus: 0,
            device,
            function: 0,
        };
        let identity = read(first, 0);
        if identity as u16 == NO_VENDOR {
            continue;
        }
        let header = (read(first, 0x0c) >> 16) as u8;
        if first == TARGET {
            target = Some(Endpoint {
                vendor: identity as u16,
                device: (identity >> 16) as u16,
                header: header & !MULTIFUNCTION,
                capabilities: read(first, 4) & CAPABILITY_LIST != 0,
            });
        }
        if header & MULTIFUNCTION != 0 {
            for function in 1..8 {
                let address = Bdf { function, ..first };
                let identity = read(address, 0);
                if identity as u16 != NO_VENDOR {
                    // Read each present function's header without relying on
                    // the characteristics of another function in the slot.
                    let _ = read(address, 0x0c);
                }
            }
        }
    }
    target
}

#[cfg(not(test))]
struct Mechanism1 {
    prior_selector: u32,
}

#[cfg(not(test))]
impl Mechanism1 {
    const ADDRESS: u16 = 0xcf8;
    const DATA: u16 = 0xcfc;

    /// Claim the selector/data port pair on the only running CPU. The caller
    /// owns configuration mechanism 1 and keeps maskable interrupts disabled
    /// for the entire guard lifetime. Critical exception paths do not use PCI.
    unsafe fn claim() -> Self {
        // SAFETY: The caller ensures exclusive ownership at CPL0.
        let prior_selector = unsafe { Self::in32(Self::ADDRESS) };
        Self { prior_selector }
    }

    fn read(&mut self, address: Bdf, offset: u8) -> u32 {
        let selector = address
            .selector(offset)
            .expect("valid PCI BDF and dword offset");
        let value: u32;
        // SAFETY: This guard provides exclusive ownership at CPL0. Both
        // fixed ports are selected for one ordered dword read. Only the
        // selector is written; no device configuration register is changed.
        unsafe {
            asm!(
                "out dx, eax",
                "mov dx, {data}",
                "in eax, dx",
                data = const Self::DATA,
                inout("dx") Self::ADDRESS => _,
                inout("eax") selector => value,
                options(nomem, nostack, preserves_flags),
            );
        }
        value
    }

    unsafe fn in32(port: u16) -> u32 {
        let value;
        // SAFETY: The caller provides an owned PCI port and executes at CPL0.
        unsafe {
            asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags))
        };
        value
    }
}

#[cfg(not(test))]
impl Drop for Mechanism1 {
    fn drop(&mut self) {
        // SAFETY: The guard still owns CONFIG_ADDRESS and runs on the sole BSP
        // at CPL0. Restore the previous selector without writing CONFIG_DATA.
        unsafe {
            asm!(
                "out dx, eax",
                in("dx") Self::ADDRESS,
                in("eax") self.prior_selector,
                options(nomem, nostack, preserves_flags),
            );
        }
    }
}

/// Run only in the one-vCPU PCI VM profile after the common boot checks.
#[cfg(not(test))]
pub(crate) fn probe() {
    let rflags: u64;
    // SAFETY: The probe executes at CPL0 with a valid kernel stack.
    unsafe { asm!("pushfq", "pop {}", out(reg) rflags, options(preserves_flags)) };
    assert_eq!(rflags & (1 << 9), 0, "PCI probe requires masked interrupts");
    // SAFETY: Only the BSP is configured. IF is clear, and no other live
    // driver or exception path uses the selector/data port pair.
    let mut config = unsafe { Mechanism1::claim() };
    let endpoint = scan_root(|address, offset| config.read(address, offset));
    drop(config);
    match endpoint {
        Some(endpoint) => crate::arch::serial::line(format_args!(
            "BNIX_PCI_BOOTSTRAP bdf=00:06.0 vendor={:04x} device={:04x} header={:02x} caps={}",
            endpoint.vendor,
            endpoint.device,
            endpoint.header,
            u8::from(endpoint.capabilities)
        )),
        None => crate::arch::serial::line(format_args!("BNIX_PCI_BOOTSTRAP target=absent")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_mechanism_one_addresses_and_rejects_unaligned_offsets() {
        assert_eq!(TARGET.selector(0x0c), Some(0x8000_300c));
        assert_eq!(
            Bdf {
                bus: 0xab,
                device: 31,
                function: 7
            }
            .selector(0xfc),
            Some(0x80ab_fffc)
        );
        assert_eq!(TARGET.selector(0xff), None);
        assert_eq!(
            Bdf {
                device: 32,
                ..TARGET
            }
            .selector(0),
            None
        );
        assert_eq!(
            Bdf {
                function: 8,
                ..TARGET
            }
            .selector(0),
            None
        );
    }

    #[test]
    fn recognizes_present_target_and_expands_only_multifunction_slots() {
        let mut reads = vec![];
        let result = scan_root(|bdf, offset| {
            reads.push((bdf.device, bdf.function, offset));
            match (bdf.device, bdf.function, offset) {
                (6, 0, 0) => 0x1042_1af4,
                (6, 0, 0x0c) => 0,
                (6, 0, 4) => CAPABILITY_LIST,
                (31, 0, 0) => 0x2918_8086,
                (31, 0, 0x0c) => u32::from(MULTIFUNCTION) << 16,
                (31, 2, 0) => 0x2922_8086,
                (31, 2, 0x0c) => 0,
                _ => u32::MAX,
            }
        });
        assert_eq!(
            result,
            Some(Endpoint {
                vendor: 0x1af4,
                device: 0x1042,
                header: 0,
                capabilities: true
            })
        );
        assert_eq!(reads.len(), 43);
        assert!(
            !reads
                .iter()
                .any(|&(device, function, _)| device == 6 && function != 0)
        );
        assert!(reads.contains(&(31, 2, 0x0c)));
    }

    #[test]
    fn reports_absence_without_reading_nonexistent_headers() {
        let mut count = 0;
        assert_eq!(
            scan_root(|_, offset| {
                assert_eq!(offset, 0);
                count += 1;
                u32::MAX
            }),
            None
        );
        assert_eq!(count, 32);
    }
}
