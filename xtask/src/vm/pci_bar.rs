use super::Result;

const SUMMARY: &str = "BNIX_PCI_BAR_SIZING ";
const BAR: &str = "BNIX_PCI_BAR ";

pub(super) fn verdict(after_ready: &[&str], exceptions: &[&str], attached: bool) -> Result {
    if !exceptions.is_empty() {
        return Err("unexpected exception during BAR sizing".into());
    }
    let mut counts = [0u8; 2];
    let mut occupied = 0u8;
    let mut summary = None;
    for &line in after_ready {
        if let Some(summary_line) = line.strip_prefix(SUMMARY) {
            if summary.replace(summary_line).is_some() {
                return Err("duplicate BAR sizing summary".into());
            }
        } else if let Some(bar) = line.strip_prefix(BAR) {
            if summary.is_some() || !attached {
                return Err("unexpected BAR detail".into());
            }
            let (slot, wide) = decode(bar).ok_or("invalid BAR detail")?;
            let footprint = (if wide { 3 } else { 1 }) << slot;
            if occupied & footprint != 0 {
                return Err("overlapping BAR slots".into());
            }
            occupied |= footprint;
            counts[usize::from(wide)] += 1;
        }
    }
    let expected = if attached && occupied != 0 {
        format!(
            "bdf=00:06.0 memory32={} memory64={} restored=1",
            counts[0], counts[1]
        )
    } else if !attached {
        "target=absent".into()
    } else {
        return Err("present VirtIO endpoint reported no sized memory BARs".into());
    };
    if summary != Some(expected.as_str()) {
        return Err(format!("missing verified BAR sizing summary {expected:?}").into());
    }
    Ok(())
}

fn decode(line: &str) -> Option<(u8, bool)> {
    let mut fields = line.split_ascii_whitespace();
    let slot = fields.next()?.strip_prefix("slot=")?.parse::<u8>().ok()?;
    let wide = match fields.next()?.strip_prefix("width=")? {
        "32" => false,
        "64" => true,
        _ => return None,
    };
    let hex = fields.next()?.strip_prefix("base=")?;
    let base = u64::from_str_radix(hex, 16).ok()?;
    let bytes = fields.next()?.strip_prefix("bytes=")?.parse::<u64>().ok()?;
    let end = base.checked_add(bytes.checked_sub(1)?)?;
    if slot >= 6 - u8::from(wide)
        || fields.next().is_some()
        || !bytes.is_power_of_two()
        || base == 0
        || !base.is_multiple_of(bytes)
        || (!wide && end > u64::from(u32::MAX))
    {
        return None;
    }
    Some((slot, wide))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_verified_restore_and_disjoint_aligned_memory_bars() {
        let bar = "BNIX_PCI_BAR slot=4 width=64 base=0000000100000000 bytes=16384";
        let ok = "BNIX_PCI_BAR_SIZING bdf=00:06.0 memory32=0 memory64=1 restored=1";
        let absent = "BNIX_PCI_BAR_SIZING target=absent";
        assert!(verdict(&[bar, ok], &[], true).is_ok());
        assert!(verdict(&[absent], &[], false).is_ok());
        assert!(verdict(&[ok], &[], true).is_err());
        assert!(verdict(&[ok, bar], &[], true).is_err());
        assert!(verdict(&[bar, bar, ok], &[], true).is_err());
        assert!(verdict(&[bar, &ok.replace("restored=1", "restored=0")], &[], true).is_err());
        assert!(verdict(&[&bar.replace("bytes=16384", "bytes=0"), ok], &[], true).is_err());
    }
}
