use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Result, firmware, limine_directory, run, verify_limine};

const TARGET: &str = "x86_64-unknown-none";
const READY: &str = "BNIX_BOOT_OK";
const TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy)]
pub enum Profile {
    Normal,
    Boot,
    Fault(&'static str, u8),
}

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Boot => "boot",
            Self::Fault(name, _) => name,
        }
    }

    fn output(self) -> PathBuf {
        Path::new("target/bnix").join(self.name())
    }
}

pub fn build(profile: Profile) -> Result<PathBuf> {
    let target_dir = profile.output().join("cargo");
    let mut cargo = Command::new("cargo");
    cargo
        .args([
            "rustc",
            "--locked",
            "--release",
            "-p",
            "bnix-kernel",
            "--target",
            TARGET,
            "--target-dir",
        ])
        .arg(&target_dir)
        .env_remove("BNIX_FAULT");
    if !matches!(profile, Profile::Normal) {
        cargo.args(["--features", "vm-test"]);
    }
    if let Profile::Fault(name, _) = profile {
        cargo.env("BNIX_FAULT", name);
    }
    let workspace = std::env::current_dir()?;
    cargo
        .arg("--")
        .arg(format!("--remap-path-prefix={}=/bnix", workspace.display()));
    run(&mut cargo)?;
    let elf = target_dir.join(TARGET).join("release/bnix-kernel");
    let header = Command::new("readelf")
        .args(["-h", "-l", "-W"])
        .arg(&elf)
        .env("LC_ALL", "C")
        .output()?;
    if !header.status.success() {
        return Err(format!(
            "cannot inspect {}: {}",
            elf.display(),
            String::from_utf8_lossy(&header.stderr)
        )
        .into());
    }
    let report = std::str::from_utf8(&header.stdout)?;
    if !report
        .lines()
        .any(|line| line.starts_with("  Class:") && line.ends_with("ELF64"))
        || !report
            .lines()
            .any(|line| line.starts_with("  Machine:") && line.ends_with("X86-64"))
        || !report
            .lines()
            .any(|line| line.starts_with("  Type:") && line.contains("EXEC"))
    {
        return Err("expected a statically linked x86-64 ELF executable".into());
    }
    for line in report.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        match fields.as_slice() {
            ["INTERP" | "DYNAMIC", ..] => {
                return Err("kernel ELF depends on a dynamic loader".into());
            }
            ["LOAD", _, _, _, _, _, flags @ .., _] => {
                if flags.iter().any(|flag| flag.contains('W'))
                    && flags.iter().any(|flag| flag.contains('E'))
                {
                    return Err("kernel ELF contains a writable executable segment".into());
                }
            }
            _ => {}
        }
    }
    fs::write(profile.output().join("readelf.txt"), report)?;
    Ok(elf)
}

pub fn image(profile: Profile) -> Result<PathBuf> {
    verify_limine(false)?;
    let elf = build(profile)?;
    let output = profile.output();
    let directory = output.join("iso");
    fs::create_dir_all(directory.join("boot/limine"))?;
    fs::create_dir_all(directory.join("EFI/BOOT"))?;
    fs::copy(elf, directory.join("boot/bnix-kernel"))?;
    fs::copy(
        "boot/limine.conf",
        directory.join("boot/limine/limine.conf"),
    )?;
    let limine = limine_directory();
    fs::copy(
        limine.join("BOOTX64.EFI"),
        directory.join("EFI/BOOT/BOOTX64.EFI"),
    )?;
    fs::copy(
        limine.join("limine-uefi-cd.bin"),
        directory.join("boot/limine/limine-uefi-cd.bin"),
    )?;
    fs::copy(limine.join("LICENSE"), directory.join("LIMINE-LICENSE.txt"))?;
    let iso = output.join("bnix.iso");
    let pending_iso = output.join("bnix.iso.part");
    run(Command::new("xorriso")
        .args([
            "-as",
            "mkisofs",
            "-R",
            "-V",
            "BNIX_OS",
            "--modification-date=2026010100000000",
            "--gpt_disk_guid",
            "modification-date",
            "--set_all_file_dates",
            "2026010100000000",
            "-uid",
            "0",
            "-gid",
            "0",
            "-dir-mode",
            "0755",
            "-file-mode",
            "0644",
            "--efi-boot",
            "boot/limine/limine-uefi-cd.bin",
            "-no-emul-boot",
            "-efi-boot-part",
            "--efi-boot-image",
            "--protective-msdos-label",
            "-o",
        ])
        .arg(&pending_iso)
        .arg(&directory))?;
    fs::rename(pending_iso, &iso)?;
    run(Command::new("sha256sum").arg(&iso))?;
    Ok(iso)
}

