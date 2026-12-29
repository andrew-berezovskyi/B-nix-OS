//! One exact large ordinary fixed-range publication and complete fresh read-only reopen.

use super::super::virtio_namespace::nested_service::large_fixed_range::{
    INITIAL_SHA256, PUBLISHED_SHA256, create_disk,
};
use super::*;
use std::io::{Read, Seek, SeekFrom};

pub(super) const RW_MARKER: &str = "storage-rw-nested-large-fixed-range-ok";
const RO_MARKER: &str = "storage-ro-nested-large-fixed-range-ok";
const READ_PROOF: &str =
    "storage-large-read-verified bytes=33554432 crc32=f7a183e7 calls=131072 eof=1";
const RW_PREFIX: &str = "BNIX_STORAGE_NESTED_LARGE_FIXED_RANGE_SERVICE ";
const RO_PREFIX: &str = "BNIX_STORAGE_SERVICE ";
pub(super) const RW_RESULT: &str = "BNIX_STORAGE_NESTED_LARGE_FIXED_RANGE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=18 directories=3 files=2 file_bytes=33554437 commits=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RO_RESULT: &str = "BNIX_STORAGE_SERVICE outcome=nested-large-fixed-range-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=18 directories=3 files=2 file_bytes=33554437 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const REFUSED: &str = "BNIX_STORAGE_NESTED_LARGE_FIXED_RANGE_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RW_OWNER: &str = "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=30 persistent_written_bytes=5 retired_open=0 descriptors=0";
const RO_OWNER: &str = "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=33554437 retired_open=0 descriptors=0";
const MEDIA_PROGRESS: &str = "BNIX_STORAGE_LARGE_MEDIA_PROGRESS ";
pub(super) const GUARD: &str = "BNIX_STORAGE_GUARD_HEAP ";
const READ_PROGRESS: &str = "storage-large-read-progress ";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Write,
    Reopen,
    DeviceRefusal,
}
impl Stage {
    fn name(self) -> &'static str {
        match self {
            Self::Write => "native-nested-large-fixed-range",
            Self::Reopen => "native-nested-large-fixed-range-reopen",
            Self::DeviceRefusal => "native-nested-large-fixed-range-readonly-refused",
        }
    }
    fn result(self) -> (&'static str, &'static str) {
        match self {
            Self::Write => (RW_PREFIX, RW_RESULT),
            Self::Reopen => (RO_PREFIX, RO_RESULT),
            Self::DeviceRefusal => (RW_PREFIX, REFUSED),
        }
    }
    fn initial_digest(self) -> &'static str {
        if self == Self::Reopen {
            PUBLISHED_SHA256
        } else {
            INITIAL_SHA256
        }
    }
    // The preserved first run completed only 57,344 of 69,632 exact media
    // sectors in 25.03 seconds. A fresh reopen also reads the entire report
    // through the existing 256-byte ABI. These are absolute host budgets,
    // independent of guest timing and never extended by progress markers.
    fn timeout(self) -> Duration {
        match self {
            Self::Write => Duration::from_secs(60),
            Self::Reopen => Duration::from_secs(300),
            Self::DeviceRefusal => TIMEOUT,
        }
    }
    fn final_digest(self) -> &'static str {
        if self == Self::DeviceRefusal {
            INITIAL_SHA256
        } else {
            PUBLISHED_SHA256
        }
    }
}

pub(crate) fn storage_nested_large_fixed_range_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-nested-large-fixed-range");
    let commit = private_shell_image(
        Profile::StorageNestedLargeFixedRangeService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen = private_shell_image(
        Profile::StorageNestedLargeFixedRangeReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    let write_input = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"rw-nested-large-fixed-range\r".as_slice()),
        (RW_MARKER, b"exit 23\r".as_slice()),
    ];
    let reopen_input = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"ro-nested-large-fixed-range\r".as_slice()),
        (RO_MARKER, b"exit 23\r".as_slice()),
    ];
    for cpu in ["qemu64", "max"] {
        let disk = create_disk(&output, false)?;
        run_case(&commit, &output, &disk, cpu, Stage::Write, &write_input)?;
        run_case(&reopen, &output, &disk, cpu, Stage::Reopen, &reopen_input)?;
        let refusal = create_disk(&output, true)?;
        run_case(
            &commit,
            &output,
            &refusal,
            cpu,
            Stage::DeviceRefusal,
            &COMMANDS,
        )?;
    }
    stock_shell_refusal("large-fixed-range")
}

