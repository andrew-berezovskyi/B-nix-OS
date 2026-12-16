use super::Result;

pub(super) fn deadline_verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing deadline frame baseline")?;
    let [result] = lines else {
        return Err("expected one timer deadline result".into());
    };
    let prefix = "BNIX_DEADLINE_OK slept=5 early_checks=4 peer_slices=5 peer_progress=";
    let suffix = format!(" resumed=1 frames={frames} restored={frames}");
    let progressed = result
        .strip_prefix(prefix)
        .and_then(|details| details.strip_suffix(&suffix))
        .and_then(|count| count.parse::<u64>().ok())
        .is_some_and(|count| count != 0);
    if !exceptions.is_empty() || !progressed {
        return Err("missing deadline wake, independent peer progress or frame recovery".into());
    }
    Ok(())
}

pub(super) fn idle_verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing idle-wake frame baseline")?;
    let expected = format!(
        "BNIX_IDLE_WAKE_OK blocked=2 idle_ticks=5 early_checks=4 resumed=2 frames={frames} restored={frames}"
    );
    if !exceptions.is_empty() || lines != [expected.as_str()] {
        return Err("missing supervisor idle wake, resumed tasks or frame recovery".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadline_requires_actual_peer_progress_and_exact_cleanup() {
        let reported = "BNIX_DEADLINE_OK slept=5 early_checks=4 peer_slices=5 peer_progress=52 resumed=1 frames=5000 restored=5000";
        assert!(deadline_verdict(&[reported], &[], Some(5000)).is_ok());
        assert!(deadline_verdict(&[reported], &[], Some(5001)).is_err());
        let zero_progress = reported.replace("progress=52", "progress=0");
        assert!(deadline_verdict(&[&zero_progress], &[], Some(5000)).is_err());
    }

    #[test]
    fn idle_requires_the_real_deadline_and_two_resumed_tasks() {
        let reported = "BNIX_IDLE_WAKE_OK blocked=2 idle_ticks=5 early_checks=4 resumed=2 frames=5000 restored=5000";
        assert!(idle_verdict(&[reported], &[], Some(5000)).is_ok());
        let early = reported.replace("idle_ticks=5", "idle_ticks=1");
        assert!(idle_verdict(&[&early], &[], Some(5000)).is_err());
        assert!(idle_verdict(&[reported], &["unexpected exception"], Some(5000)).is_err());
    }
}