pub fn run_kernel(memory: u32, cpus: u8) -> Result {
    if !(128..=8192).contains(&memory) || !(1..=8).contains(&cpus) {
        return Err("QEMU run accepts 128–8192 MiB and 1–8 vCPUs".into());
    }
    let iso = image(Profile::Normal)?;
    let output = Profile::Normal.output();
    let vars = copy_vars(&output, "run")?;
    run(qemu(&iso, &vars, memory, cpus, true).args(["-serial", "stdio"]))
}

fn copy_vars(directory: &Path, id: &str) -> Result<PathBuf> {
    let path = directory.join(format!("{id}.ovmf-vars.fd"));
    fs::copy(firmware("OVMF_VARS_4M.fd"), &path)?;
    Ok(path)
}

fn drive(path: &Path, unit: u8, read_only: bool) -> String {
    let path = path.to_string_lossy().replace(',', ",,");
    format!(
        "if=pflash,format=raw,unit={unit},readonly={},file={path}",
        if read_only { "on" } else { "off" }
    )
}

fn qemu(iso: &Path, vars: &Path, memory: u32, cpus: u8, vga: bool) -> Command {
    let mut command = Command::new("qemu-system-x86_64");
    command
        .args([
            "-machine",
            "q35",
            "-accel",
            "tcg",
            "-cpu",
            "qemu64",
            "-m",
            &memory.to_string(),
            "-smp",
            &cpus.to_string(),
            "-nic",
            "none",
            "-display",
            "none",
            "-monitor",
            "none",
            "-no-reboot",
            "-vga",
            if vga { "std" } else { "none" },
            "-drive",
            &drive(&firmware("OVMF_CODE_4M.fd"), 0, true),
            "-drive",
            &drive(vars, 1, false),
            "-cdrom",
        ])
        .arg(iso);
    command
}

pub fn test(boot: bool, exceptions: bool) -> Result {
    if boot {
        let profile = Profile::Boot;
        let iso = image(profile)?;
        for index in 1..=10 {
            let cpus = if index <= 5 { 1 } else { 2 };
            test_case(
                profile,
                &iso,
                &format!("boot-{index:02}-vcpu{cpus}"),
                cpus,
                true,
            )?;
        }
        test_case(profile, &iso, "boot-no-vga", 1, false)?;
    }
    if exceptions {
        for (name, vector) in [("ud", 6), ("de", 0), ("df", 8)] {
            let profile = Profile::Fault(name, vector);
            let iso = image(profile)?;
            test_case(profile, &iso, name, 1, true)?;
        }
    }
    Ok(())
}

fn test_case(profile: Profile, iso: &Path, id: &str, cpus: u8, vga: bool) -> Result {
    let output = profile.output();
    let vars = copy_vars(&output, id)?;
    let serial_path = output.join(format!("{id}.serial.log"));
    let stderr_path = output.join(format!("{id}.qemu.log"));
    let mut child = qemu(iso, &vars, 1024, cpus, vga)
        .args([
            "-serial",
            "stdio",
            "-device",
            "isa-debug-exit,iobase=0xf4,iosize=4",
        ])
        .stdin(Stdio::null())
        .stdout(File::create(&serial_path)?)
        .stderr(File::create(&stderr_path)?)
        .spawn()?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < TIMEOUT => thread::sleep(Duration::from_millis(50)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                let report = format!("timeout after {TIMEOUT:?}");
                fs::write(output.join(format!("{id}.result.txt")), &report)?;
                return Err(format!("{id}: {report}, see {}", serial_path.display()).into());
            }
        }
    };
    let serial = String::from_utf8_lossy(&fs::read(&serial_path)?).into_owned();
    let verdict = verdict(profile, &serial, status.code(), vga);
    let report = format!(
        "{} {id} {status} {:.2?}\n",
        if verdict.is_ok() { "PASS" } else { "FAIL" },
        start.elapsed()
    );
    fs::write(output.join(format!("{id}.result.txt")), &report)?;
    print!("{report}");
    verdict.map_err(|error| {
        format!(
            "{id}: {error}; see {} and {}",
            serial_path.display(),
            stderr_path.display()
        )
        .into()
    })
}

