//! Portable candidate validation for classic x86 I/O APIC and ISA routing.
//!
//! ACPI 6.6 sections 5.2.12.2–5 and 5.2.12.8, .12 define the
//! fixed records and override flags used here. The ordinary MADT decoder
//! remains independent. A candidate or resolved route carries no authority
//! to access MMIO, program an interrupt vector, or enable interrupts.

use super::{InterruptController, Madt, next_record};

const PAGE_BYTES: u32 = 4096;
const MAX_CONTROLLERS: usize = 256; // The advertised controller ID is one byte.
const ISA_IRQS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IoApic {
    pub id: u8,
    pub address: u32,
    pub gsi_base: u32,
}

/// Identity and capacity read from an independently owned I/O APIC.
/// The maximum redirection entry is an inclusive, zero-based input number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservedIoApic {
    pub id: u8,
    pub address: u32,
    pub max_redirection_entry: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Polarity {
    ActiveHigh,
    ActiveLow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger {
    Edge,
    Level,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct IsaMapping {
    gsi: u32,
    polarity: Polarity,
    trigger: Trigger,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    RecordLength,
    Reserved,
    UnsupportedController,
    LocalApicAddress,
    IoApicAddress,
    DuplicateController,
    NoControllers,
    InvalidIsaSource,
    InvalidOverrideFlags,
    DuplicateOverride,
    ObservationCount,
    ObservationIdentity,
    DuplicateObservation,
    GsiOverflow,
    GsiOverlap,
    UnknownGsi,
}

/// A validated firmware description, still requiring independent observations.
#[derive(Debug)]
pub struct Candidate<'a> {
    madt: Madt<'a>,
    controller_count: usize,
    overrides: [Option<IsaMapping>; ISA_IRQS],
}

impl<'a> Candidate<'a> {
    /// Validate the fixed structures understood by the existing decoder.
    /// Unrelated record kinds are not used for routing. An I/O SAPIC
    /// description is refused because it can supersede classic I/O APIC data.
    pub fn validate(madt: Madt<'a>) -> Result<Self, Error> {
        validate_wire(madt)?;
        let lapic = madt.local_apic_address();
        if lapic == 0 || !lapic.is_multiple_of(u64::from(PAGE_BYTES)) {
            return Err(Error::LocalApicAddress);
        }
        let mut result = Self {
            madt,
            controller_count: 0,
            overrides: [None; ISA_IRQS],
        };
        for (index, record) in madt.records().enumerate() {
            match record {
                InterruptController::IoApic { id, address, .. } => {
                    if address == 0
                        || !address.is_multiple_of(PAGE_BYTES)
                        || u64::from(address) == lapic
                    {
                        return Err(Error::IoApicAddress);
                    }
                    // Records are bounded by the decoded MADT record budget.
                    // Compare only the preceding controllers and keep IDs
                    // and physical register pages unique.
                    if madt.records().take(index).any(|prior| {
                        matches!(prior, InterruptController::IoApic {
                            id: old_id, address: old_address, ..
                        } if old_id == id || old_address == address)
                    }) {
                        return Err(Error::DuplicateController);
                    }
                    result.controller_count += 1;
                }
                InterruptController::IrqOverride {
                    bus,
                    source,
                    gsi,
                    flags,
                } => {
                    if bus != 0 || usize::from(source) >= ISA_IRQS {
                        return Err(Error::InvalidIsaSource);
                    }
                    let mapping = isa_mapping(gsi, flags)?;
                    let slot = &mut result.overrides[usize::from(source)];
                    if slot.is_some() {
                        return Err(Error::DuplicateOverride);
                    }
                    *slot = Some(mapping);
                }
                InterruptController::Other(6) => return Err(Error::UnsupportedController),
                _ => {}
            }
        }
        if result.controller_count == 0 {
            return Err(Error::NoControllers);
        }
        Ok(result)
    }

    pub fn controllers(&self) -> impl Iterator<Item = IoApic> + '_ {
        self.madt.records().filter_map(|record| match record {
            InterruptController::IoApic {
                id,
                address,
                gsi_base,
            } => Some(IoApic {
                id,
                address,
                gsi_base,
            }),
            _ => None,
        })
    }

    /// Bind exactly one observed ID and physical address to every described
    /// controller. Controller ranges and every explicit ISA override must
    /// resolve before the result becomes available.
    pub fn bind_observations(&self, observed: &[ObservedIoApic]) -> Result<Routing, Error> {
        if observed.len() != self.controller_count {
            return Err(Error::ObservationCount);
        }
        let mut routing = Routing {
            windows: [None; MAX_CONTROLLERS],
            count: 0,
            overrides: self.overrides,
        };
        for observation in observed {
            let controller = self
                .controllers()
                .find(|controller| controller.id == observation.id)
                .filter(|controller| controller.address == observation.address)
                .ok_or(Error::ObservationIdentity)?;
            let end = controller
                .gsi_base
                .checked_add(u32::from(observation.max_redirection_entry))
                .ok_or(Error::GsiOverflow)?;
            let window = Window { controller, end };
            for prior in routing.windows[..routing.count].iter().flatten() {
                if prior.controller.id == controller.id {
                    return Err(Error::DuplicateObservation);
                }
                if controller.gsi_base <= prior.end && prior.controller.gsi_base <= end {
                    return Err(Error::GsiOverlap);
                }
            }
            // The unique one-byte controller IDs bound the number of windows.
            routing.windows[routing.count] = Some(window);
            routing.count += 1;
        }
        for mapping in self.overrides.iter().flatten() {
            routing.resolve_gsi(mapping.gsi)?;
        }
        Ok(routing)
    }
}

