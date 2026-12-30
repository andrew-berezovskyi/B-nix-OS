//! Ordinary boot must retire every AP timer before the parked handoff.
//! These Q35 fixtures use a dense topology with BSP 0 and first AP 1.

use super::Result;

pub(super) fn verdict(log: &str, cpus: u8, authority: bool) -> Result {
    let aps = cpus.checked_sub(1).ok_or("invalid CPU count")?;
    // A complete but late handoff must not authorize earlier userspace.
    if log
        .lines()
        .skip_while(|line| {
            !line.starts_with("BNIX_USER_PROTECTIONS ")
                && !line.starts_with("BNIX_INITRAMFS_READY ")
                && *line != "init: native userspace started"
                && *line != super::READY
        })
        .any(|line| {
            line.starts_with("BNIX_AP_TIMER_")
                || line.starts_with("BNIX_AP_PARKED_HANDOFF")
                || line.starts_with("BNIX_AP_DIRECTED_WAKE")
                || line.starts_with("BNIX_AP_REPEAT_WAKE")
                || line.starts_with("BNIX_AP_ALIAS_WITHDRAW")
        })
    {
        return Err("AP handoff occurred after the boot boundary".into());
    }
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
    let mut wakes = log.lines().filter(|line| {
        line.contains("BNIX_AP_DIRECTED_WAKE")
            || line.contains("BNIX_AP_REPEAT_WAKE")
            || line.contains("BNIX_AP_ALIAS_WITHDRAW")
    });
    if let Some(handoff) = handoff {
        let registry = format!(
            "BNIX_CPU_REGISTRY_OK cpus={cpus} bsp_slot=0 registered={cpus} ap_rsp0={aps} native_owners=1"
        );
        let expected = format!(
            "BNIX_AP_DIRECTED_WAKE_OK cpus={cpus} aps={aps} generation=5 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded lvt=masked if=masked routes=unchanged user_owners=1"
        );
        let repeat = format!(
            "BNIX_AP_REPEAT_WAKE_OK cpus={cpus} aps={aps} generation=6 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded idle=sti-hlt-cli watchdog=masked if=masked joined=1 routes=unchanged user_owners=1"
        );
        let withdrawal = format!(
            "BNIX_AP_ALIAS_WITHDRAW_OK cpus={cpus} aps={aps} target_slot=1 target_lapic=1 generations=7,8 commands=2 irq_frames=2 eois=2 invlpg=2 acknowledged=2 root=kernel aliases=heap-direct idle=sti-hlt-cli lvt=masked irq=masked user_owners=1"
        );
        // A withdrawn direct alias must belong to the initialized heap.
        // Reject an otherwise complete wake sequence before LAPIC admission.
        let lapic = format!(
            "BNIX_LAPIC_AUTHORITY cpus={cpus} base=0xfee00000 mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement={cpus} routes=unchanged"
        );
        let mut owners = log.lines().filter(|line| {
            line.contains("BNIX_CPU_REGISTRY")
                || line.contains("BNIX_HEAP_READY")
                || line.contains("BNIX_LAPIC_AUTHORITY")
                || line.contains("BNIX_AP_TIMER_OWNER")
        });
        let mut lines = log.lines();
        if owners.next() != Some(registry.as_str())
            || owners.next() != Some("BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144")
            || owners.next() != Some(lapic.as_str())
            || owners.next() != Some(timer.as_str())
            || owners.next().is_some()
            || !lines.by_ref().any(|line| line == handoff)
            || lines.next() != Some(expected.as_str())
            || lines.next() != Some(repeat.as_str())
            || lines.next() != Some(withdrawal.as_str())
            || wakes.next() != Some(expected.as_str())
            || wakes.next() != Some(repeat.as_str())
            || wakes.next() != Some(withdrawal.as_str())
        {
            return Err("missing ordered directed AP wake or alias withdrawal".into());
        }
    }
    if wakes.next().is_some() {
        return Err("unexpected or duplicate AP wake or alias withdrawal".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMER: &str = "BNIX_AP_TIMER_OWNER_OK cpus=4 aps=3 generation=3 deliveries=3 eois=3 frames=guarded lvt=masked if=masked routes=unchanged";
    const REARM: &str = "BNIX_AP_TIMER_REARM_OK cpus=4 aps=3 generation=4 deliveries=3 eois=3 frames=guarded lvt=masked if=masked routes=unchanged";
    const HANDOFF: &str = "BNIX_AP_PARKED_HANDOFF_OK cpus=4 aps=3 generation=4 acknowledged=3 irq=masked user_owners=1";
    const WAKE: &str = "BNIX_AP_DIRECTED_WAKE_OK cpus=4 aps=3 generation=5 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded lvt=masked if=masked routes=unchanged user_owners=1";
    const REPEAT: &str = "BNIX_AP_REPEAT_WAKE_OK cpus=4 aps=3 generation=6 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded idle=sti-hlt-cli watchdog=masked if=masked joined=1 routes=unchanged user_owners=1";
    const WITHDRAW: &str = "BNIX_AP_ALIAS_WITHDRAW_OK cpus=4 aps=3 target_slot=1 target_lapic=1 generations=7,8 commands=2 irq_frames=2 eois=2 invlpg=2 acknowledged=2 root=kernel aliases=heap-direct idle=sti-hlt-cli lvt=masked irq=masked user_owners=1";
    const REGISTRY: &str = concat!(
        "BNIX_CPU_REGISTRY_OK cpus=4 bsp_slot=0 registered=4 ap_rsp0=3 native_owners=1\n",
        "BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144\n",
        "BNIX_LAPIC_AUTHORITY cpus=4 base=0xfee00000 mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement=4 routes=unchanged"
    );

    #[test]
    fn even_a_complete_wake_chain_must_precede_init() {
        let chain =
            format!("{REGISTRY}\n{TIMER}\n{REARM}\n{HANDOFF}\n{WAKE}\n{REPEAT}\n{WITHDRAW}");
        for boundary in [
            "BNIX_USER_PROTECTIONS smep=1 smap=1",
            "BNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx",
            "init: native userspace started",
            super::super::READY,
        ] {
            verdict(&format!("{chain}\n{boundary}"), 4, true).unwrap();
            assert!(verdict(&format!("{boundary}\n{chain}"), 4, true).is_err());
        }
    }

    #[test]
    fn watchdog_sample_never_replaces_or_coexists_with_a_joined_repeat() {
        let prefix = format!("{REGISTRY}\n{TIMER}\n{REARM}\n{HANDOFF}\n{WAKE}");
        assert!(verdict(&format!("{prefix}\n{REPEAT}\n{WITHDRAW}"), 4, true).is_ok());
        for observed in [0, 1] {
            let failure = format!(
                "BNIX_AP_REPEAT_WAKE_FAILURE generation=6 target_slot=1 watchdog_eoi_observed={observed}"
            );
            assert!(verdict(&format!("{prefix}\n{failure}"), 4, true).is_err());
            assert!(
                verdict(
                    &format!("{prefix}\n{REPEAT}\n{WITHDRAW}\n{failure}"),
                    4,
                    true
                )
                .is_err()
            );
        }
    }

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
            let registry = format!(
                "BNIX_CPU_REGISTRY_OK cpus={cpus} bsp_slot=0 registered={cpus} ap_rsp0={aps} native_owners=1\r\nBNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144\r\nBNIX_LAPIC_AUTHORITY cpus={cpus} base=0xfee00000 mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement={cpus} routes=unchanged"
            );
            let wake = format!(
                "BNIX_AP_DIRECTED_WAKE_OK cpus={cpus} aps={aps} generation=5 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded lvt=masked if=masked routes=unchanged user_owners=1"
            );
            let repeat = format!(
                "BNIX_AP_REPEAT_WAKE_OK cpus={cpus} aps={aps} generation=6 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded idle=sti-hlt-cli watchdog=masked if=masked joined=1 routes=unchanged user_owners=1"
            );
            let withdrawal = format!(
                "BNIX_AP_ALIAS_WITHDRAW_OK cpus={cpus} aps={aps} target_slot=1 target_lapic=1 generations=7,8 commands=2 irq_frames=2 eois=2 invlpg=2 acknowledged=2 root=kernel aliases=heap-direct idle=sti-hlt-cli lvt=masked irq=masked user_owners=1"
            );
            let serial = format!(
                "{registry}\r\n{timer}\r\nother diagnostic\r\n{rearm}\r\n{handoff}\r\n{wake}\r\n{repeat}\r\n{withdrawal}\r\n"
            );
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
            assert!(
                verdict(
                    &format!("{REGISTRY}\n{log}\n{WAKE}\n{REPEAT}\n{WITHDRAW}"),
                    4,
                    true
                )
                .is_err(),
                "{log}"
            );
        }
        for (field, wrong) in [
            ("cpus=4", "cpus=8"),
            ("aps=3", "aps=2"),
            ("generation=4", "generation=3"),
            ("acknowledged=3", "acknowledged=2"),
            ("irq=masked", "irq=enabled"),
            ("user_owners=1", "user_owners=2"),
        ] {
            let log = format!(
                "{REGISTRY}\n{TIMER}\n{REARM}\n{}\n{WAKE}\n{REPEAT}\n{WITHDRAW}",
                HANDOFF.replace(field, wrong)
            );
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
            let log = format!(
                "{REGISTRY}\n{TIMER}\n{}\n{HANDOFF}\n{WAKE}\n{REPEAT}\n{WITHDRAW}",
                REARM.replace(field, wrong)
            );
            assert!(verdict(&log, 4, true).is_err(), "{log}");
        }
        for field in REARM.split_whitespace().skip(1) {
            let log = format!(
                "{REGISTRY}\n{TIMER}\n{}\n{HANDOFF}\n{WAKE}\n{REPEAT}\n{WITHDRAW}",
                REARM.replace(field, "invalid")
            );
            assert!(verdict(&log, 4, true).is_err(), "{log}");
        }
    }

    #[test]
    fn wake_is_unique_directed_and_requires_the_parked_owner() {
        let prefix = format!("{REGISTRY}\n{TIMER}\n{REARM}\n{HANDOFF}");
        let valid = format!("{prefix}\n{WAKE}\n{REPEAT}\n{WITHDRAW}");
        verdict(&valid, 4, true).unwrap();
        for wrong in [
            format!("{prefix}\n{WAKE}"),
            format!("{prefix}\n{REPEAT}\n{WITHDRAW}"),
            format!("{prefix}\n{REPEAT}\n{WAKE}"),
            format!("{prefix}\n{WAKE}\ninterposed\n{REPEAT}\n{WITHDRAW}"),
            format!("{valid}\n{REPEAT}"),
            format!("{valid}\n{REPEAT}\n{WITHDRAW}"),
            format!("{valid}\nBNIX_AP_REPEAT_WAKE_FAILED"),
            prefix,
            format!("{WAKE}\n{valid}"),
            format!("{valid}\nBNIX_AP_DIRECTED_WAKE_FAILED"),
            format!("{TIMER}\n{REGISTRY}\n{REARM}\n{HANDOFF}\n{WAKE}\n{REPEAT}\n{WITHDRAW}"),
            format!("{REGISTRY}\n{TIMER}\n{REARM}\n{WAKE}\n{HANDOFF}\n{REPEAT}\n{WITHDRAW}"),
            valid.replace("bsp_slot=0", "bsp_slot=1"),
            valid.replace("target_slot=1", "target_slot=0"),
            valid.replace("target_lapic=1", "target_lapic=2"),
        ] {
            assert!(verdict(&wrong, 4, true).is_err());
        }
        for field in WAKE.split_whitespace() {
            let bad = WAKE.replace(field, "invalid");
            assert!(verdict(&valid.replace(WAKE, &bad), 4, true).is_err());
        }
        for field in REPEAT.split_whitespace() {
            let bad = REPEAT.replace(field, "invalid");
            assert!(verdict(&valid.replace(REPEAT, &bad), 4, true).is_err());
        }
    }

    #[test]
    fn both_alias_invalidations_must_join_on_the_same_peer_before_the_protection_report() {
        let chain = format!("{REGISTRY}\n{TIMER}\n{REARM}\n{HANDOFF}\n{WAKE}\n{REPEAT}");
        let good = format!("{chain}\n{WITHDRAW}");
        verdict(&good, 4, true).unwrap();
        let (registry, prerequisites) = REGISTRY.split_once('\n').unwrap();
        let (heap, authority) = prerequisites.split_once('\n').unwrap();
        for bad in [
            chain.clone(),
            good.replace(heap, ""),
            good.replace(authority, ""),
            format!("{}\n{prerequisites}", good.replace(REGISTRY, registry)),
            format!("{chain}\ninterposed\n{WITHDRAW}"),
            format!("{chain}\nBNIX_USER_PROTECTIONS smep=1 smap=1\n{WITHDRAW}"),
            format!("{WITHDRAW}\n{chain}"),
            format!("{good}\n{WITHDRAW}"),
            format!("{good}\nBNIX_AP_ALIAS_WITHDRAW_FAILURE"),
            format!("BNIX_USER_PROTECTIONS smep=1 smap=1\n{good}"),
        ] {
            assert!(verdict(&bad, 4, true).is_err(), "{bad}");
        }
        for field in WITHDRAW.split_whitespace() {
            let bad = WITHDRAW.replace(field, "invalid");
            assert!(verdict(&format!("{chain}\n{bad}"), 4, true).is_err());
        }
    }

    #[test]
    fn absent_ap_or_authority_must_skip_without_a_handoff() {
        let single = "BNIX_AP_TIMER_OWNER_SKIP cpus=1 aps=0 reason=no-ap";
        let refused = "BNIX_AP_TIMER_OWNER_SKIP cpus=4 aps=3 reason=authority-unavailable";
        for (log, cpus, authority) in [(single, 1, true), (single, 1, false), (refused, 4, false)] {
            verdict(log, cpus, authority).unwrap();
            for extra in [
                REARM,
                HANDOFF,
                WAKE,
                REPEAT,
                WITHDRAW,
                "BNIX_AP_PARKED_HANDOFF_SKIP",
                log,
            ] {
                assert!(verdict(&format!("{log}\n{extra}"), cpus, authority).is_err());
            }
        }
        assert!(verdict("", 1, true).is_err());
        assert!(verdict(refused, 4, true).is_err());
        assert!(verdict(single, 0, true).is_err());
    }
}
