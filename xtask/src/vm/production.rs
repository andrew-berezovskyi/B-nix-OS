use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use super::{
    Profile, READY, Result, TIMEOUT, copy_vars, image, image_with_archive, initramfs, qemu,
    qemu_firmware,
};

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
    let output = Profile::Normal.output();
    for cpu in ["qemu64", "max"] {
        for cpus in [1, 2, 4, 8] {
            let id = if cpus == 1 {
                format!("production-{cpu}")
            } else {
                format!("production-{cpu}-{cpus}vcpu")
            };
            let vars = copy_vars(&output, &id)?;
            shell_case(
                qemu(&iso, &vars, 256, cpus, true, cpu),
                &output,
                &id,
                cpu,
                cpus,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn disk_smoke(disk: &Path, output: &Path) -> Result {
    if !fs::symlink_metadata(disk)?.is_file() {
        return Err("UEFI disk smoke requires a regular raw image file".into());
    }
    let path = disk.canonicalize()?;
    let path = path.to_str().ok_or("UEFI disk image path must be UTF-8")?;
    let drive = format!(
        "if=none,id=os,format=raw,readonly=on,file={}",
        path.replace(',', ",,")
    );
    fs::create_dir(output)?;
    for cpu in ["qemu64", "max"] {
        let id = format!("uefi-disk-{cpu}");
        let vars = copy_vars(output, &id)?;
        let mut command = qemu_firmware(&vars, 256, 1, true, cpu);
        command.args([
            "-drive",
            &drive,
            "-device",
            "virtio-blk-pci,drive=os,bootindex=1",
        ]);
        shell_case(command, output, &id, cpu, 1)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) enum SdkExample {
    Cli,
    Ui,
}

impl SdkExample {
    fn name(self) -> &'static str {
        match self {
            Self::Cli => "sdk-cli",
            Self::Ui => "sdk-ui",
        }
    }

    fn marker(self) -> &'static str {
        match self {
            Self::Cli => "Hello from native B-nix OS!",
            Self::Ui => "SDK_UI_COMPONENTS: pixels verified",
        }
    }
}

/// Run a standalone SDK example as the initial process of a private image.
/// The ordinary kernel and its image remain unchanged.
pub(crate) fn sdk_smoke(executable: &Path, output: &Path, example: SdkExample) -> Result {
    const MAX_SAMPLE_BYTES: usize = 1024 * 1024;
    if !fs::symlink_metadata(executable)?.is_file() {
        return Err("SDK smoke requires a regular executable file".into());
    }
    let mut sample = Vec::new();
    File::open(executable)?
        .take((MAX_SAMPLE_BYTES + 1) as u64)
        .read_to_end(&mut sample)?;
    if sample.is_empty() || sample.len() > MAX_SAMPLE_BYTES {
        return Err("SDK smoke executable falls outside the fixture size limits".into());
    }
    super::verify_limine(false)?;
    let kernel = Profile::Normal.output().join("iso/boot/bnix-kernel");
    let archive = initramfs::pack(&[(b"sbin/init", &sample)])?;
    fs::create_dir(output)?;
    let iso = image_with_archive(&kernel, output, &archive)?;
    for cpu in ["qemu64", "max"] {
        let id = format!("{}-{cpu}", example.name());
        let vars = copy_vars(output, &id)?;
        boot_case(
            qemu(&iso, &vars, 256, 1, true, cpu),
            output,
            &id,
            &[],
            |log| sdk_verdict(log, cpu == "max", example),
        )?;
    }
    Ok(())
}

fn shell_case(
    command: std::process::Command,
    output: &Path,
    id: &str,
    cpu: &str,
    cpus: u8,
) -> Result {
    boot_case(command, output, id, &COMMANDS, |log| {
        super::madt_verdict(log, cpus)?;
        ready_verdict(log, cpu == "max")
    })
}

fn boot_case(
    mut command: std::process::Command,
    output: &Path,
    id: &str,
    commands: &[(&str, &[u8])],
    verdict: impl FnOnce(&str) -> Result,
) -> Result {
    let serial_path = output.join(format!("{id}.serial.log"));
    let stderr_path = output.join(format!("{id}.qemu.log"));
    let mut guest = command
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
            if let Some((required, command)) = commands.get(sent) {
                if log.lines().any(|line| line == *required) {
                    input.write_all(command)?;
                    input.flush()?;
                    sent += 1;
                }
            }
            if log.lines().any(|line| line == READY) {
                if sent != commands.len() {
                    return Err("production guest completed before all CLI input".into());
                }
                return verdict(&log);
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

fn sdk_verdict(log: &str, expect_smap: bool, example: SdkExample) -> Result {
    let mut lines = log.lines();
    if expect_smap && !lines.any(|line| line == "BNIX_USER_PROTECTIONS smep=1 smap=1") {
        return Err("missing SMEP and SMAP on the max CPU".into());
    }
    for marker in [
        "BNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx",
        example.marker(),
        "BNIX_BOOT_LIFECYCLE spawned=0 reaped=0",
        "BNIX_INIT_READY abi=1 exit=0 frames=restored",
        READY,
    ] {
        if !lines.any(|line| line == marker) {
            return Err(format!("missing ordered SDK boot diagnostic: {marker}").into());
        }
    }
    Ok(())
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
    fn sdk_ready_requires_example_output_and_native_frame_recovery() {
        let boot = "BNIX_USER_PROTECTIONS smep=1 smap=1\nBNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx\nHello from native B-nix OS!\nBNIX_BOOT_LIFECYCLE spawned=0 reaped=0\nBNIX_INIT_READY abi=1 exit=0 frames=restored\nBNIX_BOOT_OK\n";
        assert!(sdk_verdict(boot, true, SdkExample::Cli).is_ok());
        assert!(sdk_verdict(boot, true, SdkExample::Ui).is_err());
        let ui = boot.replace(SdkExample::Cli.marker(), SdkExample::Ui.marker());
        assert!(sdk_verdict(&ui, true, SdkExample::Ui).is_ok());
        assert!(sdk_verdict(&ui.replace("exit=0", "exit=1"), true, SdkExample::Ui).is_err());
        assert!(
            sdk_verdict(
                &ui.replace("frames=restored", "frames=lost"),
                true,
                SdkExample::Ui
            )
            .is_err()
        );
    }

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