fn verdict(profile: Profile, serial: &str, status: Option<i32>, vga: bool) -> Result {
    let lines: Vec<&str> = serial.lines().collect();
    let Some(ready) = lines.iter().position(|line| *line == READY) else {
        return Err("missing boot-ready marker".into());
    };
    let before_ready = &lines[..ready];
    let after_ready = &lines[ready + 1..];
    if status != Some(33) || serial.contains("BNIX_PANIC") || after_ready.contains(&READY) {
        return Err("invalid debug exit, panic, or duplicate boot marker".into());
    }
    if !before_ready
        .iter()
        .any(|line| line.ends_with("B-nix OS 2.0.0-dev x86_64"))
        || !before_ready
            .iter()
            .any(|line| line.starts_with("BNIX_METADATA uefi64 "))
        || !before_ready
            .iter()
            .filter_map(|line| line.strip_prefix("BNIX_PIT ticks="))
            .any(|ticks| ticks.parse::<u64>().is_ok_and(|value| value >= 2))
    {
        return Err("missing kernel identity, UEFI metadata, or two timer interrupts".into());
    }
    let framebuffer_ok = if vga {
        before_ready
            .iter()
            .any(|line| line.starts_with("BNIX_FB_OK "))
    } else {
        before_ready.contains(&"BNIX_FB_UNAVAILABLE")
    };
    if !framebuffer_ok {
        return Err("unexpected framebuffer state".into());
    }
    let exceptions: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with("BNIX_EXCEPTION "))
        .collect();
    if let Profile::Fault(_, vector) = profile {
        let details = format!("BNIX_EXCEPTION vector={vector} error=0x0 ");
        let success = format!("BNIX_FAULT_OK vector={vector}");
        if exceptions.len() == 1
            && exceptions[0].starts_with(&details)
            && exceptions[0].contains(if vector == 8 {
                " df_ist=true "
            } else {
                " df_ist=false "
            })
            && after_ready.contains(&success.as_str())
        {
            return Ok(());
        }
        return Err(format!("missing diagnostic for vector {vector}").into());
    }
    if !exceptions.is_empty() {
        return Err("unexpected exception after boot".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: &str = "B-nix OS 2.0.0-dev x86_64\nBNIX_METADATA uefi64 fixture\nBNIX_PIT ticks=2\nBNIX_FB_OK 800x600\nBNIX_BOOT_OK\n";

    #[test]
    fn requires_boot_evidence_and_success_exit() {
        assert!(verdict(Profile::Boot, BOOT, Some(33), true).is_ok());
        assert!(verdict(Profile::Boot, BOOT, Some(0), true).is_err());
        assert!(verdict(Profile::Boot, BOOT, Some(33), false).is_err());
        assert!(verdict(Profile::Boot, READY, Some(33), true).is_err());
    }

    #[test]
    fn rejects_an_unverified_double_fault() {
        let profile = Profile::Fault("df", 8);
        let passed = format!(
            "{BOOT}BNIX_EXCEPTION vector=8 error=0x0 rip=0xffffffff80001000 df_ist=true cr2=0x0\nBNIX_FAULT_OK vector=8\n"
        );
        assert!(verdict(profile, &passed, Some(33), true).is_ok());
        assert!(
            verdict(
                profile,
                &passed.replace("df_ist=true", "df_ist=false"),
                Some(33),
                true
            )
            .is_err()
        );
        assert!(verdict(Profile::Boot, &passed, Some(33), true).is_err());
    }
}