// The small ordinary fixture parser intentionally only admits 4096 sectors.
// This separate caller checks the exact large regular file and both expected
// root identities before comparing native logical volume release evidence.
fn release_checkpoint(path: &Path) -> Result<bnix_rootfs::Checkpoint> {
    const WIDTH: u64 = 512;
    const FIRST: u64 = 64;
    const DISK_BLOCKS: u64 = 73728;
    const PARTITION_BLOCKS: u64 = 69632;
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("large logical release requires a regular disposable image".into());
    }
    let mut file = File::open(path)?;
    if file.metadata()?.len() != DISK_BLOCKS * WIDTH {
        return Err("large release fixture disk geometry".into());
    }
    let geometry = bnix_gpt::Geometry::new(WIDTH as u32, PARTITION_BLOCKS)
        .map_err(|error| format!("large release geometry {error:?}"))?;
    let mut slots = [[0u8; WIDTH as usize]; 2];
    file.seek(SeekFrom::Start(FIRST * WIDTH))?;
    for slot in &mut slots {
        file.read_exact(slot)?;
    }
    let current = bnix_rootfs::Checkpoint::decode(geometry, &slots[0])
        .map_err(|error| format!("large release slot 0 {error:?}"))?;
    let previous = bnix_rootfs::Checkpoint::decode(geometry, &slots[1])
        .map_err(|error| format!("large release slot 1 {error:?}"))?;
    let volume = super::super::virtio_root::guid(0x42, 3);
    if (
        current.volume,
        current.generation.get(),
        current.root_lba,
        previous.volume,
        previous.generation.get(),
        previous.root_lba,
    ) != (volume, 13, 18, volume, 12, 3)
    {
        return Err("large release checkpoint identities".into());
    }
    let mut root = [0; WIDTH as usize];
    for checkpoint in [current, previous] {
        file.seek(SeekFrom::Start((FIRST + checkpoint.root_lba) * WIDTH))?;
        file.read_exact(&mut root)?;
        if bnix_rootfs::root_checksum(&root) != checkpoint.root_checksum {
            return Err("large release root checksum differs".into());
        }
    }
    Ok(current)
}

fn exact_progress(log: &str, stage: Stage) -> Result {
    let expected_media: Vec<_> = if stage == Stage::DeviceRefusal {
        Vec::new()
    } else {
        (8192..=65536)
            .step_by(8192)
            .chain(core::iter::once(69632))
            .map(|verified| {
                format!(
                    "{MEDIA_PROGRESS}verified={verified} total=69632 published={}",
                    u8::from(stage == Stage::Reopen)
                )
            })
            .collect()
    };
    let actual: Vec<_> = log
        .lines()
        .filter(|line| line.starts_with(MEDIA_PROGRESS))
        .collect();
    if !actual
        .iter()
        .copied()
        .eq(expected_media.iter().map(String::as_str))
        || actual
            .last()
            .is_some_and(|last| log.find(*last) >= log.find(INIT_STARTED))
    {
        return Err("large pre-callback exact media progress differs".into());
    }
    let expected_read: Vec<_> = if stage == Stage::Reopen {
        (1..=8)
            .map(|step| format!("{READ_PROGRESS}bytes={}", step * 4 * 1024 * 1024))
            .collect()
    } else {
        Vec::new()
    };
    let actual_read: Vec<_> = log
        .lines()
        .filter(|line| line.starts_with(READ_PROGRESS))
        .collect();
    if !actual_read
        .iter()
        .copied()
        .eq(expected_read.iter().map(String::as_str))
        || log.lines().filter(|&line| line == READ_PROOF).count()
            != usize::from(stage == Stage::Reopen)
    {
        return Err("large fresh read progress or complete CRC proof differs".into());
    }
    if stage == Stage::Reopen
        && !(log.find(INIT_STARTED) < log.find(actual_read[0])
            && log.find(actual_read[7]) < log.find(READ_PROOF)
            && log.find(READ_PROOF) < log.find(RO_MARKER))
    {
        return Err("large fresh read proof order differs".into());
    }
    Ok(())
}

