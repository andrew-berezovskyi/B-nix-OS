//! Ordinary boot must retire every AP timer before the parked handoff.
//! This checks the aggregate boot report. CPU identity remains the registry's job.

use super::Result;

pub(super) fn verdict(log: &str, cpus: u8, authority: bool) -> Result {
    let aps = cpus.checked_sub(1).ok_or("invalid CPU count")?;
    let timer = if aps == 0 {
        format!("BNIX_AP_TIMER_OWNER_SKIP cpus={cpus} aps=0 reason=no-ap")
    } else if !authority {
        format!("BNIX_AP_TIMER_OWNER_SKIP cpus={cpus} aps={aps} reason=authority-unavailable")
    } else {
        format!(
            "BNIX_AP_TIMER_OWNER_OK cpus={cpus} aps={aps} generation=3 deliveries={aps} eois={aps} frames=guarded lvt=masked if=masked routes=unchanged"
        )
    };
    let handoff = (aps > 0 && authority).then(|| {
        format!(
            "BNIX_AP_PARKED_HANDOFF_OK cpus={cpus} aps={aps} generation=4 acknowledged={aps} irq=masked user_owners=1"
        )
    });

    let rearm = handoff.as_ref().map(|_| {
        format!(
            "BNIX_AP_TIMER_REARM_OK cpus={cpus} aps={aps} generation=4 deliveries={aps} eois={aps} frames=guarded lvt=masked if=masked routes=unchanged"
        )
    });
    // Consume all marker families in serial order. A second, malformed or
    // contradictory report must not be hidden by a matching first line.
    let mut evidence = log.lines().filter(|line| {
        line.contains("BNIX_AP_TIMER_OWNER")
            || line.contains("BNIX_AP_TIMER_REARM")
            || line.contains("BNIX_AP_PARKED_HANDOFF")
    });
    if evidence.next() != Some(timer.as_str())
        || evidence.next() != rearm.as_deref()
        || evidence.next() != handoff.as_deref()
        || evidence.next().is_some()
    {
        return Err(format!(
            "expected ordered AP timer, rearm and handoff: {timer:?}, {rearm:?}, {handoff:?}"
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMER: &str = "BNIX_AP_TIMER_OWNER_OK cpus=4 aps=3 generation=3 deliveries=3 eois=3 frames=guarded lvt=masked if=masked routes=unchanged";
    const REARM: &str = "BNIX_AP_TIMER_REARM_OK cpus=4 aps=3 generation=4 deliveries=3 eois=3 frames=guarded lvt=masked if=masked routes=unchanged";
    const HANDOFF: &str = "BNIX_AP_PARKED_HANDOFF_OK cpus=4 aps=3 generation=4 acknowledged=3 irq=masked user_owners=1";

    #[test]
    fn all_parked_aps_acknowledge_after_timer_retirement() {
        for (cpus, aps) in [(2, 1), (4, 3), (8, 7)] {
            let timer = format!(
                "BNIX_AP_TIMER_OWNER_OK cpus={cpus} aps={aps} generation=3 deliveries={aps} eois={aps} frames=guarded lvt=masked if=masked routes=unchanged"
            );
            let handoff = format!(
                "BNIX_AP_PARKED_HANDOFF_OK cpus={cpus} aps={aps} generation=4 acknowledged={aps} irq=masked user_owners=1"
            );
            let rearm = format!(
                "BNIX_AP_TIMER_REARM_OK cpus={cpus} aps={aps} generation=4 deliveries={aps} eois={aps} frames=guarded lvt=masked if=masked routes=unchanged"
            );
            let serial = format!("{timer}\r\nother diagnostic\r\n{rearm}\r\n{handoff}\r\n");
            verdict(&serial, cpus, true).unwrap();
            assert!(verdict(&serial, cpus, false).is_err());
        }
    }

    #[test]
    fn reject_incomplete_or_out_of_order_generations() {
        for log in [
            TIMER.to_owned(),
            HANDOFF.to_owned(),
            format!("{TIMER}\n{HANDOFF}"),
            format!("{HANDOFF}\n{REARM}\n{TIMER}"),
            format!("{TIMER}\n{HANDOFF}\n{REARM}"),
            format!("{TIMER}\n{TIMER}\n{REARM}\n{HANDOFF}"),
            format!("{TIMER}\n{REARM}\n{REARM}\n{HANDOFF}"),
            format!("{TIMER}\n{REARM}\n{HANDOFF}\n{HANDOFF}"),
            format!("{TIMER}\n{REARM}\n{HANDOFF}\nBNIX_AP_TIMER_OWNER_UNAVAILABLE"),
            format!("{TIMER}\n{REARM}\n{HANDOFF}\nBNIX_AP_PARKED_HANDOFF_FAILED"),
            format!(
                "{}\n{REARM}\n{HANDOFF}",
                TIMER.replace("deliveries=3", "deliveries=2")
            ),
            format!("{}\n{REARM}\n{HANDOFF}", TIMER.replace("eois=3", "eois=2")),
            format!("{TIMER}\n{REARM}\n{HANDOFF} trailing"),
        ] {
            assert!(verdict(&log, 4, true).is_err(), "{log}");
        }
        for (field, wrong) in [
            ("cpus=4", "cpus=8"),
            ("aps=3", "aps=2"),
            ("generation=4", "generation=3"),
            ("acknowledged=3", "acknowledged=2"),
            ("irq=masked", "irq=enabled"),
            ("user_owners=1", "user_owners=2"),
        ] {
            let log = format!("{TIMER}\n{REARM}\n{}", HANDOFF.replace(field, wrong));
            assert!(verdict(&log, 4, true).is_err(), "{log}");
        }
    }

    #[test]
    fn rearm_requires_a_second_complete_hardware_receipt() {
        for (field, wrong) in [
            ("generation=4", "generation=3"),
            ("deliveries=3", "deliveries=2"),
            ("eois=3", "eois=4"),
            ("if=masked", "if=enabled"),
            ("lvt=masked", "lvt=armed"),
        ] {
            let log = format!("{TIMER}\n{}\n{HANDOFF}", REARM.replace(field, wrong));
            assert!(verdict(&log, 4, true).is_err(), "{log}");
        }
        for field in REARM.split_whitespace().skip(1) {
            let log = format!("{TIMER}\n{}\n{HANDOFF}", REARM.replace(field, "invalid"));
            assert!(verdict(&log, 4, true).is_err(), "{log}");
        }
    }

    #[test]
    fn absent_ap_or_authority_must_skip_without_a_handoff() {
        let single = "BNIX_AP_TIMER_OWNER_SKIP cpus=1 aps=0 reason=no-ap";
        let refused = "BNIX_AP_TIMER_OWNER_SKIP cpus=4 aps=3 reason=authority-unavailable";
        for (log, cpus, authority) in [(single, 1, true), (single, 1, false), (refused, 4, false)] {
            verdict(log, cpus, authority).unwrap();
            for extra in [REARM, HANDOFF, "BNIX_AP_PARKED_HANDOFF_SKIP", log] {
                assert!(verdict(&format!("{log}\n{extra}"), cpus, authority).is_err());
            }
        }
        assert!(verdict("", 1, true).is_err());
        assert!(verdict(refused, 4, true).is_err());
        assert!(verdict(single, 0, true).is_err());
    }
}
