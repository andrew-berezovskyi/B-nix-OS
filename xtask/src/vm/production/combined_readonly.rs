//! Verify ordinary descriptor reads on the multi-page, two-generation fixture.

use super::super::virtio_namespace::combined_scale::CombinedPhase;
use super::*;
use std::io::{Seek, SeekFrom};

const SUCCESS: &str = "storage-combined-ro-ok bytes=33554432 calls=131072 eof=1";
const RELEASE: &str =
    "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";

fn checkpoint(path: &Path, generation: u64) -> Result<bnix_rootfs::Checkpoint> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("combined fixture must be a regular file".into());
    }
    let mut file = File::open(path)?;
    if file.metadata()?.len() != 143360 * 512 {
        return Err("unexpected combined disk length".into());
    }
    let geometry = bnix_gpt::Geometry::new(512, 131072).map_err(|e| format!("{e:?}"))?;
    let read_point = |file: &mut File, g: u64| -> Result<bnix_rootfs::Checkpoint> {
        let mut block = [0; 512];
        file.seek(SeekFrom::Start((64 + (g + 1) % 2) * 512))?;
        file.read_exact(&mut block)?;
        let point = bnix_rootfs::Checkpoint::decode(geometry, &block)
            .map_err(|e| format!("combined checkpoint {e:?}"))?;
        let expected = match g {
            7 => 2,
            8 => 3,
            9 => 1109,
            10 => 1114,
            _ => return Err("unexpected combined generation".into()),
        };
        if point.volume != super::super::virtio_root::guid(0x43, 3)
            || point.generation.get() != g
            || point.root_lba != expected
        {
            return Err("combined release identity differs".into());
        }
        file.seek(SeekFrom::Start((64 + expected) * 512))?;
        file.read_exact(&mut block)?;
        if bnix_rootfs::root_checksum(&block) != point.root_checksum {
            return Err("combined root does not match its checkpoint".into());
        }
        Ok(point)
    };
    read_point(&mut file, generation - 1)?;
    read_point(&mut file, generation)
}

fn progress(log: &str, mounted: bool) -> Result {
    let mut lines = log.lines().filter(|l| {
        l.starts_with("storage-large-read-progress") || l.starts_with("storage-combined-ro-")
    });
    if mounted {
        for n in 1..=8 {
            let expected = format!("storage-large-read-progress bytes={}", n * 4194304);
            if lines.next() != Some(expected.as_str()) {
                return Err("combined file read progress differs".into());
            }
        }
        if lines.next() != Some(SUCCESS) {
            return Err("missing full combined file read".into());
        }
    }
    if lines.next().is_some() || log.contains("storage-probe-failed") {
        return Err("unexpected combined file evidence".into());
    }
    Ok(())
}

pub(crate) fn storage_combined_service() -> Result {
    run(Profile::StorageCombinedService)
}

pub(crate) fn storage_combined_guard() -> Result {
    run(Profile::StorageCombinedGuard)
}