fn validate_wire(madt: Madt<'_>) -> Result<(), Error> {
    if madt.flags & !1 != 0 {
        return Err(Error::Reserved);
    }
    let mut remaining = madt.records;
    while !remaining.is_empty() {
        // Madt::parse already proved complete bounded records.
        let (decoded, rest) = next_record(remaining).expect("validated immutable MADT");
        let record = &remaining[..remaining.len() - rest.len()];
        let expected = match decoded {
            InterruptController::LocalApic { .. } => Some(8),
            InterruptController::IoApic { .. } | InterruptController::LocalApicAddress(_) => {
                Some(12)
            }
            InterruptController::IrqOverride { .. } => Some(10),
            InterruptController::LocalX2Apic { .. } => Some(16),
            _ => None,
        };
        if expected.is_some_and(|length| record.len() != length) {
            return Err(Error::RecordLength);
        }
        let reserved = match decoded {
            InterruptController::IoApic { .. } => record[3] != 0,
            InterruptController::LocalApicAddress(_) => record[2..4] != [0; 2],
            InterruptController::LocalX2Apic { flags, .. } => {
                record[2..4] != [0; 2] || reserved_cpu_flags(flags)
            }
            InterruptController::LocalApic { flags, .. } => reserved_cpu_flags(flags),
            _ => false,
        };
        if reserved {
            return Err(Error::Reserved);
        }
        remaining = rest;
    }
    Ok(())
}

fn reserved_cpu_flags(flags: u32) -> bool {
    flags & !3 != 0 || flags & 3 == 3
}

fn isa_mapping(gsi: u32, flags: u16) -> Result<IsaMapping, Error> {
    if flags & !0x0f != 0 {
        return Err(Error::InvalidOverrideFlags);
    }
    let polarity = match flags & 3 {
        0 | 1 => Polarity::ActiveHigh,
        3 => Polarity::ActiveLow,
        _ => return Err(Error::InvalidOverrideFlags),
    };
    let trigger = match (flags >> 2) & 3 {
        0 | 1 => Trigger::Edge,
        3 => Trigger::Level,
        _ => return Err(Error::InvalidOverrideFlags),
    };
    Ok(IsaMapping {
        gsi,
        polarity,
        trigger,
    })
}

#[derive(Clone, Copy, Debug)]
struct Window {
    controller: IoApic,
    end: u32,
}

/// A value-only routing map derived from a complete set of observations.
/// Interrupt sharing, MMIO ownership, handlers, vector allocation and
/// publication of live hardware routing remain the caller's responsibility.
#[derive(Debug)]
pub struct Routing {
    windows: [Option<Window>; MAX_CONTROLLERS],
    count: usize,
    overrides: [Option<IsaMapping>; ISA_IRQS],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GsiTarget {
    pub controller: IoApic,
    pub gsi: u32,
    pub input: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IsaTarget {
    pub source: u8,
    pub target: GsiTarget,
    pub polarity: Polarity,
    pub trigger: Trigger,
}

impl Routing {
    pub fn resolve_gsi(&self, gsi: u32) -> Result<GsiTarget, Error> {
        let window = self.windows[..self.count]
            .iter()
            .flatten()
            .find(|window| (window.controller.gsi_base..=window.end).contains(&gsi))
            .ok_or(Error::UnknownGsi)?;
        Ok(GsiTarget {
            controller: window.controller,
            gsi,
            input: u8::try_from(gsi - window.controller.gsi_base)
                .expect("validated maximum redirection entry"),
        })
    }

    /// Resolve the requested ISA input, honoring overrides. Multiple legacy
    /// source numbers may designate the same GSI (for example a PIT override
    /// can use the legacy cascade input). This lookup does not grant sharing.
    pub fn resolve_isa(&self, source: u8) -> Result<IsaTarget, Error> {
        let mapping = self
            .overrides
            .get(usize::from(source))
            .ok_or(Error::InvalidIsaSource)?
            .unwrap_or(IsaMapping {
                gsi: u32::from(source),
                polarity: Polarity::ActiveHigh,
                trigger: Trigger::Edge,
            });
        Ok(IsaTarget {
            source,
            target: self.resolve_gsi(mapping.gsi)?,
            polarity: mapping.polarity,
            trigger: mapping.trigger,
        })
    }
}
