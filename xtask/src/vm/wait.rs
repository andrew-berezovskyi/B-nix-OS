use super::Result;

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing blocking-wait frame baseline")?;
    let [fault] = exceptions else {
        return Err("blocking wait must observe one child fault".into());
    };
    let result = format!(
        "BNIX_WAIT_OK parked=2 completed=2 invalid=1 foreign=1 duplicate=1 unsupported=1 fault=6 parent_exit=0 frames={frames} restored={frames}"
    );
    if !fault.starts_with("BNIX_EXCEPTION vector=6 error=0x0 ")
        || !fault.split_whitespace().any(|field| field == "cs=0x23")
        || lines != [*fault, result.as_str()]
    {
        return Err("missing native wait completion, fault isolation or frame recovery".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_blocking_and_foreign_duplicate_rejection() {
        let fault = "BNIX_EXCEPTION vector=6 error=0x0 rip=0x400046 cs=0x23";
        let result = "BNIX_WAIT_OK parked=2 completed=2 invalid=1 foreign=1 duplicate=1 unsupported=1 fault=6 parent_exit=0 frames=5000 restored=5000";
        assert!(verdict(&[fault, result], &[fault], Some(5000)).is_ok());
        for missing in ["parked=2", "foreign=1", "duplicate=1", "restored=5000"] {
            let invalid = result.replace(missing, "missed=0");
            assert!(verdict(&[fault, &invalid], &[fault], Some(5000)).is_err());
        }
    }
}