fn run(profile: Profile) -> Result {
    use CombinedPhase::*;
    let guarded = matches!(profile, Profile::StorageCombinedGuard);
    let output = profile.output();
    let iso = private_shell_image(profile, &output.join("private"), "storage-probe", true)?;
    for cpu in ["qemu64", "max"] {
        let cases = [
            ("wrong-tag", WrongTag, true, None),
            ("writable", Initial, false, None),
            if guarded {
                ("initial-name", InitialName, true, None)
            } else {
                ("retained-name", RetainedName, true, None)
            },
            ("original", Initial, true, Some(8_u64)),
            ("patched", Patched, true, Some(9)),
            ("grown", Created, true, Some(10)),
        ];
        let source_checks = [
            ("masked-left", MaskedLeft, true, None),
            ("masked-right", MaskedRight, true, None),
        ];
        let recovery_checks = [
            ("retained-source", RetainedSource, true, None),
            ("active-patch", ActivePatch, true, None),
        ];
        for (name, phase, readonly, generation) in cases
            .into_iter()
            .chain(source_checks.into_iter().filter(|_| guarded))
            .chain(recovery_checks.into_iter().filter(|_| !guarded))
        {
            let reject_generation = guarded && matches!(phase, Patched | Created);
            let generation = generation.filter(|_| !reject_generation);
            let prefix = if guarded {
                "combined-guard"
            } else {
                "combined-ro"
            };
            let id = format!("{prefix}-{name}-{cpu}");
            let digest = phase
                .sha256()
                .ok_or("combined phase lacks a pinned digest")?;
            let disk = phase.create(&output)?;
            if !crate::matches_hash(disk.path(), digest)? {
                return Err("initial combined image differs".into());
            }
            let mut input = COMMANDS.to_vec();
            let mut owner = None;
            let cmd;
            let outcome = if let Some(g) = generation {
                let grown = g == 10;
                let files = if grown { 1016 } else { 1015 };
                let blocks = if grown { 66643 } else { 66641 };
                let opens = if grown { 4 } else { 3 };
                owner = Some(format!(
                    "{RO_OWNER_PREFIX}owners=1 retired=1 archive_opens=1 persistent_opens={opens} persistent_read_bytes=33554432 retired_open=0 descriptors=0"
                ));
                cmd = format!("combined-ro-{g}\r");
                input.insert(4, (MISSING, cmd.as_bytes()));
                input[5].0 = SUCCESS;
                let root = checkpoint(disk.path(), g)?.root_lba;
                format!(
                    "combined-mounted bdf=01:00.0 generation={g} slot={} previous_generation={} root_lba={root} directories=1 files={files} file_bytes=33554432 owned_blocks={blocks} readonly=1",
                    (g + 1) % 2,
                    g - 1
                )
            } else if reject_generation {
                checkpoint(disk.path(), if phase == Patched { 9 } else { 10 })?;
                "refused reason=combined-initial-generation".to_owned()
            } else if matches!(phase, RetainedSource | ActivePatch) {
                checkpoint(disk.path(), 9)?;
                if phase == RetainedSource {
                    "refused reason=combined-report-source".to_owned()
                } else {
                    "refused reason=combined-wire".to_owned()
                }
            } else if matches!(phase, MaskedLeft | MaskedRight) {
                checkpoint(disk.path(), 8)?;
                "refused reason=combined-report-source".to_owned()
            } else if matches!(phase, RetainedName | InitialName) {
                checkpoint(disk.path(), if phase == InitialName { 8 } else { 10 })?;
                "refused reason=combined-wire".to_owned()
            } else if readonly {
                "refused reason=gpt-identity".to_owned()
            } else {
                "refused reason=not-readonly bme_enabled=0 queue_active=0".to_owned()
            };
            let marker = format!("BNIX_STORAGE_SERVICE outcome={outcome} {RELEASE}");
            let vars = copy_vars(&output, &id)?;
            let (command, endpoint) =
                late_storage_command(&iso, &vars, disk.path(), readonly, cpu)?;
            let gate = BootGate {
                allow_user_fault: false,
                hotplug: Some(&endpoint),
                timeout: if generation.is_some() {
                    Duration::from_secs(300)
                } else {
                    TIMEOUT
                },
            };
            let boot = boot_case_with_budget(command, &output, &id, &input, gate, |log| {
                super::super::native_topology_verdict(log, 1)?;
                ap_timer_verdict(log, 1, true)?;
                guard_verdict(log, guarded && generation.is_some())?;
                storage_result_verdict(log, "BNIX_STORAGE_SERVICE ", &marker, true)?;
                let point = generation.map(|g| checkpoint(disk.path(), g)).transpose()?;
                native_owner_checkpoint_verdict(
                    log,
                    RO_OWNER_PREFIX,
                    owner.as_deref(),
                    &marker,
                    point,
                )?;
                progress(log, generation.is_some())?;
                ready_verdict_with_count(
                    log,
                    cpu == "max",
                    input.iter().map(|(_, bytes)| bytes.len()).sum(),
                )
            });
            verify_guest_media(boot, disk.verify_committed())?;
            if !crate::matches_hash(disk.path(), digest)? {
                return Err("final combined image differs".into());
            }
            if guarded && generation == Some(8) {
                // Bind the independent decoder to this guest's actual medium
                // and transcript, never a directory scan or newest artifact.
                super::super::run(
                    std::process::Command::new("python3")
                        .args(["-B", "tools/qa/combined_guard.py", "--require-mount"])
                        .arg(disk.path())
                        .arg(output.join(format!("{id}.serial.log"))),
                )?;
            }
            println!("PASS {id} whole readonly image unchanged sha256={digest}");
        }
    }
    if guarded {
        Ok(())
    } else {
        stock_shell_refusal("combined-ro")
    }
}

