use super::Result;

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing native sleep frame baseline")?;
    let ["BNIX_SLEEP_BAD_RETURN rejected=1", result] = lines else {
        return Err("missing noncanonical-return rejection or native sleep verdict".into());
    };
    let prefix = "BNIX_SLEEP_OK calls=2 invalid=6 idle_ticks=";
    let suffix = format!(" resumed=2 frames={frames} restored={frames}");
    let counts = result
        .strip_prefix(prefix)
        .and_then(|body| body.strip_suffix(&suffix))
        .and_then(|body| body.split_once(" peer_progress="))
        .and_then(|(ticks, progress)| {
            Some((ticks.parse::<u64>().ok()?, progress.parse::<u64>().ok()?))
        });
    if !exceptions.is_empty() || !counts.is_some_and(|(ticks, progress)| ticks > 0 && progress > 0)
    {
        return Err("missing idle PIT ticks, sibling progress or exact sleep cleanup".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_bad_return_rejection_and_live_idle_and_peer_evidence() {
        let bad_return = "BNIX_SLEEP_BAD_RETURN rejected=1";
        let good = "BNIX_SLEEP_OK calls=2 invalid=6 idle_ticks=16 peer_progress=431 resumed=2 frames=5000 restored=5000";
        assert!(verdict(&[bad_return, good], &[], Some(5000)).is_ok());
        assert!(verdict(&[good], &[], Some(5000)).is_err());
        assert!(verdict(&[bad_return, good], &["unexpected fault"], Some(5000)).is_err());
        for bad in [
            good.replace("idle_ticks=16", "idle_ticks=0"),
            good.replace("peer_progress=431", "peer_progress=0"),
            good.replace("restored=5000", "restored=4999"),
        ] {
            assert!(verdict(&[bad_return, &bad], &[], Some(5000)).is_err());
        }
    }
}
