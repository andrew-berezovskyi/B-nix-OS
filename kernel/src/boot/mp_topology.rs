pub(crate) const MAX_CPUS: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Count,
    UnsupportedMode,
    InvalidId,
    DuplicateId,
    MissingBsp,
}

/// Validate the bounded xAPIC topology and return the BSP's enumeration slot.
pub(crate) fn bsp_slot(flags: u32, bsp: u32, ids: &[u32]) -> Result<usize, Error> {
    if ids.is_empty() || ids.len() > MAX_CPUS {
        return Err(Error::Count);
    }
    if flags != 0 {
        return Err(Error::UnsupportedMode);
    }
    for (slot, &id) in ids.iter().enumerate() {
        if id >= u32::from(u8::MAX) {
            return Err(Error::InvalidId);
        }
        if ids[..slot].contains(&id) {
            return Err(Error::DuplicateId);
        }
    }
    ids.iter()
        .position(|&id| id == bsp)
        .ok_or(Error::MissingBsp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bsp_without_reordering_hardware_ids() {
        assert_eq!(bsp_slot(0, 0, &[0]), Ok(0));
        assert_eq!(bsp_slot(0, 34, &[9, 34, 2, 67]), Ok(1));
        assert_eq!(bsp_slot(0, 7, &[0, 1, 2, 3, 4, 5, 6, 7]), Ok(7));
    }

    #[test]
    fn rejects_invalid_topology() {
        assert_eq!(bsp_slot(0, 0, &[]), Err(Error::Count));
        assert_eq!(bsp_slot(0, 0, &[0; MAX_CPUS + 1]), Err(Error::Count));
        assert_eq!(bsp_slot(1, 0, &[0]), Err(Error::UnsupportedMode));
        assert_eq!(bsp_slot(0, 0, &[0, 255]), Err(Error::InvalidId));
        assert_eq!(bsp_slot(0, 0, &[0, 256]), Err(Error::InvalidId));
        assert_eq!(bsp_slot(0, 0, &[0, 0]), Err(Error::DuplicateId));
        assert_eq!(bsp_slot(0, 0, &[1, 2]), Err(Error::MissingBsp));
    }
}
