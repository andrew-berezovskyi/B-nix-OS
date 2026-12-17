use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use super::{Profile, READY, Result, TIMEOUT, copy_vars, image, qemu_machine};

const BLOCKED: &str = "BNIX_BOOT_SESSION_READY console=blocked";
const IPC_DELIVERED: &str = "BNIX_BOOT_IPC delivered=1 bytes=13";
const IPC_READY: &str = "shell: init channel ready";
const ECHO: &str = "tty-ok";
const HELP: &str = "commands: help, echo TEXT, cat PATH, exit [STATUS]";
const MOTD: &str = "B-nix OS archive file ready";
const MISSING: &str = "cat: open failed";
const COMMANDS: [(&str, &[u8]); 5] = [
    (BLOCKED, b"echo tty-ok\r\n"),
    (ECHO, b"help\r\n"),
    (HELP, b"cat /etc/motd\r"),
    (MOTD, b"cat /missing\r"),
    (MISSING, b"exit 23\r"),
];

pub(crate) fn smoke() -> Result {
    let iso = image(Profile::Normal)?;
    for cpu in ["qemu64", "max"] {
        boot_case(&iso, cpu, None)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Inventory {
    Bridge,
    Default,
    NoHypervisor,
    UnsupportedHost,
}

pub(crate) fn pci_inventory() -> Result {
    let iso = image(Profile::Normal)?;
    for (cpu, case) in [
        ("qemu64", Inventory::Bridge),
        ("max", Inventory::Default),
        ("qemu64,hypervisor=off", Inventory::NoHypervisor),
        ("qemu64", Inventory::UnsupportedHost),
    ] {
        boot_case(&iso, cpu, Some(case))?;
    }
    Ok(())
}

fn boot_case(iso: &Path, cpu: &str, inventory: Option<Inventory>) -> Result {
    let output = Profile::Normal.output();
    let id = match inventory {
        Some(Inventory::Bridge) => "pci-inventory-bridge".to_owned(),
        Some(Inventory::Default) => "pci-inventory-default".to_owned(),
        Some(Inventory::NoHypervisor) => "pci-inventory-no-hypervisor".to_owned(),
        Some(Inventory::UnsupportedHost) => "pci-inventory-unsupported-host".to_owned(),
        None => format!("production-{cpu}"),
    };
    let vars = copy_vars(&output, &id)?;
    let serial_path = output.join(format!("{id}.serial.log"));
    let stderr_path = output.join(format!("{id}.qemu.log"));
    let machine = if matches!(inventory, Some(Inventory::UnsupportedHost)) {
        "pc"
    } else {
        "q35"
    };
    let mut qemu = qemu_machine(machine, iso, &vars, 256, 1, true, cpu);
    if matches!(inventory, Some(Inventory::Bridge)) {
        qemu.args([
            "-device",
            "pcie-root-port,id=storage-port,bus=pcie.0,addr=0x6,slot=6,chassis=6",
            "-device",
            "virtio-scsi-pci,bus=storage-port,id=storage-probe,addr=0x0,disable-legacy=on",
        ]);
    }
    let mut guest = qemu
        .args(["-serial", "stdio"])
        .stdin(Stdio::piped())
        .stdout(File::create(&serial_path)?)
        .stderr(File::create(&stderr_path)?)
        .spawn()?;
    let started = Instant::now();
    let result = (|| {
        let mut input = guest
            .stdin
            .take()
            .ok_or("missing production serial input")?;
        let mut sent = 0;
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
            if let Some((required, command)) = COMMANDS.get(sent) {
                if log.lines().any(|line| line == *required) {
                    input.write_all(command)?;
                    input.flush()?;
                    sent += 1;
                }
            }
            if log.lines().any(|line| line == READY) {
                if sent != COMMANDS.len() {
                    return Err("production guest completed before all CLI input".into());
                }
                ready_verdict(&log, cpu == "max")?;
                if let Some(case) = inventory {
                    verify_inventory(case, &log)?;
                }
                return Ok(());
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

fn verify_inventory(case: Inventory, log: &str) -> Result {
    const AHCI: &str = "BNIX_PCI_STORAGE bdf=00:1f.2 vendor=8086 device=2922 class=01 subclass=06 interface=01 revision=02";
    const SCSI: &str = "BNIX_PCI_STORAGE bdf=01:00.0 vendor=1af4 device=1048 class=01 subclass=00 interface=00 revision=01";
    const BRIDGE: &str =
        "BNIX_PCI_INVENTORY outcome=ready buses=2 storage=2 config_writes=0 selector_restored=1";
    const DEFAULT: &str =
        "BNIX_PCI_INVENTORY outcome=ready buses=1 storage=1 config_writes=0 selector_restored=1";
    const UNSUPPORTED_CPU: &str =
        "BNIX_PCI_INVENTORY outcome=skipped reason=unsupported-cpu config_writes=0";
    const UNSUPPORTED_HOST: &str = "BNIX_PCI_INVENTORY outcome=skipped reason=unsupported-host config_writes=0 selector_restored=1";
    let expected: &[&str] = match case {
        Inventory::Bridge => &[AHCI, SCSI, BRIDGE],
        Inventory::Default => &[AHCI, DEFAULT],
        Inventory::NoHypervisor => &[UNSUPPORTED_CPU],
        Inventory::UnsupportedHost => &[UNSUPPORTED_HOST],
    };
    let (before, after) = log
        .split_once("BNIX_METADATA ")
        .ok_or("missing boot metadata after storage inventory")?;
    let evidence = |line: &str| {
        line.starts_with("BNIX_PCI_INVENTORY ") || line.starts_with("BNIX_PCI_STORAGE ")
    };
    if before
        .lines()
        .filter(|line| evidence(line))
        .eq(expected.iter().copied())
        && !after.lines().any(evidence)
    {
        return Ok(());
    }
    Err(format!("missing ordered ordinary PCI evidence {expected:?}").into())
}

fn ready_verdict(log: &str, expect_smap: bool) -> Result {
    let lines: Vec<_> = log.lines().collect();
    let scheduler = lines.iter().position(|line| {
        line.strip_prefix("BNIX_BOOT_SCHEDULER tasks=2 preemptions=")
            .and_then(|value| value.strip_suffix(" frames=restored"))
            .is_some_and(|count| count.parse::<u64>().is_ok())
    });
    let output = lines
        .iter()
        .position(|&line| line == "init: native userspace started");
    let prompt = lines.iter().position(|&line| line == "bnix> ");
    let ipc_delivered = lines.iter().position(|&line| line == IPC_DELIVERED);
    let ipc_ready = lines.iter().position(|&line| line == IPC_READY);
    let blocked = lines.iter().position(|&line| line == BLOCKED);
    let echoed = lines.iter().position(|&line| line == ECHO);
    let help = lines.iter().position(|&line| line == HELP);
    let file = lines.iter().position(|&line| line == MOTD);
    let missing = lines.iter().position(|&line| line == MISSING);
    let reaped = lines
        .iter()
        .position(|&line| line == "init: native child reaped status=23");
    let lifecycle = lines
        .iter()
        .position(|&line| line == "BNIX_BOOT_LIFECYCLE spawned=1 reaped=1");
    let waited = lines
        .iter()
        .position(|&line| line == "BNIX_BOOT_WAIT parked=1");
    let byte_count: usize = COMMANDS.iter().map(|(_, bytes)| bytes.len()).sum();
    let console_prefix =
        format!("BNIX_BOOT_CONSOLE reads={byte_count} bytes={byte_count} idle_ticks=");
    let console = lines.iter().position(|line| {
        line.strip_prefix(&console_prefix)
            .is_some_and(|ticks| ticks.parse::<u64>().is_ok_and(|ticks| ticks > 0))
    });
    let init_exit = lines
        .iter()
        .position(|&line| line == "BNIX_INIT_READY abi=1 exit=0 frames=restored");
    let ready = lines.iter().position(|&line| line == READY);
    if expect_smap && !lines.contains(&"BNIX_USER_PROTECTIONS smep=1 smap=1") {
        return Err("missing SMEP and SMAP on the max CPU".into());
    }
    if ![
        output,
        ipc_delivered,
        ipc_ready,
        prompt,
        blocked,
        echoed,
        help,
        file,
        missing,
        reaped,
        lifecycle,
        scheduler,
        init_exit,
        ready,
    ]
    .into_iter()
    .collect::<Option<Vec<_>>>()
    .is_some_and(|markers| markers.windows(2).all(|pair| pair[0] < pair[1]))
    {
        return Err("missing ordered production init, scheduler and boot evidence".into());
    }
    if !matches!((reaped, console, waited, init_exit), (Some(reaped), Some(console), Some(waited), Some(exit)) if reaped < console && console < exit && reaped < waited && waited < exit)
    {
        return Err("missing complete UART reads and idle ticks".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_ready_requires_native_output_and_scheduler_marker() {
        let boot = "BNIX_USER_PROTECTIONS smep=1 smap=1\ninit: native userspace started\nBNIX_BOOT_IPC delivered=1 bytes=13\nshell: init channel ready\nbnix> \nBNIX_BOOT_SESSION_READY console=blocked\ntty-ok\ncommands: help, echo TEXT, cat PATH, exit [STATUS]\nB-nix OS archive file ready\ncat: open failed\ninit: native child reaped status=23\nBNIX_BOOT_CONSOLE reads=54 bytes=54 idle_ticks=10\nBNIX_BOOT_LIFECYCLE spawned=1 reaped=1\nBNIX_BOOT_WAIT parked=1\nBNIX_BOOT_SCHEDULER tasks=2 preemptions=1 frames=restored\nBNIX_INIT_READY abi=1 exit=0 frames=restored\nBNIX_BOOT_OK\n";
        assert!(ready_verdict(boot, true).is_ok());
        assert!(ready_verdict(&boot.replace("smep=1", "smep=0"), true).is_err());
        assert!(ready_verdict(&boot.replace("BNIX_BOOT_SCHEDULER", "other"), true).is_err());
        assert!(ready_verdict(&boot.replace("native userspace started", "skipped"), true).is_err());
        assert!(ready_verdict(&boot.replace("native child reaped", "skipped"), true).is_err());
        assert!(ready_verdict(&boot.replace("preemptions=1", "preemptions=0"), true).is_ok());
        assert!(
            ready_verdict(&boot.replace("preemptions=1", "preemptions=unknown"), true).is_err()
        );
        assert!(ready_verdict(&boot.replace(BLOCKED, "missing"), true).is_err());
        assert!(ready_verdict(&boot.replace("status=23", "status=0"), true).is_err());
        assert!(ready_verdict(&boot.replace("bytes=54", "bytes=53"), true).is_err());
        assert!(ready_verdict(&boot.replace("idle_ticks=10", "idle_ticks=0"), true).is_err());
        assert!(ready_verdict(&boot.replace("parked=1", "parked=0"), true).is_err());
        assert!(ready_verdict(&boot.replace(IPC_DELIVERED, "missing"), true).is_err());
        assert!(ready_verdict(&boot.replace(IPC_READY, "missing"), true).is_err());
    }
}