const GUARD: &str = "BNIX_STORAGE_COMBINED_GUARD_RO generation=8 peer=7 capacity=1023 current=1021 previous=1021 maps=4 lookup=1015 writes=0 flushes=0 commits=0";

const PREFLIGHT: &str = "BNIX_STORAGE_COMBINED_PREFLIGHT_RO generation=8 peer=7 report=2 offset=16777214 length=5 data_start=1105 data_end=1107 inode=1107 index=1108 root=1109 lookup=1015 budget=86 scratch_bytes=20480 scratch_allocations=2 restored=1 read_only=1 data_checked=2";

const MOUNT: &str =
    "BNIX_STORAGE_COMBINED_MOUNT_RO generation=8 claims=1023 next_claims=1026 next_refused=1";

/// Cross-check the retained owner against the independent guard counters.
/// The four maps and two preview buffers must coexist with the mount.
fn mount_verdict(log: &str, guard: &str, live: u64, allocations: u64) -> Result {
    let mut mounts = log
        .lines()
        .filter(|line| line.contains("BNIX_STORAGE_COMBINED_MOUNT"));
    let row = mounts.next().ok_or("missing combined mount receipt")?;
    let before = live.checked_sub(8192).ok_or("missing mount owner")?;
    let count = allocations
        .checked_sub(1)
        .ok_or("missing mount allocation")?;
    let mounted = live
        .checked_add(65_536 + 20_480)
        .filter(|&bytes| bytes <= 262_144)
        .ok_or("combined mount exceeds kernel heap")?;
    let peak = allocations
        .checked_add(6)
        .ok_or("mount allocation overflow")?;
    let expected = format!(
        "{MOUNT} live_before={before} live_mounted={mounted} live_after={live} allocations_before={count} allocations_mounted={peak} allocations_after={allocations}"
    );
    if mounts.next().is_some()
        || row != expected
        || before == 0
        || count == 0
        || !matches!((log.find(guard), log.find(row), log.find(INIT_STARTED)), (Some(g),Some(m),Some(i)) if g < m && m < i)
    {
        return Err("invalid combined mount residency or retirement".into());
    }
    Ok(())
}

fn guard_verdict(log: &str, required: bool) -> Result {
    if !required && log.contains("BNIX_STORAGE_COMBINED_MOUNT") {
        return Err("unexpected combined mount receipt".into());
    }
    let mut placements = log
        .lines()
        .filter(|line| line.contains("BNIX_STORAGE_COMBINED_PREFLIGHT"));
    if placements.next() != required.then_some(PREFLIGHT) || placements.next().is_some() {
        return Err("missing, unexpected or invalid read-only planner receipt".into());
    }
    let mut lines = log
        .lines()
        .filter(|line| line.contains("BNIX_STORAGE_COMBINED_GUARD"));
    let Some(line) = lines.next() else {
        return if required {
            Err("missing combined guard".into())
        } else {
            Ok(())
        };
    };
    if !required || lines.next().is_some() {
        return Err("unexpected or repeated combined guard".into());
    }
    let mut fields = line
        .strip_prefix(GUARD)
        .ok_or("invalid combined guard")?
        .split_ascii_whitespace();
    let mut number = |key: &str| -> Result<u64> {
        Ok(fields
            .next()
            .and_then(|s| s.strip_prefix(key))
            .ok_or("missing guard counter")?
            .parse()?)
    };
    let before = number("live_before=")?;
    let held = number("live_held=")?;
    let after = number("live_after=")?;
    let count = number("allocations_before=")?;
    let peak = number("allocations_held=")?;
    let retired = number("allocations_after=")?;
    if fields.next().is_some()
        || before == 0
        || count == 0
        || line
            != format!(
                "{GUARD} live_before={before} live_held={held} live_after={after} allocations_before={count} allocations_held={peak} allocations_after={retired}"
            )
        || held.checked_sub(before) != Some(65536)
        || held > 262144
        || before != after
        || peak.checked_sub(count) != Some(4)
        || count != retired
        || !matches!((log.find(DEVICE_CLAIM_PREFIX), log.find(PREFLIGHT), log.find(line), log.find(INIT_STARTED)), (Some(a),Some(p),Some(b),Some(c)) if a < p && p < b && b < c)
    {
        return Err("invalid combined guard allocation or retirement order".into());
    }
    mount_verdict(log, line, before, count)
}

