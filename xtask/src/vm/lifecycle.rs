use super::Result;

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing lifecycle frame baseline")?;
    let [fault] = exceptions else {
        return Err("lifecycle must contain exactly one child fault".into());
    };
    let result = format!(
        "BNIX_LIFECYCLE_OK live=4 reaped=4 fault=6 adopted=1 denied=2 duplicate=2 replacement=5 parent_progress=1 frames={frames} restored={frames}"
    );
    if !fault.starts_with("BNIX_EXCEPTION vector=6 error=0x0 ")
        || !fault.split_whitespace().any(|field| field == "cs=0x23")
        || lines != [*fault, result.as_str()]
    {
        return Err(
            "missing parent-only reap, user fault containment or exact frame recovery".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_foreign_faults_lost_frames_and_unproven_parent_progress() {
        let fault = "BNIX_EXCEPTION vector=6 error=0x0 rip=0x40001f cs=0x23";
        let result = "BNIX_LIFECYCLE_OK live=4 reaped=4 fault=6 adopted=1 denied=2 duplicate=2 replacement=5 parent_progress=1 frames=5000 restored=5000";
        assert!(verdict(&[fault, result], &[fault], Some(5000)).is_ok());
        assert!(verdict(&[fault, result], &[fault], Some(4999)).is_err());
        let blocked_parent = result.replace("parent_progress=1", "parent_progress=0");
        assert!(verdict(&[fault, &blocked_parent], &[fault], Some(5000)).is_err());
        let supervisor = fault.replace("cs=0x23", "cs=0x8");
        assert!(verdict(&[&supervisor, result], &[&supervisor], Some(5000)).is_err());
    }
}
