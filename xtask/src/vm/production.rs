use std::fs::{self, File};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use super::{Profile, READY, Result, TIMEOUT, copy_vars, image, qemu};

pub(crate) fn smoke() -> Result {
    let iso = image(Profile::Normal)?;
    for cpu in ["qemu64", "max"] {
        boot_case(&iso, cpu)?;
    }
    Ok(())
}

fn boot_case(iso: &Path, cpu: &str) -> Result {
    let output = Profile::Normal.output();
    let id = format!("production-{cpu}");
    let vars = copy_vars(&output, &id)?;
    let serial_path = output.join(format!("{id}.serial.log"));
    let stderr_path = output.join(format!("{id}.qemu.log"));
    let mut guest = qemu(iso, &vars, 256, 1, true, cpu)
        .args(["-serial", "stdio"])
        .stdin(Stdio::null())
        .stdout(File::create(&serial_path)?)
        .stderr(File::create(&stderr_path)?)
        .spawn()?;
    let started = Instant::now();
    let result = (|| {
        loop {
            let bytes = fs::read(&serial_path)?;
            let log = String::from_utf8_lossy(&bytes);
            if log.contains("BNIX_PANIC") || log.contains("BNIX_EXCEPTION ") {
                return Err("fatal diagnostic during production boot".into());
            }
            if let Some(status) = guest.try_wait()? {
                return Err(
                    format!("production guest exited before stop request ({status})").into(),
                );
            }
            if log.lines().any(|line| line == READY) {
                return ready_verdict(&log, cpu == "max");
            }
            if started.elapsed() >= TIMEOUT {
                return Err(format!("missing production readiness after {TIMEOUT:?}").into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    })();
    let _ = guest.kill();
    guest.wait()?;
    let report = format!(
        "{} {id} host stopped the guest {:.2?}\n",
        if result.is_ok() { "PASS" } else { "FAIL" },
        started.elapsed()
    );
    fs::write(output.join(format!("{id}.result.txt")), &report)?;
    print!("{report}");
    result.map_err(|error: Box<dyn std::error::Error>| {
        format!("{id}: {error}; see {}", serial_path.display()).into()
    })
}

fn ready_verdict(log: &str, expect_smap: bool) -> Result {
    let lines: Vec<_> = log.lines().collect();
    let scheduler = lines.iter().position(|line| {
        line.strip_prefix("BNIX_BOOT_SCHEDULER tasks=2 preemptions=")
            .and_then(|value| value.strip_suffix(" frames=restored"))
            .is_some_and(|count| count.parse::<u64>().is_ok_and(|count| count > 0))
    });
    let output = lines
        .iter()
        .position(|&line| line == "init: native userspace started");
    let child = lines
        .iter()
        .position(|&line| line == "bnix: init supervised native shell");
    let reaped = lines
        .iter()
        .position(|&line| line == "init: native child reaped");
    let lifecycle = lines
        .iter()
        .position(|&line| line == "BNIX_BOOT_LIFECYCLE spawned=1 reaped=1");
    let init_exit = lines
        .iter()
        .position(|&line| line == "BNIX_INIT_READY abi=1 exit=0 frames=restored");
    let ready = lines.iter().position(|&line| line == READY);
    if expect_smap && !lines.contains(&"BNIX_USER_PROTECTIONS smep=1 smap=1") {
        return Err("missing SMEP and SMAP on the max CPU".into());
    }
    if ![
        output, child, reaped, lifecycle, scheduler, init_exit, ready,
    ]
    .into_iter()
    .collect::<Option<Vec<_>>>()
    .is_some_and(|markers| markers.windows(2).all(|pair| pair[0] < pair[1]))
    {
        return Err("missing ordered production init, scheduler and boot evidence".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_ready_requires_native_output_and_scheduler_marker() {
        let boot = "BNIX_USER_PROTECTIONS smep=1 smap=1\ninit: native userspace started\nbnix: init supervised native shell\ninit: native child reaped\nBNIX_BOOT_LIFECYCLE spawned=1 reaped=1\nBNIX_BOOT_SCHEDULER tasks=2 preemptions=1 frames=restored\nBNIX_INIT_READY abi=1 exit=0 frames=restored\nBNIX_BOOT_OK\n";
        assert!(ready_verdict(boot, true).is_ok());
        assert!(ready_verdict(&boot.replace("smep=1", "smep=0"), true).is_err());
        assert!(ready_verdict(&boot.replace("BNIX_BOOT_SCHEDULER", "other"), true).is_err());
        assert!(ready_verdict(&boot.replace("native userspace started", "skipped"), true).is_err());
        assert!(ready_verdict(&boot.replace("native child reaped", "skipped"), true).is_err());
        assert!(ready_verdict(&boot.replace("preemptions=1", "preemptions=0"), true).is_err());
    }
}