pub(super) fn guard_delta(line: &str, phase: &str) -> Option<(i128, i128)> {
    let mut fields = line.strip_prefix(GUARD)?.split_ascii_whitespace();
    if fields.next()?.strip_prefix("phase=")? != phase {
        return None;
    }
    let mut value = |key: &str| fields.next()?.strip_prefix(key)?.parse::<u64>().ok();
    let before = value("live_before=")?;
    let after = value("live_after=")?;
    let allocations_before = value("allocations_before=")?;
    let allocations_after = value("allocations_after=")?;
    if fields.next().is_some() {
        return None;
    }
    Some((
        i128::from(after) - i128::from(before),
        i128::from(allocations_after) - i128::from(allocations_before),
    ))
}

fn exact_guard(log: &str, stage: Stage) -> Result {
    let observed: Vec<_> = log.lines().filter(|line| line.starts_with(GUARD)).collect();
    if stage != Stage::Write {
        if !observed.is_empty() {
            return Err("large read-only or refused fixture allocated a writable guard".into());
        }
        return Ok(());
    }
    let [allocate, retire] = observed.as_slice() else {
        return Err("large guard observation count differs".into());
    };
    let last_media = log.rfind(MEDIA_PROGRESS);
    if !matches!((last_media, log.find(*allocate)), (Some(media), Some(guard)) if media < guard)
        || guard_delta(allocate, "allocate") != Some((65536, 4))
        || guard_delta(retire, "retire") != Some((-65536, -4))
        || !(log.find(*allocate) < log.find(INIT_STARTED)
            && log.find(RW_OWNER) < log.find(*retire)
            && log.find(*retire) < log.find(DEVICE_RELEASE))
    {
        return Err("large guard allocation/retirement or ordering differs".into());
    }
    Ok(())
}

fn run_case(
    iso: &Path,
    output: &Path,
    disk: &super::super::virtio_write::Disk,
    cpu: &str,
    stage: Stage,
    input: &[(&str, &[u8])],
) -> Result {
    if !crate::matches_hash(disk.path(), stage.initial_digest())? {
        return Err("large fixture initial image hash differs".into());
    }
    let id = format!("{}-{cpu}", stage.name());
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) =
        late_storage_command(iso, &vars, disk.path(), stage != Stage::Write, cpu)?;
    let gate = BootGate {
        allow_user_fault: false,
        hotplug: Some(&endpoint),
        timeout: stage.timeout(),
    };
    let boot = boot_case_with_budget(command, output, &id, input, gate, |log| {
        super::super::native_topology_verdict(log, 1)?;
        ap_timer_verdict(log, 1, true)?;
        let (prefix, result) = stage.result();
        storage_result_verdict(log, prefix, result, true)?;
        let (owner_prefix, owner) = match stage {
            Stage::Write => (RW_OWNER_PREFIX, Some(RW_OWNER)),
            Stage::Reopen => (RO_OWNER_PREFIX, Some(RO_OWNER)),
            Stage::DeviceRefusal => (RW_OWNER_PREFIX, None),
        };
        let checkpoint = owner.map(|_| release_checkpoint(disk.path())).transpose()?;
        native_owner_checkpoint_verdict(log, owner_prefix, owner, result, checkpoint)?;
        exact_progress(log, stage)?;
        exact_guard(log, stage)?;
        if log.lines().filter(|&line| line == RW_MARKER).count()
            != usize::from(stage == Stage::Write)
            || log.lines().filter(|&line| line == RO_MARKER).count()
                != usize::from(stage == Stage::Reopen)
            || log.contains("storage-probe-failed")
        {
            return Err("missing exact large fixture syscall evidence".into());
        }
        ready_verdict_with_count(
            log,
            cpu == "max",
            input.iter().map(|(_, bytes)| bytes.len()).sum(),
        )
    });
    verify_guest_media(boot, disk.verify_committed())?;
    if !crate::matches_hash(disk.path(), stage.final_digest())? {
        return Err("large fixture final image hash differs".into());
    }
    println!(
        "PASS {id} exact whole image sha256={}",
        stage.final_digest()
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn large_profile_keeps_distinct_host_budget_and_default_refusal() {
    assert_eq!(TIMEOUT, Duration::from_secs(25));
    assert_eq!(Stage::Write.timeout(), Duration::from_secs(60));
    assert_eq!(Stage::Reopen.timeout(), Duration::from_secs(300));
    assert_eq!(Stage::DeviceRefusal.timeout(), TIMEOUT);
}
