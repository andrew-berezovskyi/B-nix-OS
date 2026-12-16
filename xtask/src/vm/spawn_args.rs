use super::Result;

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing spawn-arguments frame baseline")?;
    let expected = format!(
        "BNIX_SPAWN_ARGS_OK children=1 argc=3 status=0 pid=3 pointers=3 limits=3 nul=1 frames={frames} restored={frames}"
    );
    if !exceptions.is_empty() || lines != ["bnix: archive spawn argv verified", &expected] {
        return Err("missing native shell output, argv bounds or failed admission cleanup".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_actual_cli_output_and_checked_rejections() {
        let output = "bnix: archive spawn argv verified";
        let report = "BNIX_SPAWN_ARGS_OK children=1 argc=3 status=0 pid=3 pointers=3 limits=3 nul=1 frames=5000 restored=5000";
        assert!(verdict(&[output, report], &[], Some(5000)).is_ok());
        assert!(verdict(&[report], &[], Some(5000)).is_err());
        assert!(verdict(&[output, report], &[], Some(5001)).is_err());
        let incomplete = report.replace("limits=3", "limits=2");
        assert!(verdict(&[output, &incomplete], &[], Some(5000)).is_err());
    }
}
