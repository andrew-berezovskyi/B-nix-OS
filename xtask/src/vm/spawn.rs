use super::Result;

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing native spawn frame baseline")?;
    let expected = format!(
        "BNIX_SPAWN_OK children=2 missing=1 malformed=3 invalid=1 full=1 unsupported=1 statuses=2,0 pids=3,4 frames={frames} restored={frames}"
    );
    if !exceptions.is_empty()
        || lines
            != [
                "usage: shell -c COMMAND",
                "init: native userspace started",
                &expected,
            ]
    {
        return Err("missing separate ELF child output, exact statuses or spawn rollback".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_both_native_children_and_exact_frame_recovery() {
        let shell = "usage: shell -c COMMAND";
        let init = "init: native userspace started";
        let result = "BNIX_SPAWN_OK children=2 missing=1 malformed=3 invalid=1 full=1 unsupported=1 statuses=2,0 pids=3,4 frames=5000 restored=5000";
        assert!(verdict(&[shell, init, result], &[], Some(5000)).is_ok());
        assert!(verdict(&[init, result], &[], Some(5000)).is_err());
        assert!(verdict(&[init, shell, result], &[], Some(5000)).is_err());
        assert!(verdict(&[shell, init, result], &[], Some(4999)).is_err());
    }
}
