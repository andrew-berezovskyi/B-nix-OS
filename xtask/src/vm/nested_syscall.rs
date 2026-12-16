use super::Result;

const PREFIX: &str = "BNIX_NESTED_SYSCALL_OK ";

pub(super) fn verdict(after_ready: &[&str], exceptions: &[&str], frames: Option<u64>) -> Result {
    let frames = frames
        .filter(|count| *count > 0)
        .ok_or("missing baseline frame count")?;
    let expected = format!(
        "{PREFIX}irq=2 cs=0x8 stack=rsp0 cr3=preserved if=masked ac=clear regs=preserved frames={frames} restored={frames}"
    );
    let mut markers = after_ready.iter().filter(|line| line.starts_with(PREFIX));
    if !exceptions.is_empty()
        || markers.next().copied() != Some(expected.as_str())
        || markers.next().is_some()
    {
        return Err("missing exact nested supervisor IRQ and frame recovery evidence".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_supervisor_irq_register_and_frame_evidence() {
        let ok = "BNIX_NESTED_SYSCALL_OK irq=2 cs=0x8 stack=rsp0 cr3=preserved if=masked ac=clear regs=preserved frames=42 restored=42";
        assert!(verdict(&[ok], &[], Some(42)).is_ok());
        assert!(verdict(&[ok], &[], Some(43)).is_err());
        assert!(verdict(&[ok, ok], &[], Some(42)).is_err());
        assert!(verdict(&[ok], &["BNIX_EXCEPTION vector=14"], Some(42)).is_err());
        assert!(verdict(&[&ok.replace("cs=0x8", "cs=0x23")], &[], Some(42)).is_err());
        assert!(verdict(&[&ok.replace("irq=2", "irq=1")], &[], Some(42)).is_err());
    }
}
