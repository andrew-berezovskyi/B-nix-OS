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
    use CombinedPhase::*;
    let profile = Profile::StorageCombinedService;
    let output = profile.output();
    let iso = private_shell_image(profile, &output.join("private"), "storage-probe", true)?;
    for cpu in ["qemu64", "max"] {
        for (name, phase, readonly, generation) in [
            ("wrong-tag", WrongTag, true, None),
            ("writable", Initial, false, None),
            ("retained-name", RetainedName, true, None),
            ("original", Initial, true, Some(8_u64)),
            ("patched", Patched, true, Some(9)),
            ("grown", Created, true, Some(10)),
        ] {
            let id = format!("combined-ro-{name}-{cpu}");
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
            } else if phase == RetainedName {
                checkpoint(disk.path(), 10)?;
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
            println!("PASS {id} whole readonly image unchanged sha256={digest}");
        }
    }
    stock_shell_refusal("combined-ro")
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
