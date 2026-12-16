use super::Result;

pub(super) fn verdict(lines: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|&count| count != 0)
        .ok_or("missing IPC frame baseline")?;
    let expected = format!(
        "BNIX_IPC_OK parked=2 delivered=2 full=1 short=1 foreign=1 invalid=4 broken=1 peer_progress=1 frames={frames} restored={frames}"
    );
    if !exceptions.is_empty() || lines != [expected.as_str()] {
        return Err("missing authorized IPC delivery, rejection, peer close or cleanup".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_verdict_requires_peer_close_and_resource_recovery() {
        let good = "BNIX_IPC_OK parked=2 delivered=2 full=1 short=1 foreign=1 invalid=4 broken=1 peer_progress=1 frames=5000 restored=5000";
        assert!(verdict(&[good], &[], Some(5000)).is_ok());
        let missing_close = good.replace("broken=1", "broken=0");
        assert!(verdict(&[&missing_close], &[], Some(5000)).is_err());
        assert!(verdict(&[good], &[], Some(5001)).is_err());
    }
}