#[test]
fn guard_requires_a_unique_balanced_allocation_before_init() {
    let row = format!(
        "{GUARD} live_before=84000 live_held=149536 live_after=84000 allocations_before=7 allocations_held=11 allocations_after=7"
    );
    let mount = format!(
        "{MOUNT} live_before=75808 live_mounted=170016 live_after=84000 allocations_before=6 allocations_mounted=13 allocations_after=7"
    );
    let good = format!("{DEVICE_CLAIM_PREFIX}\n{PREFLIGHT}\n{row}\n{mount}\n{INIT_STARTED}");
    guard_verdict(&good, true).unwrap();
    guard_verdict("", false).unwrap();
    assert!(guard_verdict(&good, false).is_err());
    assert!(guard_verdict(PREFLIGHT, false).is_err());
    assert!(guard_verdict(&mount, false).is_err());
    for bad in [
        good.replace(&mount, ""),
        format!("{good}\n{mount}"),
        format!("{DEVICE_CLAIM_PREFIX}\n{PREFLIGHT}\n{mount}\n{row}\n{INIT_STARTED}"),
        format!("{DEVICE_CLAIM_PREFIX}\n{PREFLIGHT}\n{row}\n{INIT_STARTED}\n{mount}"),
        good.replace("next_claims=1026", "next_claims=1023"),
        good.replace("next_refused=1", "next_refused=0"),
        good.replace("before=75808", "before=75809"),
        good.replace("mounted=170016", "mounted=149536"),
        good.replace("allocations_mounted=13", "allocations_mounted=12"),
        good.replace(&mount, &mount.replace("after=84000", "after=83999")),
        good.replace(&mount, &mount.replace("after=7", "after=8")),
        String::new(),
        format!("{good}\n{row}"),
        format!("{DEVICE_CLAIM_PREFIX}\n{PREFLIGHT}\n{INIT_STARTED}\n{row}"),
        format!("{DEVICE_CLAIM_PREFIX}\n{row}\n{PREFLIGHT}\n{INIT_STARTED}"),
        format!("{PREFLIGHT}\n{good}"),
        good.replace(PREFLIGHT, ""),
        good.replace("data_end=1107", "data_end=1108"),
        good.replace(" data_checked=2", ""),
        good.replace("data_checked=2", "data_checked=1"),
        good.replace("data_checked=2", "data_checked=3"),
        good.replace("data_checked=2", "data_checked=2 data_checked=2"),
        good.replace("scratch_bytes=20480", "scratch_bytes=20481"),
        good.replace("restored=1", "restored=0"),
        good.replace("read_only=1", "read_only=0"),
        good.replace("writes=0", "writes=1"),
        good.replace(" live_before=", "live_before="),
        good.replace("live_before=", "live_before=+"),
        good.replace("149536", "149535"),
        good.replace("after=84000", "after=84001"),
        good.replace("held=11", "held=10"),
        good.replace("after=7", "after=8"),
        good.replace("peer=7", "peer=8"),
    ] {
        assert!(guard_verdict(&bad, true).is_err(), "{bad}");
    }
}

#[test]
fn complete_read_requires_ordered_progress_and_terminal_evidence() {
    let mut log = String::new();
    for i in 1..=8 {
        log.push_str(&format!(
            "storage-large-read-progress bytes={}\n",
            i * 4194304
        ));
    }
    assert!(progress(&log, true).is_err());
    log.push_str(SUCCESS);
    progress(&log, true).unwrap();
    assert!(progress(&log, false).is_err());
    assert!(progress(&log.replace("8388608", "4194304"), true).is_err());
    assert!(progress(&format!("{log}\n{SUCCESS}"), true).is_err());
    progress("", false).unwrap();
}
