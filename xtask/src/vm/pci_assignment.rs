use std::ops::Range;

use super::{Result, pci_hotplug};

const READY: &str = "BNIX_PCI_HOTPLUG_READY ";
const WINDOW: &str = "BNIX_PCI_HOTPLUG_WINDOW ";
const BAR: &str = "BNIX_PCI_HOTPLUG_ASSIGN ";
const SUMMARY: &str = "BNIX_PCI_HOTPLUG_ASSIGNED ";

pub(super) fn verdict(after_ready: &[&str], exceptions: &[&str], open: bool) -> Result {
    if !exceptions.is_empty() {
        return Err("unexpected exception while assigning hotplug BARs".into());
    }
    let mut lines = after_ready
        .iter()
        .copied()
        .filter(|line| {
            [READY, WINDOW, BAR, SUMMARY]
                .iter()
                .any(|prefix| line.starts_with(prefix))
        })
        .peekable();
    // Pinned q35 reserves the full 1 MiB aperture in the positive fixture.
    let mut windows = [None, None];
    while let Some(detail) = lines.peek().and_then(|line| line.strip_prefix(WINDOW)) {
        lines.next();
        let (kind, range) = detail.split_once(' ').ok_or("missing bridge range")?;
        let index = match kind {
            "kind=memory" => 0,
            "kind=prefetch" => 1,
            _ => return Err("unexpected bridge window type".into()),
        };
        let extent = decode_range(range).ok_or("invalid bridge window extent")?;
        if windows[index].replace(extent).is_some() {
            return Err("duplicate bridge window".into());
        }
    }
    let (_, target) = pci_hotplug::ready_target(lines.next()).ok_or("missing hotplug readiness")?;
    let mut assignments = [None, None];
    for line in lines.by_ref() {
        if let Some(detail) = line.strip_prefix(BAR) {
            let (mapping, range) = detail
                .split_once(" base=")
                .ok_or("missing assigned BAR base")?;
            let index = match mapping {
                "slot=1 width=32" => 0,
                "slot=4 width=64" => 1,
                _ => return Err("unexpected fixture BAR".into()),
            };
            let extent = decode_range_without_prefix(range).ok_or("invalid assigned BAR extent")?;
            if assignments[index].replace(extent).is_some() {
                return Err("duplicate assigned BAR".into());
            }
        } else if let Some(summary) = line.strip_prefix(SUMMARY) {
            let expected = if open {
                for (index, size) in [4096, 16384].into_iter().enumerate() {
                    let window = windows[index]
                        .as_ref()
                        .ok_or("missing fixture bridge window")?;
                    let assigned = assignments[index]
                        .as_ref()
                        .ok_or("missing fixture BAR assignment")?;
                    if window.end - window.start != 1024 * 1024
                        || assigned.end - assigned.start != size
                        || !assigned.start.is_multiple_of(size)
                        || assigned.start < window.start
                        || assigned.end > window.end
                        || (index == 0 && assigned.end > 1 << 32)
                        || (index == 1 && assigned.start < 1 << 32)
                    {
                        return Err("assigned BAR is outside its approved aperture".into());
                    }
                }
                format!("bdf={target} bars=2 restored=1 decode=0")
            } else {
                if windows[0].is_some() || assignments.iter().any(Option::is_some) {
                    return Err("closed non-prefetchable window allowed assignment".into());
                }
                format!("bdf={target} rejected=window restored=1 decode=0")
            };
            if summary == expected && lines.next().is_none() {
                return Ok(());
            }
            return Err(format!("missing exact PCI assignment result {expected:?}").into());
        } else {
            return Err("unexpected PCI bridge or readiness marker".into());
        }
    }
    Err("missing PCI assignment summary".into())
}

fn decode_range(fields: &str) -> Option<Range<u64>> {
    decode_range_without_prefix(fields.strip_prefix("base=")?)
}

fn decode_range_without_prefix(fields: &str) -> Option<Range<u64>> {
    let (base, end) = fields.split_once(" end=")?;
    let base = u64::from_str_radix(base, 16).ok()?;
    let end = u64::from_str_radix(end, 16).ok()?;
    (base < end).then_some(base..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_firmware_windows_before_ready_and_checks_bar_restoration() {
        let low = "BNIX_PCI_HOTPLUG_WINDOW kind=memory base=0000000081000000 end=0000000081100000";
        let high =
            "BNIX_PCI_HOTPLUG_WINDOW kind=prefetch base=000000c000000000 end=000000c000100000";
        let ready = "BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus=01 target=01:00.0";
        let first =
            "BNIX_PCI_HOTPLUG_ASSIGN slot=1 width=32 base=0000000081000000 end=0000000081001000";
        let second =
            "BNIX_PCI_HOTPLUG_ASSIGN slot=4 width=64 base=000000c000000000 end=000000c000004000";
        let done = "BNIX_PCI_HOTPLUG_ASSIGNED bdf=01:00.0 bars=2 restored=1 decode=0";
        let refused = "BNIX_PCI_HOTPLUG_ASSIGNED bdf=01:00.0 rejected=window restored=1 decode=0";
        assert!(verdict(&[low, high, ready, first, second, done], &[], true).is_ok());
        assert!(verdict(&[ready, low, high, first, second, done], &[], true).is_err());
        assert!(
            verdict(
                &[
                    low,
                    high,
                    ready,
                    first,
                    second,
                    &done.replace("restored=1", "restored=0")
                ],
                &[],
                true
            )
            .is_err()
        );
        assert!(verdict(&[high, ready, refused], &[], false).is_ok());
        assert!(verdict(&[high, ready, first, refused], &[], false).is_err());
    }
}
