use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use super::parked_handoff::verdict as ap_timer_verdict;
use super::{
    Profile, READY, Result, TIMEOUT, copy_vars, image, image_with_archive, initramfs, qemu,
    qemu_firmware,
};

mod combined_readonly;
pub(crate) use combined_readonly::{storage_combined_guard, storage_combined_service};
mod native_full_volume;
mod native_large_fixed_range;
mod planner_loan;
pub(crate) use native_full_volume::storage_full_volume;
pub(crate) use native_large_fixed_range::storage_nested_large_fixed_range_service;
mod native_sleep;
pub(crate) use native_sleep::native_sleep;
mod native_sleep_cancel;
pub(crate) use native_sleep_cancel::native_sleep_cancel;
mod native_ipc_wake;
mod native_yield;
pub(crate) use native_ipc_wake::native_ipc_wake;
pub(crate) use native_yield::native_yield;

const BLOCKED: &str = "BNIX_BOOT_SESSION_READY console=blocked";
const INIT_STARTED: &str = "init: native userspace started";
const ARCHIVE_READY: &str = "BNIX_INITRAMFS_READY path=/sbin/init mapping=ro-nx";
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

/// With PAT disabled, the ordinary kernel must leave LAPIC authority unavailable
/// and still run the existing PIC/BSP-owned shell to completion.
pub(crate) fn apic_refusal() -> Result {
    let iso = image(Profile::Normal)?;
    let output = Profile::Normal.output();
    for cpus in [1, 2, 4, 8] {
        let id = format!("production-no-pat-{cpus}vcpu");
        let vars = copy_vars(&output, &id)?;
        boot_case(
            qemu(&iso, &vars, 256, cpus, true, "qemu64,-pat"),
            &output,
            &id,
            &COMMANDS,
            |log| {
                super::madt_verdict(log, cpus)?;
                super::ap_entry_registry_verdict(log, cpus)?;
                ordinary_protection_verdict(log, "qemu64")?;
                apic_refusal_verdict(log)?;
                no_device_registry_claim(log)?;
                ap_timer_verdict(log, cpus, false)?;
                boot_route_verdict(log, cpus, false)?;
                frozen_tables_verdict(log, INIT_STARTED)?;
                ready_verdict(log, false)
            },
        )?;
    }
    Ok(())
}

// Q35 starts BSP 0 and assigns dense physical slots. These are parked
// kernel routes observed after init admission, never extra user owners.
fn boot_route_verdict(log: &str, cpus: u8, authority: bool) -> Result {
    if !(1..=8).contains(&cpus) {
        return Err("invalid ordinary boot CPU count".into());
    }
    let mask = if authority { (1u16 << cpus) - 2 } else { 0 };
    let expected = format!(
        "BNIX_SCHED_BOOT_ROUTES bsp_slot=0 parked={} parked_mask={mask:#x} eligible=1",
        mask.count_ones()
    );
    let mut reports = log.lines().filter(|line| {
        line.starts_with("BNIX_INITRAMFS_READY")
            || line.starts_with("BNIX_PIT ")
            || line.contains("BNIX_SCHED_BOOT_ROUTES")
            || *line == INIT_STARTED
    });
    if reports.next() != Some(ARCHIVE_READY)
        || reports
            .next()
            .and_then(|line| line.strip_prefix("BNIX_PIT ticks="))
            .and_then(|ticks| ticks.parse::<u64>().ok())
            .is_none_or(|ticks| ticks < 2)
        || reports.next() != Some(expected.as_str())
        || reports.next() != Some(INIT_STARTED)
        || reports.next().is_some()
    {
        return Err(format!("expected unique scheduler report before init: {expected}").into());
    }
    Ok(())
}

#[test]
fn boot_routes_distinguish_parked_cpus_from_absent_and_eligible_lanes() {
    for (n, parked, mask) in [(1, 0, "0x0"), (2, 1, "0x2"), (4, 3, "0xe"), (8, 7, "0xfe")] {
        let report = format!(
            "BNIX_SCHED_BOOT_ROUTES bsp_slot=0 parked={parked} parked_mask={mask} eligible=1"
        );
        let pit = "BNIX_PIT ticks=2";
        let log = format!("{ARCHIVE_READY}\r\n{pit}\r\n{report}\r\n{INIT_STARTED}");
        boot_route_verdict(&log, n, true).unwrap();
        let fallback = format!(
            "{ARCHIVE_READY}\n{pit}\nBNIX_SCHED_BOOT_ROUTES bsp_slot=0 parked=0 parked_mask=0x0 eligible=1\n{INIT_STARTED}"
        );
        boot_route_verdict(&fallback, n, false).unwrap();
        if n > 1 {
            assert!(boot_route_verdict(&fallback, n, true).is_err());
            assert!(boot_route_verdict(&log, n, false).is_err());
        }
        if n == 4 {
            // A valid smaller cohort still loses two peers on this machine.
            let truncated = log.replace("parked=3 parked_mask=0xe", "parked=1 parked_mask=0x2");
            boot_route_verdict(&truncated, 2, true).unwrap();
            assert!(boot_route_verdict(&truncated, 4, true).is_err());
            // Same population, but the BSP replaced physical slot 2.
            assert!(boot_route_verdict(&log.replace("0xe", "0xb"), 4, true).is_err());
        }
        for invalid in [
            log.replace("bsp_slot=0", "bsp_slot=1"),
            log.replace("eligible=1", "eligible=2"),
            log.replace(&format!("parked={parked}"), "parked=8"),
            log.replace(&format!("parked_mask={mask}"), "parked_mask=0x1"),
            log.replace(&report, ""),
            format!("{log}\n{report}"),
            format!("{log}\nBNIX_SCHED_BOOT_ROUTES_FAILED"),
            log.replace(pit, "BNIX_PIT ticks=1"),
            format!("{report}\n{ARCHIVE_READY}\n{pit}\n{INIT_STARTED}"),
            format!("{ARCHIVE_READY}\n{report}\n{pit}\n{INIT_STARTED}"),
            format!("{ARCHIVE_READY}\n{pit}\n{INIT_STARTED}\n{report}"),
        ] {
            assert!(boot_route_verdict(&invalid, n, true).is_err(), "{invalid}");
        }
    }
}

fn apic_refusal_verdict(log: &str) -> Result {
    let mut mapping = log
        .lines()
        .filter(|line| line.starts_with("BNIX_LAPIC_MAPPING"));
    let mut authority = log
        .lines()
        .filter(|line| line.starts_with("BNIX_LAPIC_AUTHORITY"));
    if mapping.next() != Some("BNIX_LAPIC_MAPPING_UNAVAILABLE xAPIC, MSR or PAT unavailable")
        || mapping.next().is_some()
        || authority.next()
            != Some("BNIX_LAPIC_AUTHORITY_UNAVAILABLE MADT and hardware xAPIC mapping disagree")
        || authority.next().is_some()
    {
        return Err("missing exact fail-closed LAPIC mapping and authority diagnostic".into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn ap_timer_requires_a_delivery_and_eoi_for_each_ap() {
    let success = concat!(
        "BNIX_CPU_REGISTRY_OK cpus=4 bsp_slot=0 registered=4 ap_rsp0=3 native_owners=1\n",
        "BNIX_HEAP_READY base=0xfffffe8000000000 bytes=262144\n",
        "BNIX_LAPIC_AUTHORITY cpus=4 base=0xfee00000 mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement=4 routes=unchanged\n",
        "BNIX_AP_TIMER_OWNER_OK cpus=4 aps=3 generation=3 deliveries=3 eois=3 frames=guarded lvt=masked if=masked routes=unchanged\n",
        "BNIX_AP_TIMER_REARM_OK cpus=4 aps=3 generation=4 deliveries=3 eois=3 frames=guarded lvt=masked if=masked routes=unchanged\n",
        "BNIX_AP_PARKED_HANDOFF_OK cpus=4 aps=3 generation=4 acknowledged=3 irq=masked user_owners=1\n",
        "BNIX_AP_DIRECTED_WAKE_OK cpus=4 aps=3 generation=5 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded lvt=masked if=masked routes=unchanged user_owners=1\n",
        "BNIX_AP_REPEAT_WAKE_OK cpus=4 aps=3 generation=6 target_slot=1 target_lapic=1 deliveries=1 eois=1 frames=guarded idle=sti-hlt-cli watchdog=masked if=masked joined=1 routes=unchanged user_owners=1\n",
        "BNIX_AP_ALIAS_WITHDRAW_OK cpus=4 aps=3 target_slot=1 target_lapic=1 generations=7,8 commands=2 irq_frames=2 eois=2 invlpg=2 acknowledged=2 root=kernel aliases=heap-direct idle=sti-hlt-cli lvt=masked irq=masked user_owners=1"
    );
    let refused = "BNIX_AP_TIMER_OWNER_SKIP cpus=4 aps=3 reason=authority-unavailable";
    assert!(ap_timer_verdict(success, 4, true).is_ok());
    assert!(ap_timer_verdict(refused, 4, false).is_ok());
    assert!(ap_timer_verdict(refused, 4, true).is_err());
    assert!(ap_timer_verdict(&success.replace("eois=3", "eois=2"), 4, true).is_err());
    assert!(ap_timer_verdict(&format!("{success}\n{refused}"), 4, true).is_err());
    assert!(
        ap_timer_verdict(
            "BNIX_AP_TIMER_OWNER_SKIP cpus=1 aps=0 reason=no-ap",
            1,
            true
        )
        .is_ok()
    );
}

/// Exercise the opt-in ordinary kernel storage owner and then the real shell.
/// Every backend is a new regular-file fixture and must remain byte-identical.
pub(crate) fn storage_service() -> Result {
    let profile = Profile::StorageService;
    let iso = image(profile)?;
    let output = profile.output();
    let payload: Vec<u8> = (0..600)
        .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    let final_line = payload
        .rsplit(|&byte| byte == b'\n')
        .next()
        .expect("fixture payload");
    let payload_prompt = format!("{}bnix> ", String::from_utf8_lossy(final_line));
    let mounted_commands: [(&str, &[u8]); 7] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"cat /mnt/rootfs/missing\r"),
        (MISSING, b"cat /mnt/rootfs/report\r"),
        (&payload_prompt, b"exit 23\r"),
    ];
    for cpu in ["qemu64", "max"] {
        for case in StorageCase::ALL {
            let cpus = if case == StorageCase::MultipleCpus {
                2
            } else {
                1
            };
            let id = format!("storage-service-{cpu}-{}", case.name());
            let vars = copy_vars(&output, &id)?;
            let disk = super::virtio_namespace::service_disk(&output, case.media())?;
            if case == StorageCase::BadPayload
                && !crate::matches_hash(disk.path(), super::virtio_namespace::BAD_PAYLOAD_SHA256)?
            {
                return Err("report mismatch fixture independent initial SHA differs".into());
            }
            let mut command = qemu(&iso, &vars, 256, cpus, true, cpu);
            if case != StorageCase::BridgeAbsent {
                command.args(["-device", "pcie-root-port,id=p416rp,bus=pcie.0,addr=0x6,slot=6,chassis=6,bus-reserve=1,mem-reserve=1M,pref64-reserve=1M"]);
            }
            let path = disk.path().to_string_lossy().replace(',', ",,");
            let media = if case == StorageCase::Writable {
                ""
            } else {
                "readonly=on,"
            };
            command.args([
                "-drive",
                &format!("if=none,id=pci-probe,format=raw,{media}file={path}"),
            ]);
            if case == StorageCase::ColdPresent {
                command.args(["-device", "virtio-blk-pci,bus=p416rp,addr=0,drive=pci-probe,disable-legacy=on,queue-size=8"]);
            }
            let hotplug = if case.late_device() {
                let endpoint = super::pci_hotplug::Endpoint::create()?;
                command.args(["-qmp", &endpoint.qemu_argument()]);
                Some(endpoint)
            } else {
                None
            };
            let commands = if case == StorageCase::ReadOnly {
                &mounted_commands[..]
            } else {
                &COMMANDS[..]
            };
            let byte_count = commands.iter().map(|(_, bytes)| bytes.len()).sum();
            let boot = boot_case_with_fault(
                command,
                &output,
                &id,
                commands,
                false,
                hotplug.as_ref(),
                |log| {
                    super::native_topology_verdict(log, cpus)?;
                    ordinary_protection_verdict(log, cpu)?;
                    ap_timer_verdict(log, cpus, true)?;
                    boot_route_verdict(log, cpus, true)?;
                    storage_service_verdict(log, case)?;
                    storage_native_verdict(log, case, disk.path())?;
                    if case == StorageCase::ReadOnly {
                        let raw_serial = fs::read(output.join(format!("{id}.serial.log")))?;
                        if raw_serial
                            .windows(payload.len())
                            .filter(|window| *window == payload)
                            .count()
                            != 1
                        {
                            return Err(
                                "native shell did not emit the exact mounted file bytes once"
                                    .into(),
                            );
                        }
                    }
                    ready_verdict_with_count(log, cpu == "max", byte_count)
                },
            );
            // Evaluate the media oracle even when the boot verdict is negative.
            verify_guest_media(boot, disk.verify_committed())?;
            if case == StorageCase::BadPayload {
                let digest = super::virtio_namespace::BAD_PAYLOAD_SHA256;
                if !crate::matches_hash(disk.path(), digest)? {
                    return Err("report mismatch fixture independent final SHA differs".into());
                }
                println!("PASS {id} independent immutable report mismatch sha256={digest}");
            }
            println!("PASS {id} whole disposable image unchanged");
        }
    }
    Ok(())
}

/// Exercise a complete immutable inventory through the ordinary native shell.
/// The separately enrolled profile uses the same exclusive late device
/// contract, and both the cross-directory alias and writable backend refuse.
pub(crate) fn storage_inventory_service() -> Result {
    use super::virtio_namespace::inventory::{
        ORDINARY_ALIAS_SHA256, ORDINARY_MATCHED_SHA256, create_ordinary_disk,
    };
    const MOUNTED: &str = "BNIX_STORAGE_SERVICE outcome=inventory-mounted bdf=01:00.0 generation=2 slot=1 previous_generation=1 root_lba=3 directories=41 files=1000 file_bytes=2 owned_blocks=1166 denied_reads=0 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    const ALIAS: &str = "BNIX_STORAGE_SERVICE outcome=refused reason=inventory-overlap status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    const WRITABLE: &str = "BNIX_STORAGE_SERVICE outcome=refused reason=not-readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    const OWNER: &str = "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=2 retired_open=1 descriptors=0";
    const SUCCESS: &str = "storage-inventory-ro-ok";
    let output = Profile::StorageInventoryService.output();
    let iso = private_shell_image(
        Profile::StorageInventoryService,
        &output.join("private"),
        "storage-probe",
        true,
    )?;
    let mounted_commands = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"inventory-ro\r".as_slice()),
        (SUCCESS, b"exit 23\r".as_slice()),
    ];
    for cpu in ["qemu64", "max"] {
        for (name, alias, readonly, marker, digest) in [
            ("matched", false, true, MOUNTED, ORDINARY_MATCHED_SHA256),
            ("alias", true, true, ALIAS, ORDINARY_ALIAS_SHA256),
            (
                "writable-refused",
                false,
                false,
                WRITABLE,
                ORDINARY_MATCHED_SHA256,
            ),
        ] {
            let mounted = name == "matched";
            let disk = create_ordinary_disk(&output, alias)?;
            if !crate::matches_hash(disk.path(), digest)? {
                return Err("ordinary inventory initial independent image differs".into());
            }
            let id = format!("storage-inventory-{cpu}-{name}");
            let vars = copy_vars(&output, &id)?;
            let (command, endpoint) =
                late_storage_command(&iso, &vars, disk.path(), readonly, cpu)?;
            let input = if mounted {
                &mounted_commands[..]
            } else {
                &COMMANDS[..]
            };
            let boot = boot_case_with_fault(
                command,
                &output,
                &id,
                input,
                false,
                Some(&endpoint),
                |log| {
                    super::native_topology_verdict(log, 1)?;
                    ap_timer_verdict(log, 1, true)?;
                    storage_result_verdict(log, "BNIX_STORAGE_SERVICE ", marker, true)?;
                    mounted_owner_verdict(log, mounted.then_some(OWNER), marker, disk.path())?;
                    if log.lines().filter(|&line| line == SUCCESS).count() != usize::from(mounted)
                        || log.contains("storage-probe-failed")
                    {
                        return Err("ordinary inventory native shell evidence differs".into());
                    }
                    ready_verdict_with_count(
                        log,
                        cpu == "max",
                        input.iter().map(|(_, bytes)| bytes.len()).sum(),
                    )
                },
            );
            verify_guest_media(boot, disk.verify_committed())?;
            if !crate::matches_hash(disk.path(), digest)? {
                return Err("ordinary inventory final independent image differs".into());
            }
            println!("PASS {id} whole readonly inventory fixture unchanged sha256={digest}");
        }
    }
    Ok(())
}

fn storage_native_verdict(log: &str, case: StorageCase, media: &Path) -> Result {
    let expected = (case == StorageCase::ReadOnly).then_some("BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0");
    mounted_owner_verdict(log, expected, case.marker(), media)
}

fn mounted_owner_verdict(
    log: &str,
    expected: Option<&str>,
    release_marker: &str,
    media: &Path,
) -> Result {
    native_owner_verdict(
        log,
        "BNIX_STORAGE_NATIVE_FILES ",
        expected,
        release_marker,
        media,
    )
}

const LOGICAL_RELEASE: &str = "BNIX_STORAGE_VOLUME_RELEASE";
const DEVICE_CLAIM_PREFIX: &str = "BNIX_STORAGE_DEVICE_CLAIM ";
const DEVICE_RELEASE_PREFIX: &str = "BNIX_STORAGE_DEVICE_RELEASE ";
const DEVICE_RELEASE: &str =
    "BNIX_STORAGE_DEVICE_RELEASE generation=1 bdf=01:00.0 selector_restored=1 active=0";
const RO_OWNER_PREFIX: &str = "BNIX_STORAGE_NATIVE_FILES ";
const RW_OWNER_PREFIX: &str = "BNIX_STORAGE_NATIVE_WRITE_FILES ";

/// Read the two checkpoint sectors and the selected root of the ordinary
/// 4096-sector fixture. All these profiles use partition start LBA 64.
/// The caller also requires the complete final image to match its oracle.
fn fixture_release_checkpoint(media: &Path) -> Result<bnix_rootfs::Checkpoint> {
    use std::io::{Seek, SeekFrom};

    const WIDTH: u64 = 512;
    const FIRST: u64 = 64;
    const TOTAL: u64 = 4096;
    if !fs::symlink_metadata(media)?.is_file() {
        return Err("logical release requires a regular disposable image".into());
    }
    let mut file = File::open(media)?;
    if file.metadata()?.len() != TOTAL * WIDTH {
        return Err("unexpected ordinary release fixture geometry".into());
    }
    let mut slots = [[0_u8; WIDTH as usize]; 2];
    file.seek(SeekFrom::Start(FIRST * WIDTH))?;
    for slot in &mut slots {
        file.read_exact(slot)?;
    }
    let blocks = u64::from_le_bytes(slots[0][16..24].try_into()?);
    if !(3..=TOTAL - FIRST).contains(&blocks) {
        return Err("invalid ordinary RootFS release geometry".into());
    }
    let geometry = bnix_gpt::Geometry::new(WIDTH as u32, blocks)
        .map_err(|error| format!("release fixture geometry {error:?}"))?;
    let [older, newer] = slots.map(|sector| bnix_rootfs::Checkpoint::decode(geometry, &sector));
    let older = older.map_err(|error| format!("release fixture slot 0 {error:?}"))?;
    let newer = newer.map_err(|error| format!("release fixture slot 1 {error:?}"))?;
    if older.volume != newer.volume || older.generation == newer.generation {
        return Err("ordinary release checkpoints disagree".into());
    }
    let selected = if older.generation > newer.generation {
        older
    } else {
        newer
    };
    let mut root = [0; WIDTH as usize];
    file.seek(SeekFrom::Start((FIRST + selected.root_lba) * WIDTH))?;
    file.read_exact(&mut root)?;
    if bnix_rootfs::root_checksum(&root) != selected.root_checksum {
        return Err("ordinary logical release root checksum differs".into());
    }
    Ok(selected)
}

fn native_owner_verdict(
    log: &str,
    prefix: &str,
    expected: Option<&str>,
    release_marker: &str,
    media: &Path,
) -> Result {
    let checkpoint = expected
        .map(|_| fixture_release_checkpoint(media))
        .transpose()?;
    native_owner_checkpoint_verdict(log, prefix, expected, release_marker, checkpoint)
}

fn native_owner_checkpoint_verdict(
    log: &str,
    prefix: &str,
    expected: Option<&str>,
    release_marker: &str,
    checkpoint: Option<bnix_rootfs::Checkpoint>,
) -> Result {
    let mut lines = log
        .lines()
        .filter(|line| line.starts_with(RO_OWNER_PREFIX) || line.starts_with(RW_OWNER_PREFIX));
    if lines.next() != expected
        || lines.next().is_some()
        || expected.is_some_and(|marker| !marker.starts_with(prefix))
    {
        return Err("missing exact native mounted file descriptor ownership evidence".into());
    }
    if log.lines().any(|line| {
        line.starts_with("BNIX_STORAGE_NATIVE_PRIMARY_FAILURE ")
            || line.starts_with("BNIX_STORAGE_NATIVE_EXIT_FAILURE ")
    }) {
        return Err("native mounted owner reported an unsuccessful exit".into());
    }
    let mut releases = log.lines().filter(|line| line.starts_with(LOGICAL_RELEASE));
    if let Some(marker) = expected {
        let checkpoint = checkpoint.ok_or("missing expected release checkpoint")?;
        let generation = checkpoint.generation.to_string();
        let root = checkpoint.root_lba.to_string();
        if !release_marker
            .split_ascii_whitespace()
            .any(|field| field.strip_prefix("generation=") == Some(generation.as_str()))
            || release_marker
                .split_ascii_whitespace()
                .find_map(|field| field.strip_prefix("root_lba="))
                .is_some_and(|value| value != root)
        {
            return Err("device release refers to a different logical checkpoint".into());
        }
        let logical = format!(
            "{LOGICAL_RELEASE} generation={} root_lba={} root_crc={:08x} recovery_required=0 owners=0 descriptors=0",
            checkpoint.generation, checkpoint.root_lba, checkpoint.root_checksum
        );
        if releases.next() != Some(logical.as_str()) || releases.next().is_some() {
            return Err("missing exact healthy logical volume release evidence".into());
        }
        let claimed = log.find(DEVICE_CLAIM_PREFIX);
        let started = log.find(INIT_STARTED);
        let init = log.find("BNIX_INIT_READY abi=1 exit=0 frames=restored");
        let retired = log.find(&logical);
        let native = log.find(marker);
        let registry = log.find(DEVICE_RELEASE);
        let release = log.find(release_marker);
        if !matches!((claimed, started, init, retired, native, registry, release), (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f), Some(g)) if a < b && b < c && c < d && d < e && e < f && f < g)
        {
            return Err(
                "PCI claim must precede native init, logical release must precede owner, registry and device release".into(),
            );
        }
    } else if checkpoint.is_some() || releases.next().is_some() {
        return Err("unexpected logical volume release".into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageCase {
    ReadOnly,
    Writable,
    ColdPresent,
    BridgeAbsent,
    TargetAbsent,
    MultipleCpus,
    BadGpt,
    BadCheckpoints,
    BadActiveRoot,
    BadDirectory,
    BadPayload,
}

impl StorageCase {
    const ALL: [Self; 11] = [
        Self::ReadOnly,
        Self::Writable,
        Self::ColdPresent,
        Self::BridgeAbsent,
        Self::TargetAbsent,
        Self::MultipleCpus,
        Self::BadGpt,
        Self::BadCheckpoints,
        Self::BadActiveRoot,
        Self::BadDirectory,
        Self::BadPayload,
    ];

    fn late_device(self) -> bool {
        matches!(
            self,
            Self::ReadOnly
                | Self::Writable
                | Self::BadGpt
                | Self::BadCheckpoints
                | Self::BadActiveRoot
                | Self::BadDirectory
                | Self::BadPayload
        )
    }

    fn media(self) -> super::virtio_namespace::ServiceMedia {
        use super::virtio_namespace::ServiceMedia;
        match self {
            Self::BadGpt => ServiceMedia::BadGpt,
            Self::BadCheckpoints => ServiceMedia::BadCheckpoints,
            Self::BadActiveRoot => ServiceMedia::BadActiveRoot,
            Self::BadDirectory => ServiceMedia::BadDirectory,
            Self::BadPayload => ServiceMedia::BadPayload,
            _ => ServiceMedia::Healthy,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "readonly",
            Self::Writable => "writable-refused",
            Self::ColdPresent => "cold-refused",
            Self::BridgeAbsent => "bridge-absent",
            Self::TargetAbsent => "target-absent",
            Self::MultipleCpus => "multiple-cpus",
            Self::BadGpt => "bad-gpt",
            Self::BadCheckpoints => "bad-checkpoints",
            Self::BadActiveRoot => "bad-active-root",
            Self::BadDirectory => "bad-directory",
            Self::BadPayload => "bad-payload",
        }
    }

    fn marker(self) -> &'static str {
        match self {
            Self::ReadOnly => {
                "BNIX_STORAGE_SERVICE outcome=ready bdf=01:00.0 generation=12 directories=1 files=1 bytes=600 denied_reads=0 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
            Self::Writable => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=not-readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
            Self::ColdPresent => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=cold-present config_writes=0 selector_restored=1"
            }
            Self::BridgeAbsent => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=bridge-absent config_writes=0 selector_restored=1"
            }
            Self::TargetAbsent => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=target-absent config_writes=0 selector_restored=1"
            }
            Self::MultipleCpus => {
                "BNIX_STORAGE_SERVICE outcome=skipped reason=multiple-cpus config_writes=0"
            }
            Self::BadGpt => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=gpt-invalid status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
            Self::BadCheckpoints => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=checkpoint-recovery status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
            Self::BadActiveRoot => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=checkpoint-identity status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
            Self::BadDirectory => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=volume-inventory status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
            Self::BadPayload => {
                "BNIX_STORAGE_SERVICE outcome=refused reason=file-payload status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            }
        }
    }
}

fn storage_service_verdict(log: &str, case: StorageCase) -> Result {
    storage_result_verdict(
        log,
        "BNIX_STORAGE_SERVICE ",
        case.marker(),
        case.late_device() || case == StorageCase::TargetAbsent,
    )?;
    storage_preflight_verdict(log, case)
}

const PREFLIGHT_FAILURE: &str =
    "BNIX_STORAGE_VOLUME_PREFLIGHT_FAILURE reason=file-payload owners=1 descriptors=1";
const PREFLIGHT_RELEASE: &str = "BNIX_STORAGE_VOLUME_PREFLIGHT_RELEASE reason=file-payload generation=12 root_lba=8 root_crc=98ad1176 recovery_required=0 retired_callers=1 retired_descriptors=1 owners=0 descriptors=0";

fn storage_preflight_verdict(log: &str, case: StorageCase) -> Result {
    let mut failures = log
        .lines()
        .filter(|line| line.starts_with("BNIX_STORAGE_VOLUME_PREFLIGHT_FAILURE"));
    let mut releases = log
        .lines()
        .filter(|line| line.starts_with("BNIX_STORAGE_VOLUME_PREFLIGHT_RELEASE"));
    let expected = case == StorageCase::BadPayload;
    if failures.next() != expected.then_some(PREFLIGHT_FAILURE)
        || failures.next().is_some()
        || releases.next() != expected.then_some(PREFLIGHT_RELEASE)
        || releases.next().is_some()
    {
        return Err("unexpected or missing exact preflight mounted-owner retirement".into());
    }
    if expected
        && !matches!(
            (log.find(DEVICE_CLAIM_PREFIX), log.find(PREFLIGHT_FAILURE), log.find(PREFLIGHT_RELEASE),
             log.find(DEVICE_RELEASE), log.find(case.marker()), log.find(INIT_STARTED)),
            (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) if a < b && b < c && c < d && d < e && e < f
        )
    {
        return Err(
            "preflight owner must retire before device release and archive fallback".into(),
        );
    }
    Ok(())
}

/// Recover the exact half-open bridge aperture emitted before readiness.
fn storage_bridge_window(log: &str, kind: &str) -> Result<(u64, u64, usize)> {
    let prefix = format!("BNIX_PCI_HOTPLUG_WINDOW kind={kind} base=");
    let mut lines = log.lines().filter_map(|line| line.strip_prefix(&prefix));
    let (start, end) = lines
        .next()
        .and_then(|line| line.split_once(" end="))
        .ok_or("missing reserved bridge window")?;
    if lines.next().is_some() || start.len() != 16 || end.len() != 16 {
        return Err("invalid or duplicate bridge window".into());
    }
    let start = u64::from_str_radix(start, 16)?;
    let end = u64::from_str_radix(end, 16)?;
    let exact = format!("{prefix}{start:016x} end={end:016x}");
    if start == 0 || start >= end || !log.lines().any(|line| line == exact) {
        return Err("invalid reserved bridge aperture".into());
    }
    Ok((
        start,
        end,
        log.find(&exact).ok_or("missing bridge aperture")?,
    ))
}

fn no_device_registry_claim(log: &str) -> Result {
    if log.lines().any(|line| {
        line.starts_with(DEVICE_CLAIM_PREFIX.trim_end())
            || line.starts_with(DEVICE_RELEASE_PREFIX.trim_end())
    }) {
        return Err("unexpected ordinary PCI registry claim or retirement".into());
    }
    Ok(())
}

fn device_registry_verdict(
    log: &str,
    ready: Option<&str>,
    route: Option<&str>,
    marker: &str,
    expect_claim: bool,
) -> Result {
    let windows = log
        .lines()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_WINDOW "))
        .count();
    let (Some(ready), Some(route)) = (ready, route) else {
        if windows != 0 || expect_claim {
            return Err("unexpected bridge windows without ordinary PCI readiness".into());
        }
        return no_device_registry_claim(log);
    };
    if windows != 2 {
        return Err("expected the two exclusive bridge windows".into());
    }
    let (memory_start, memory_end, memory) = storage_bridge_window(log, "memory")?;
    let (prefetch_start, prefetch_end, prefetch) = storage_bridge_window(log, "prefetch")?;
    if memory_start < prefetch_end && prefetch_start < memory_end {
        return Err("exclusive bridge memory windows overlap".into());
    }
    let before = log.find(route).ok_or("missing ordinary PCI route")?;
    let ready = log.find(ready).ok_or("missing ordinary PCI readiness")?;
    if !(before < memory && memory < prefetch && prefetch < ready) {
        return Err("ordinary bridge aperture and readiness records out of order".into());
    }
    if !expect_claim {
        return no_device_registry_claim(log);
    }
    let expected = format!(
        "{DEVICE_CLAIM_PREFIX}generation=1 bdf=01:00.0 vendor=1af4 device=1042 first=01 last=02 memory_start={memory_start:016x} memory_end={memory_end:016x} prefetch_start={prefetch_start:016x} prefetch_end={prefetch_end:016x} active=1"
    );
    let mut claims = log
        .lines()
        .filter(|line| line.starts_with(DEVICE_CLAIM_PREFIX.trim_end()));
    let mut retirements = log
        .lines()
        .filter(|line| line.starts_with(DEVICE_RELEASE_PREFIX.trim_end()));
    if claims.next() != Some(expected.as_str())
        || claims.next().is_some()
        || retirements.next() != Some(DEVICE_RELEASE)
        || retirements.next().is_some()
    {
        return Err("missing exact ordinary PCI claim/resource retirement evidence".into());
    }
    let claimed = log.find(&expected).ok_or("missing PCI claim")?;
    let retired = log.find(DEVICE_RELEASE).ok_or("missing PCI retirement")?;
    let result = log.find(marker).ok_or("missing physical storage result")?;
    if !(ready < claimed && claimed < retired && retired < result) {
        return Err(
            "ordinary PCI claim must follow readiness and retire before physical outcome".into(),
        );
    }
    Ok(())
}

fn storage_result_verdict(log: &str, prefix: &str, marker: &str, expect_ready: bool) -> Result {
    planner_loan::verdict(log, marker)?;
    if log
        .lines()
        .any(|line| line.starts_with("BNIX_STORAGE_READ_OWNER_FAILURE_RELEASE"))
    {
        return Err("unexpected failed native read owner callback".into());
    }
    let mut evidence = log.lines().filter(|line| line.starts_with(prefix));
    if evidence.next() != Some(marker) || evidence.next().is_some() {
        return Err(format!("missing exact storage service evidence {marker:?}").into());
    }
    let mut hotplug_ready = log
        .lines()
        .filter(|line| line.starts_with("BNIX_PCI_HOTPLUG_READY "));
    let expected =
        expect_ready.then_some("BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus=01 target=01:00.0");
    if hotplug_ready.next() != expected || hotplug_ready.next().is_some() {
        return Err("unexpected storage service hotplug readiness".into());
    }
    let mut route = log
        .lines()
        .filter(|line| line.starts_with("BNIX_STORAGE_SERVICE_ROUTE "));
    let expected_route = expected
        .map(|_| "BNIX_STORAGE_SERVICE_ROUTE primary=0 secondary=01 subordinate=02 empty=1");
    if route.next() != expected_route || route.next().is_some() {
        return Err("missing exact reserved PCI route evidence".into());
    }
    let mut registry = log
        .lines()
        .filter(|line| line.starts_with("BNIX_STORAGE_BOOT_REGISTRY "));
    let expected_registry = expected
        .map(|_| "BNIX_STORAGE_BOOT_REGISTRY first=01 last=02 observed_storage=0 verified=1");
    if registry.next() != expected_registry || registry.next().is_some() {
        return Err("missing exact boot device registry evidence".into());
    }
    if let (Some(route), Some(ready)) = (expected_route, expected) {
        if !matches!((expected_registry.and_then(|value| log.find(value)), log.find(route), log.find(ready), log.find(marker)), (Some(registry), Some(a), Some(b), Some(c)) if registry < a && a < b && b < c)
        {
            return Err(
                "reserved route, hotplug readiness, and storage result out of order".into(),
            );
        }
    }
    // The target-absent case observed a reserved route and waited for M4's
    // synthetic insertion without acquiring any endpoint or resource claim.
    let expect_claim = expect_ready && marker != StorageCase::TargetAbsent.marker();
    device_registry_verdict(log, expected, expected_route, marker, expect_claim)
}

#[cfg(test)]
#[test]
fn service_verdict_requires_authorized_outcome_and_exact_readiness() {
    let ready = "BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus=01 target=01:00.0";
    let route = "BNIX_STORAGE_SERVICE_ROUTE primary=0 secondary=01 subordinate=02 empty=1";
    let success = StorageCase::ReadOnly.marker();
    let registry = "BNIX_STORAGE_BOOT_REGISTRY first=01 last=02 observed_storage=0 verified=1";
    let memory = "BNIX_PCI_HOTPLUG_WINDOW kind=memory base=0000000081000000 end=0000000081100000";
    let prefetch =
        "BNIX_PCI_HOTPLUG_WINDOW kind=prefetch base=000000c000000000 end=000000c000100000";
    let claim = "BNIX_STORAGE_DEVICE_CLAIM generation=1 bdf=01:00.0 vendor=1af4 device=1042 first=01 last=02 memory_start=0000000081000000 memory_end=0000000081100000 prefetch_start=000000c000000000 prefetch_end=000000c000100000 active=1";
    let waiting = format!("{registry}\n{route}\n{memory}\n{prefetch}\n{ready}");
    let acquired = format!("{waiting}\n{claim}\n{DEVICE_RELEASE}");
    let valid = format!("{acquired}\n{success}");
    let rejected = StorageCase::BadPayload.marker();
    let payload_mismatch = format!(
        "{waiting}\n{claim}\n{PREFLIGHT_FAILURE}\n{PREFLIGHT_RELEASE}\n{DEVICE_RELEASE}\n{rejected}\n{INIT_STARTED}"
    );
    assert!(storage_service_verdict(&payload_mismatch, StorageCase::BadPayload).is_ok());
    assert!(
        storage_service_verdict(
            &payload_mismatch.replace(PREFLIGHT_RELEASE, ""),
            StorageCase::BadPayload
        )
        .is_err()
    );
    assert!(
        storage_service_verdict(
            &payload_mismatch.replace("retired_descriptors=1", "retired_descriptors=0"),
            StorageCase::BadPayload
        )
        .is_err()
    );
    assert!(
        storage_service_verdict(
            &format!("{payload_mismatch}\n{PREFLIGHT_RELEASE}"),
            StorageCase::BadPayload
        )
        .is_err()
    );
    assert!(storage_service_verdict(&format!("{waiting}\n{claim}\n{PREFLIGHT_FAILURE}\n{DEVICE_RELEASE}\n{PREFLIGHT_RELEASE}\n{rejected}\n{INIT_STARTED}"), StorageCase::BadPayload).is_err());
    assert!(
        storage_service_verdict(
            &format!("{valid}\n{PREFLIGHT_RELEASE}"),
            StorageCase::ReadOnly
        )
        .is_err()
    );
    assert!(storage_service_verdict(&valid, StorageCase::ReadOnly).is_ok());
    let refused = StorageCase::Writable.marker();
    let missing = StorageCase::TargetAbsent.marker();
    assert!(
        storage_service_verdict(&format!("{acquired}\n{refused}"), StorageCase::Writable).is_ok()
    );
    assert!(
        storage_service_verdict(&format!("{waiting}\n{missing}"), StorageCase::TargetAbsent)
            .is_ok()
    );
    assert!(
        storage_service_verdict(&format!("{acquired}\n{missing}"), StorageCase::TargetAbsent)
            .is_err()
    );
    assert!(
        storage_service_verdict(&format!("{waiting}\n{refused}"), StorageCase::Writable).is_err()
    );
    for (correct, wrong) in [
        (
            "memory_start=0000000081000000",
            "memory_start=0000000081000001",
        ),
        ("generation=1", "generation=2"),
        (
            "selector_restored=1 active=0",
            "selector_restored=0 active=0",
        ),
        ("vendor=1af4", "vendor=8086"),
    ] {
        assert!(
            storage_service_verdict(&valid.replace(correct, wrong), StorageCase::ReadOnly).is_err()
        );
    }
    assert!(
        storage_service_verdict(&format!("{valid}\n{DEVICE_RELEASE}"), StorageCase::ReadOnly)
            .is_err()
    );
    assert!(
        storage_service_verdict(
            &format!("{waiting}\n{DEVICE_RELEASE}\n{claim}\n{success}"),
            StorageCase::ReadOnly
        )
        .is_err()
    );
    assert!(
        storage_service_verdict(
            &format!("{ready}\n{route}\n{success}"),
            StorageCase::ReadOnly
        )
        .is_err()
    );
    assert!(storage_service_verdict(&valid, StorageCase::Writable).is_err());
    assert!(storage_service_verdict(success, StorageCase::ReadOnly).is_err());
    assert!(
        storage_service_verdict(
            &valid.replace("verified=1", "verified=0"),
            StorageCase::ReadOnly
        )
        .is_err()
    );
    assert!(
        storage_service_verdict(&format!("{valid}\n{success}"), StorageCase::ReadOnly).is_err()
    );
    assert!(
        storage_service_verdict(
            &valid.replace("readonly=1", "readonly=0"),
            StorageCase::ReadOnly
        )
        .is_err()
    );
    assert!(
        storage_service_verdict(StorageCase::ColdPresent.marker(), StorageCase::ColdPresent)
            .is_ok()
    );
    assert!(
        storage_service_verdict(
            &format!("{ready}\n{}", StorageCase::ColdPresent.marker()),
            StorageCase::ColdPresent
        )
        .is_err()
    );
}

#[cfg(test)]
#[test]
fn mounted_native_owners_retire_before_device_release() {
    let claim = "BNIX_STORAGE_DEVICE_CLAIM generation=1 bdf=01:00.0 vendor=1af4 device=1042 first=01 last=02 memory_start=0000000081000000 memory_end=0000000081100000 prefetch_start=000000c000000000 prefetch_end=000000c000100000 active=1";
    let init = format!("{claim}\n{INIT_STARTED}\nBNIX_INIT_READY abi=1 exit=0 frames=restored");
    let native = "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0";
    let logical = "BNIX_STORAGE_VOLUME_RELEASE generation=12 root_lba=8 root_crc=abc12345 recovery_required=0 owners=0 descriptors=0";
    let release = StorageCase::ReadOnly.marker();
    let checkpoint = bnix_rootfs::Checkpoint {
        volume: [1; 16],
        generation: std::num::NonZeroU64::new(12).unwrap(),
        root_lba: 8,
        root_checksum: 0xabc12345,
    };
    let verdict = |log: &str| {
        native_owner_checkpoint_verdict(
            log,
            RO_OWNER_PREFIX,
            Some(native),
            release,
            Some(checkpoint),
        )
    };
    let complete = format!("{init}\n{logical}\n{native}\n{DEVICE_RELEASE}\n{release}");
    assert!(verdict(&complete).is_ok());
    assert!(verdict(&complete.replacen(claim, "", 1)).is_err());
    assert!(verdict(&format!("{INIT_STARTED}\n{claim}\nBNIX_INIT_READY abi=1 exit=0 frames=restored\n{logical}\n{native}\n{DEVICE_RELEASE}\n{release}")).is_err());
    assert!(
        verdict(&format!(
            "{init}\n{logical}\n{DEVICE_RELEASE}\n{native}\n{release}"
        ))
        .is_err()
    );
    assert!(
        verdict(&format!(
            "{init}\n{native}\n{logical}\n{DEVICE_RELEASE}\n{release}"
        ))
        .is_err()
    );
    assert!(verdict(&format!("{init}\n{native}\n{DEVICE_RELEASE}\n{release}")).is_err());
    assert!(
        verdict(&format!(
            "{init}\n{logical}\n{logical}\n{native}\n{DEVICE_RELEASE}\n{release}"
        ))
        .is_err()
    );
    for (old, wrong) in [
        ("generation=12", "generation=11"),
        ("root_lba=8", "root_lba=2"),
        ("abc12345", "abc12346"),
        ("recovery_required=0", "recovery_required=1"),
        ("descriptors=0", "descriptors=1"),
    ] {
        assert!(verdict(&complete.replace(old, wrong)).is_err());
    }
    let refuse = |log: &str| {
        native_owner_checkpoint_verdict(
            log,
            RO_OWNER_PREFIX,
            None,
            StorageCase::ColdPresent.marker(),
            None,
        )
    };
    assert!(refuse("").is_ok());
    assert!(refuse(&complete).is_err());
    assert!(refuse(logical).is_err());
    for failure in [
        "BNIX_STORAGE_NATIVE_PRIMARY_FAILURE test",
        "BNIX_STORAGE_NATIVE_EXIT_FAILURE test",
        "BNIX_STORAGE_VOLUME_RELEASE_FAILURE test",
    ] {
        assert!(verdict(&format!("{complete}\n{failure}")).is_err());
        assert!(refuse(failure).is_err());
    }
}

/// Run the ordinary kernel and init against a private shell ELF that can
/// produce an attributable hardware user fault on a controlled request.
pub(crate) fn supervision() -> Result {
    let output = std::path::PathBuf::from("target/bnix/supervision");
    let iso = private_shell_image(Profile::Normal, &output, "supervision-probe", false)?;
    const INPUT: [(&str, &[u8]); 2] = [(BLOCKED, b"fault-probe\r"), (BLOCKED, b"exit 23\r")];
    for cpu in ["qemu64", "max"] {
        let id = format!("supervision-{cpu}");
        let vars = copy_vars(&output, &id)?;
        boot_case_with_fault(
            qemu(&iso, &vars, 256, 1, true, cpu),
            &output,
            &id,
            &INPUT,
            true,
            None,
            |log| {
                super::native_topology_verdict(log, 1)?;
                ap_timer_verdict(log, 1, true)?;
                frozen_tables_verdict(log, INIT_STARTED)?;
                supervision_verdict(log, cpu == "max")
            },
        )?;
    }
    Ok(())
}

fn private_shell_image(
    profile: Profile,
    output: &Path,
    feature: &str,
    include_motd: bool,
) -> Result<std::path::PathBuf> {
    image(profile)?;
    let base = profile.output();
    fs::create_dir_all(output)?;
    let target = output.join("cargo");
    let workspace = std::env::current_dir()?;
    let remap = format!("--remap-path-prefix={}=/bnix", workspace.display());
    let rustflags = format!("target.{}.rustflags=[{remap:?}]", super::TARGET);
    super::run(
        std::process::Command::new("cargo")
            .args([
                "--config",
                &rustflags,
                "build",
                "--locked",
                "--release",
                "-p",
                "bnix-shell",
                "--features",
                feature,
                "--target",
                super::TARGET,
                "--target-dir",
            ])
            .arg(&target),
    )?;
    let init = fs::read(
        base.join("cargo")
            .join(super::TARGET)
            .join("release/bnix-init"),
    )?;
    let shell = fs::read(target.join(super::TARGET).join("release/bnix-shell"))?;
    let mut files: Vec<(&[u8], &[u8])> = vec![(b"bin/shell", &shell)];
    if include_motd {
        files.push((b"etc/motd", b"B-nix OS archive file ready\n"));
    }
    files.push((b"sbin/init", &init));
    let archive = initramfs::pack(&files)?;
    image_with_archive(&base.join("iso/boot/bnix-kernel"), output, &archive)
}

/// Use real native syscalls to exhaust a mixed descriptor table, fault with
/// all eight handles open, and verify a fresh shell has no old handles.
pub(crate) fn storage_lifecycle() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-lifecycle");
    let iso = private_shell_image(Profile::StorageService, &output, "storage-probe", true)?;
    const INPUT: [(&str, &[u8]); 3] = [
        (BLOCKED, b"fd-fault\r"),
        (BLOCKED, b"fd-fresh\r"),
        ("storage-fd-fresh-ok", b"exit 23\r"),
    ];
    for cpu in ["qemu64", "max"] {
        let id = format!("storage-lifecycle-{cpu}");
        let vars = copy_vars(&output, &id)?;
        let disk = super::virtio_namespace::service_disk(
            &output,
            super::virtio_namespace::ServiceMedia::Healthy,
        )?;
        let endpoint = super::pci_hotplug::Endpoint::create()?;
        let mut command = qemu(&iso, &vars, 256, 1, true, cpu);
        let path = disk.path().to_string_lossy().replace(',', ",,");
        command.args(["-device", "pcie-root-port,id=p416rp,bus=pcie.0,addr=0x6,slot=6,chassis=6,bus-reserve=1,mem-reserve=1M,pref64-reserve=1M", "-drive", &format!("if=none,id=pci-probe,format=raw,readonly=on,file={path}"), "-qmp", &endpoint.qemu_argument()]);
        let boot = boot_case_with_fault(
            command,
            &output,
            &id,
            &INPUT,
            true,
            Some(&endpoint),
            |log| {
                super::native_topology_verdict(log, 1)?;
                ap_timer_verdict(log, 1, true)?;
                storage_service_verdict(log, StorageCase::ReadOnly)?;
                storage_lifecycle_verdict(
                    log,
                    cpu == "max",
                    INPUT.iter().map(|(_, bytes)| bytes.len()).sum(),
                    disk.path(),
                )
            },
        );
        verify_guest_media(boot, disk.verify_committed())?;
        println!("PASS {id} whole disposable image unchanged");
    }
    stock_shell_refusal("lifecycle")
}

// Both suites boot the stock image in the same output directory. Keep their
// serial, result and firmware files distinct in a combined regression.
fn stock_shell_refusal(suite: &str) -> Result {
    let iso = image(Profile::Normal)?;
    let output = Profile::Normal.output();
    const UNKNOWN: &str = "shell: unknown command";
    const INPUT: [(&str, &[u8]); 44] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"fd-fault\r"),
        (UNKNOWN, b"fd-fresh\r"),
        (UNKNOWN, b"rw-write\r"),
        (UNKNOWN, b"rw-flush-failure\r"),
        (UNKNOWN, b"rw-stage-failure\r"),
        (UNKNOWN, b"rw-rename\r"),
        (UNKNOWN, b"rw-rename-refused\r"),
        (UNKNOWN, b"rw-unlink\r"),
        (UNKNOWN, b"rw-unlink-refused\r"),
        (UNKNOWN, b"rw-create\r"),
        (UNKNOWN, b"rw-create-refused\r"),
        (UNKNOWN, b"rw-mkdir\r"),
        (UNKNOWN, b"rw-mkdir-refused\r"),
        (UNKNOWN, b"rw-rmdir\r"),
        (UNKNOWN, b"rw-rmdir-refused\r"),
        (UNKNOWN, b"rw-native\r"),
        (UNKNOWN, b"rw-native-refused\r"),
        (UNKNOWN, b"rw-step 1\r"),
        (UNKNOWN, b"ro-step 1\r"),
        (UNKNOWN, b"rw-nested\r"),
        (UNKNOWN, b"rw-nested-refused\r"),
        (UNKNOWN, b"rw-nested-create\r"),
        (UNKNOWN, b"rw-nested-create-refused\r"),
        (UNKNOWN, b"rw-nested-fixed-range\r"),
        (UNKNOWN, b"rw-nested-fixed-range-refused\r"),
        (UNKNOWN, b"rw-nested-large-fixed-range\r"),
        (UNKNOWN, b"ro-nested-large-fixed-range\r"),
        (UNKNOWN, b"rw-nested-general\r"),
        (UNKNOWN, b"rw-nested-general-refused\r"),
        (UNKNOWN, b"inventory-ro\r"),
        (UNKNOWN, b"combined-ro-8\r"),
        (UNKNOWN, b"combined-ro-9\r"),
        (UNKNOWN, b"combined-ro-10\r"),
        (UNKNOWN, b"rw-full-volume\r"),
        (UNKNOWN, b"ro-full-volume\r"),
        (UNKNOWN, b"rw-nested-dir\r"),
        (UNKNOWN, b"rw-nested-dir-refused\r"),
        (UNKNOWN, b"rw-nested-general-rename\r"),
        (UNKNOWN, b"rw-nested-general-rename-refused\r"),
        (UNKNOWN, b"exit 23\r"),
    ];
    let byte_count = INPUT.iter().map(|(_, bytes)| bytes.len()).sum();
    let expected_refusals = INPUT
        .iter()
        .filter(|(required, _)| *required == UNKNOWN)
        .count();
    for cpu in ["qemu64", "max"] {
        let id = format!("stock-storage-probe-refusal-{suite}-{cpu}");
        let vars = copy_vars(&output, &id)?;
        boot_case(
            qemu(&iso, &vars, 256, 1, true, cpu),
            &output,
            &id,
            &INPUT,
            |log| {
                super::native_topology_verdict(log, 1)?;
                ap_timer_verdict(log, 1, true)?;
                frozen_tables_verdict(log, INIT_STARTED)?;
                if log.lines().filter(|&line| line == UNKNOWN).count() != expected_refusals
                    || log.contains("BNIX_STORAGE_COMBINED_GUARD")
                    || log.contains("storage-fd-fault-ready")
                    || log.contains("storage-fd-fresh-ok")
                    || log.contains("storage-rw-write-ok")
                    || log.contains("storage-rw-flush-failure-ok")
                    || log.contains("storage-rw-stage-failure-ok")
                    || log.contains("storage-rw-rename-ok")
                    || log.contains("storage-rw-rename-refused-ok")
                    || log.contains("storage-rw-unlink-ok")
                    || log.contains("storage-rw-unlink-refused-ok")
                    || log.contains("storage-rw-create-ok")
                    || log.contains("storage-rw-create-refused-ok")
                    || log.contains("storage-rw-mkdir-ok")
                    || log.contains("storage-rw-mkdir-refused-ok")
                    || log.contains("storage-rw-rmdir-ok")
                    || log.contains("storage-rw-rmdir-refused-ok")
                    || log.contains("storage-rw-native-ok")
                    || log.contains("storage-rw-native-refused-ok")
                    || log.contains("storage-rw-step-ok")
                    || log.contains("storage-ro-step-ok")
                    || log.contains("storage-rw-nested-ok")
                    || log.contains("storage-rw-nested-refused-ok")
                    || log.contains("storage-rw-nested-create-ok")
                    || log.contains("storage-rw-nested-create-refused-ok")
                    || log.contains("storage-rw-nested-fixed-range-ok")
                    || log.contains("storage-rw-nested-fixed-range-refused-ok")
                    || log.contains("storage-rw-nested-large-fixed-range-ok")
                    || log.contains("storage-ro-nested-large-fixed-range-ok")
                    || log.contains("BNIX_STORAGE_LARGE_MEDIA_PROGRESS ")
                    || log.contains("storage-large-read-progress")
                    || log.contains("storage-large-read-verified")
                    || log.contains("storage-rw-nested-general-ok")
                    || log.contains("storage-rw-nested-general-refused-ok")
                    || log.contains("storage-inventory-ro-ok")
                    || log.contains("storage-combined-ro-")
                    || log.contains("storage-rw-full-volume-ok")
                    || log.contains("storage-ro-full-volume-ok")
                    || log.contains("storage-rw-nested-dir-ok")
                    || log.contains("storage-rw-nested-dir-refused-ok")
                    || log.contains("storage-rw-nested-general-rename-ok")
                    || log.contains("storage-rw-nested-general-rename-refused-ok")
                    || log.contains("storage-probe-failed")
                {
                    return Err(
                        "a private storage regression command was exposed in the stock shell"
                            .into(),
                    );
                }
                planner_loan::verdict(log, "")?;
                native_owner_checkpoint_verdict(log, RO_OWNER_PREFIX, None, "", None)?;
                no_device_registry_claim(log)?;
                ready_verdict_with_count(log, cpu == "max", byte_count)
            },
        )?;
    }
    Ok(())
}

fn storage_lifecycle_verdict(
    log: &str,
    expect_smap: bool,
    byte_count: usize,
    media: &Path,
) -> Result {
    supervision_verdict_with_count(log, expect_smap, byte_count)?;
    let lines: Vec<_> = log.lines().collect();
    let fault_ready = lines
        .iter()
        .position(|&line| line == "storage-fd-fault-ready");
    let fault = lines.iter().position(|line| user_invalid_opcode(line));
    let restart = lines
        .iter()
        .position(|&line| line == "init: native child fault reaped; restarting");
    let fresh = lines.iter().position(|&line| line == "storage-fd-fresh-ok");
    if !matches!((fault_ready, fault, restart, fresh), (Some(a), Some(b), Some(c), Some(d)) if a < b && b < c && c < d)
        || lines
            .iter()
            .filter(|&&line| line == "storage-fd-fault-ready")
            .count()
            != 1
        || lines
            .iter()
            .filter(|&&line| line == "storage-fd-fresh-ok")
            .count()
            != 1
        || lines.contains(&"storage-probe-failed")
    {
        return Err("missing ordered native descriptor fault and fresh-owner evidence".into());
    }
    mounted_owner_verdict(
        log,
        Some(
            "BNIX_STORAGE_NATIVE_FILES owners=2 retired=2 archive_opens=8 persistent_opens=9 persistent_read_bytes=38 retired_open=8 descriptors=0",
        ),
        StorageCase::ReadOnly.marker(),
        media,
    )
}

const WRITE_PUBLISHED: &str = "BNIX_STORAGE_WRITE_SERVICE outcome=ready bdf=01:00.0 generation=13 slot=0 root_lba=18 previous_generation=12 file_bytes=600 writes=6 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const WRITE_REFUSED: &str = "BNIX_STORAGE_WRITE_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const WRITE_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=reopened bdf=01:00.0 generation=13 slot=0 root_lba=18 previous_generation=12 previous_root=8 file_bytes=600 range_bytes=10 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";

/// Execute a real native write and a fresh read-only ordinary boot on the
/// same disposable image, plus a read-only-feature refusal.
pub(crate) fn storage_write_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-write");
    let write_iso =
        private_shell_image(Profile::StorageWriteService, &output, "storage-probe", true)?;
    let reopen_iso = image(Profile::StorageReopenService)?;
    for cpu in ["qemu64", "max"] {
        let disk = super::virtio_namespace::write_at::create_disk(
            &output,
            super::virtio_namespace::write_at::Operation::Partial,
        )?;
        native_storage_write(&write_iso, &output, &disk, cpu)?;
        native_storage_reopen(&reopen_iso, &output, &disk, cpu)?;
        native_storage_refusal(&write_iso, &output, cpu)?;
    }
    Ok(())
}

const RENAME_PUBLISHED: &str = "BNIX_STORAGE_RENAME_SERVICE outcome=ready bdf=01:00.0 generation=13 slot=0 root_lba=15 previous_generation=12 previous_root=8 file_bytes=600 source_absent=1 destination=renamed writes=3 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RENAME_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=rename-reopened bdf=01:00.0 generation=13 slot=0 root_lba=15 previous_generation=12 previous_root=8 file_bytes=600 source_absent=1 destination=renamed readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RENAME_REFUSED: &str = "BNIX_STORAGE_RENAME_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const UNLINK_PUBLISHED: &str = "BNIX_STORAGE_UNLINK_SERVICE outcome=ready bdf=01:00.0 generation=13 slot=0 root_lba=16 previous_generation=12 previous_root=8 files=0 file_bytes=0 source_absent=1 writes=4 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const UNLINK_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=unlink-reopened bdf=01:00.0 generation=13 slot=0 root_lba=16 previous_generation=12 previous_root=8 files=0 file_bytes=0 source_absent=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const UNLINK_REFUSED: &str = "BNIX_STORAGE_UNLINK_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const CREATE_PUBLISHED: &str = "BNIX_STORAGE_CREATE_SERVICE outcome=ready bdf=01:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=1 files=2 file_bytes=600 created=created inode=0x800000000000000d empty_bytes=0 report_preserved=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const MKDIR_PUBLISHED: &str = "BNIX_STORAGE_MKDIR_SERVICE outcome=ready bdf=01:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=2 files=1 file_bytes=600 directory=folder inode=0x800000000000000d child_leaves=0 report_preserved=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const CREATE_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=create-reopened bdf=01:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=1 files=2 file_bytes=600 created=created inode=0x800000000000000d empty_bytes=0 report_preserved=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const MKDIR_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=mkdir-reopened bdf=01:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=2 files=1 file_bytes=600 directory=folder inode=0x800000000000000d child_leaves=0 report_preserved=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const CREATE_REFUSED: &str = "BNIX_STORAGE_CREATE_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const MKDIR_REFUSED: &str = "BNIX_STORAGE_MKDIR_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RMDIR_PUBLISHED: &str = "BNIX_STORAGE_RMDIR_SERVICE outcome=ready bdf=01:00.0 generation=14 slot=1 root_lba=4 previous_generation=13 previous_root=17 directories=1 files=1 file_bytes=600 directory_absent=1 report_preserved=1 reused_free=1 writes=4 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RMDIR_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=rmdir-reopened bdf=01:00.0 generation=14 slot=1 root_lba=4 previous_generation=13 previous_root=17 directories=1 files=1 file_bytes=600 directory_absent=1 report_preserved=1 reused_free=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const RMDIR_REFUSED: &str = "BNIX_STORAGE_RMDIR_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NATIVE_PUBLISHED: &str = "BNIX_STORAGE_NATIVE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=20 slot=1 previous_generation=19 root_lba=4 directories=1 files=2 file_bytes=1114 commits=8 writes=37 flushes=16 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NATIVE_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=native-reopened bdf=01:00.0 generation=20 slot=1 previous_generation=19 root_lba=4 directories=1 files=2 file_bytes=1114 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NATIVE_REFUSED: &str = "BNIX_STORAGE_NATIVE_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_PUBLISHED: &str = "BNIX_STORAGE_NESTED_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=2 file_bytes=605 commits=1 writes=6 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=nested-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_REFUSED: &str = "BNIX_STORAGE_NESTED_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_FIXED_RANGE_PUBLISHED: &str = "BNIX_STORAGE_NESTED_FIXED_RANGE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=18 directories=3 files=2 file_bytes=605 commits=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_FIXED_RANGE_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=nested-fixed-range-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=18 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_FIXED_RANGE_REFUSED: &str = "BNIX_STORAGE_NESTED_FIXED_RANGE_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_CREATE_PUBLISHED: &str = "BNIX_STORAGE_NESTED_CREATE_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=3 file_bytes=605 commits=1 writes=6 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_CREATE_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=nested-create-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=19 directories=3 files=3 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_CREATE_REFUSED: &str = "BNIX_STORAGE_NESTED_CREATE_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";

const NESTED_GENERAL_PUBLISHED: &str = "BNIX_STORAGE_NATIVE_NESTED_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=15 slot=0 previous_generation=14 root_lba=28 directories=3 files=2 file_bytes=605 commits=3 writes=17 flushes=6 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_GENERAL_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=native-nested-reopened bdf=01:00.0 generation=15 slot=0 previous_generation=14 root_lba=28 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_GENERAL_REFUSED: &str = "BNIX_STORAGE_NATIVE_NESTED_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";

const NESTED_DIRECTORY_PUBLISHED: &str = "BNIX_STORAGE_NATIVE_NESTED_DIR_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=14 slot=1 previous_generation=13 root_lba=23 directories=3 files=2 file_bytes=605 commits=2 writes=11 flushes=4 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_DIRECTORY_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=native-nested-dir-reopened bdf=01:00.0 generation=14 slot=1 previous_generation=13 root_lba=23 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_DIRECTORY_REFUSED: &str = "BNIX_STORAGE_NATIVE_NESTED_DIR_SERVICE outcome=refused reason=readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";

const NESTED_GENERAL_RENAME_PUBLISHED: &str = "BNIX_STORAGE_NATIVE_NESTED_SERVICE outcome=ready bdf=01:00.0 initial_generation=12 generation=13 slot=0 previous_generation=12 root_lba=18 directories=3 files=2 file_bytes=605 commits=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
const NESTED_GENERAL_RENAME_REOPENED: &str = "BNIX_STORAGE_SERVICE outcome=native-nested-reopened bdf=01:00.0 generation=13 slot=0 previous_generation=12 root_lba=18 directories=3 files=2 file_bytes=605 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";

struct NamespaceMutation {
    name: &'static str,
    command: &'static [u8],
    success: &'static str,
    prefix: &'static str,
    published: &'static str,
    refused: &'static str,
    owner: &'static str,
}

const RENAME_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "rename",
    command: b"rw-rename\r",
    success: "storage-rw-rename-ok",
    prefix: "BNIX_STORAGE_RENAME_SERVICE ",
    published: RENAME_PUBLISHED,
    refused: RENAME_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=2 persistent_opens=3 persistent_read_bytes=36 persistent_written_bytes=0 retired_open=0 descriptors=0",
};
const UNLINK_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "unlink",
    command: b"rw-unlink\r",
    success: "storage-rw-unlink-ok",
    prefix: "BNIX_STORAGE_UNLINK_SERVICE ",
    published: UNLINK_PUBLISHED,
    refused: UNLINK_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=8 persistent_written_bytes=0 retired_open=0 descriptors=0",
};
const CREATE_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "create",
    command: b"rw-create\r",
    success: "storage-rw-create-ok",
    prefix: "BNIX_STORAGE_CREATE_SERVICE ",
    published: CREATE_PUBLISHED,
    refused: CREATE_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=8 persistent_written_bytes=0 retired_open=0 descriptors=0",
};
const MKDIR_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "mkdir",
    command: b"rw-mkdir\r",
    success: "storage-rw-mkdir-ok",
    prefix: "BNIX_STORAGE_MKDIR_SERVICE ",
    published: MKDIR_PUBLISHED,
    refused: MKDIR_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=8 persistent_written_bytes=0 retired_open=0 descriptors=0",
};
const RMDIR_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "rmdir",
    command: b"rw-rmdir\r",
    success: "storage-rw-rmdir-ok",
    prefix: "BNIX_STORAGE_RMDIR_SERVICE ",
    published: RMDIR_PUBLISHED,
    refused: RMDIR_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=8 persistent_written_bytes=0 retired_open=0 descriptors=0",
};
const NATIVE_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "multi",
    command: b"rw-native\r",
    success: "storage-rw-native-ok",
    prefix: "BNIX_STORAGE_NATIVE_SERVICE ",
    published: NATIVE_PUBLISHED,
    refused: NATIVE_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=4 persistent_read_bytes=527 persistent_written_bytes=10 retired_open=0 descriptors=0",
};
const NESTED_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "nested",
    command: b"rw-nested\r",
    success: "storage-rw-nested-ok",
    prefix: "BNIX_STORAGE_NESTED_SERVICE ",
    published: NESTED_PUBLISHED,
    refused: NESTED_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=23 persistent_written_bytes=6 retired_open=0 descriptors=0",
};
const NESTED_FIXED_RANGE_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "nested-fixed-range",
    command: b"rw-nested-fixed-range\r",
    success: "storage-rw-nested-fixed-range-ok",
    prefix: "BNIX_STORAGE_NESTED_FIXED_RANGE_SERVICE ",
    published: NESTED_FIXED_RANGE_PUBLISHED,
    refused: NESTED_FIXED_RANGE_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=22 persistent_written_bytes=5 retired_open=0 descriptors=0",
};
const NESTED_CREATE_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "nested-create",
    command: b"rw-nested-create\r",
    success: "storage-rw-nested-create-ok",
    prefix: "BNIX_STORAGE_NESTED_CREATE_SERVICE ",
    published: NESTED_CREATE_PUBLISHED,
    refused: NESTED_CREATE_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=13 persistent_written_bytes=0 retired_open=0 descriptors=0",
};

const NESTED_GENERAL_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "nested-general",
    command: b"rw-nested-general\r",
    success: "storage-rw-nested-general-ok",
    prefix: "BNIX_STORAGE_NATIVE_NESTED_SERVICE ",
    published: NESTED_GENERAL_PUBLISHED,
    refused: NESTED_GENERAL_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=5 persistent_read_bytes=23 persistent_written_bytes=6 retired_open=0 descriptors=0",
};

const NESTED_DIRECTORY_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "nested-dir",
    command: b"rw-nested-dir\r",
    success: "storage-rw-nested-dir-ok",
    prefix: "BNIX_STORAGE_NATIVE_NESTED_DIR_SERVICE ",
    published: NESTED_DIRECTORY_PUBLISHED,
    refused: NESTED_DIRECTORY_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=605 persistent_written_bytes=0 retired_open=0 descriptors=0",
};

const NESTED_GENERAL_RENAME_MUTATION: NamespaceMutation = NamespaceMutation {
    name: "nested-general-rename",
    command: b"rw-nested-general-rename\r",
    success: "storage-rw-nested-general-rename-ok",
    prefix: "BNIX_STORAGE_NATIVE_NESTED_SERVICE ",
    published: NESTED_GENERAL_RENAME_PUBLISHED,
    refused: NESTED_GENERAL_REFUSED,
    owner: "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=4 persistent_read_bytes=19 persistent_written_bytes=0 retired_open=0 descriptors=0",
};

#[derive(Clone, Copy)]
enum ReportReopen {
    FileCreated,
    DirectoryCreated,
    DirectoryRemoved,
    Native,
    Nested,
    NestedCreate,
    NestedFixedRange,
    NestedGeneral,
    NestedGeneralRename,
    NestedDirectory,
}

/// A native Ring 3 rename with two retained handles, followed by a separate
/// read-only boot of the exact same disposable image and device refusal.
pub(crate) fn storage_rename_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-rename");
    let commit_iso = private_shell_image(
        Profile::StorageRenameService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen_iso = private_shell_image(
        Profile::StorageRenameReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk = super::virtio_namespace::rename_service_disk(&output)?;
        native_namespace_write(&commit_iso, &output, &disk, cpu, &RENAME_MUTATION)?;
        native_rename_reopen(&reopen_iso, &output, &disk, cpu)?;
        native_namespace_refusal(&commit_iso, &output, cpu, &RENAME_MUTATION)?;
    }
    Ok(())
}

pub(crate) fn storage_unlink_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-unlink");
    let commit_iso = private_shell_image(
        Profile::StorageUnlinkService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen_iso = private_shell_image(
        Profile::StorageUnlinkReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk = super::virtio_namespace::unlink_service_disk(&output)?;
        native_namespace_write(&commit_iso, &output, &disk, cpu, &UNLINK_MUTATION)?;
        native_unlink_reopen(&reopen_iso, &output, &disk, cpu)?;
        native_namespace_refusal(&commit_iso, &output, cpu, &UNLINK_MUTATION)?;
    }
    Ok(())
}

/// Verify separately authorized empty-file and empty-directory publication.
pub(crate) fn storage_create_service() -> Result {
    for directory in [false, true] {
        let (mutation, commit, reopen) = if directory {
            (
                &MKDIR_MUTATION,
                Profile::StorageMkdirService,
                Profile::StorageMkdirReopenService,
            )
        } else {
            (
                &CREATE_MUTATION,
                Profile::StorageCreateService,
                Profile::StorageCreateReopenService,
            )
        };
        let output =
            std::path::PathBuf::from(format!("target/bnix/storage-native-{}", mutation.name));
        let commit_iso =
            private_shell_image(commit, &output.join("commit"), "storage-probe", true)?;
        let reopen_iso =
            private_shell_image(reopen, &output.join("reopen"), "storage-probe", true)?;
        for cpu in ["qemu64", "max"] {
            let disk = super::virtio_namespace::create_service_disk(&output, directory)?;
            native_namespace_write(&commit_iso, &output, &disk, cpu, mutation)?;
            let kind = if directory {
                ReportReopen::DirectoryCreated
            } else {
                ReportReopen::FileCreated
            };
            native_report_reopen(&reopen_iso, &output, &disk, cpu, kind)?;
            native_namespace_refusal(&commit_iso, &output, cpu, mutation)?;
        }
    }
    Ok(())
}

pub(crate) fn storage_rmdir_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-rmdir");
    let commit_iso = private_shell_image(
        Profile::StorageRmdirService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen_iso = private_shell_image(
        Profile::StorageRmdirReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk = super::virtio_namespace::rmdir_service_disk(&output, false)?;
        native_namespace_write(&commit_iso, &output, &disk, cpu, &RMDIR_MUTATION)?;
        native_report_reopen(
            &reopen_iso,
            &output,
            &disk,
            cpu,
            ReportReopen::DirectoryRemoved,
        )?;
        let readonly = super::virtio_namespace::rmdir_service_disk(&output, true)?;
        native_namespace_refusal_on_disk(&commit_iso, &output, &readonly, cpu, &RMDIR_MUTATION)?;
    }
    Ok(())
}

/// Exercise repeated copy-on-write through the same ordinary native owner,
/// then reopen the exact image and independently refuse a read-only device.
pub(crate) fn storage_native_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-multi");
    let commit_iso = private_shell_image(
        Profile::StorageNativeService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen_iso = private_shell_image(
        Profile::StorageNativeReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk = super::virtio_namespace::native_service::create_disk(&output)?;
        native_namespace_write(&commit_iso, &output, &disk, cpu, &NATIVE_MUTATION)?;
        native_report_reopen(&reopen_iso, &output, &disk, cpu, ReportReopen::Native)?;
        let readonly = super::virtio_namespace::native_service::refusal_disk(&output)?;
        native_namespace_refusal_on_disk(&commit_iso, &output, &readonly, cpu, &NATIVE_MUTATION)?;
    }
    Ok(())
}

/// Update an existing nested regular file and reopen that exact volume.
pub(crate) fn storage_nested_service() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-nested");
    let commit = private_shell_image(
        Profile::StorageNestedService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen = private_shell_image(
        Profile::StorageNestedReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk = super::virtio_namespace::nested_service::create_disk(&output, false)?;
        native_namespace_write(&commit, &output, &disk, cpu, &NESTED_MUTATION)?;
        native_report_reopen(&reopen, &output, &disk, cpu, ReportReopen::Nested)?;
        let readonly = super::virtio_namespace::nested_service::create_disk(&output, true)?;
        native_namespace_refusal_on_disk(&commit, &output, &readonly, cpu, &NESTED_MUTATION)?;
    }
    Ok(())
}

/// Create an empty regular file inside an existing nested directory and
/// verify the separately reopened namespace and unchanged ancestor payloads.
pub(crate) fn storage_nested_create_service() -> Result {
    const INITIAL: &str = "0c3590bf36eca9c3ba84cc1931c89d6718fab31e13d95d1a9615e018c80a8995";
    const PUBLISHED: &str = "c18ca86e9a322d940738252710cea100abb4123aa6dd43951b206c1191de5c80";
    let output = std::path::PathBuf::from("target/bnix/storage-native-nested-create");
    let commit = private_shell_image(
        Profile::StorageNestedCreateService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen = private_shell_image(
        Profile::StorageNestedCreateReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk =
            super::virtio_namespace::nested_service::create_nested_file_disk(&output, false)?;
        if !crate::matches_hash(disk.path(), INITIAL)? {
            return Err("nested creation initial independent image differs".into());
        }
        native_namespace_write(&commit, &output, &disk, cpu, &NESTED_CREATE_MUTATION)?;
        if !crate::matches_hash(disk.path(), PUBLISHED)? {
            return Err("nested creation published independent image differs".into());
        }
        native_report_reopen(&reopen, &output, &disk, cpu, ReportReopen::NestedCreate)?;
        if !crate::matches_hash(disk.path(), PUBLISHED)? {
            return Err("nested creation reopened independent image differs".into());
        }
        let readonly =
            super::virtio_namespace::nested_service::create_nested_file_disk(&output, true)?;
        native_namespace_refusal_on_disk(
            &commit,
            &output,
            &readonly,
            cpu,
            &NESTED_CREATE_MUTATION,
        )?;
        if !crate::matches_hash(readonly.path(), INITIAL)? {
            return Err("nested creation refused independent image differs".into());
        }
        println!(
            "PASS native-nested-create-{cpu} independent image sha256={PUBLISHED} readonly_sha256={INITIAL}"
        );
    }
    Ok(())
}

/// Run three ordinary nested-file publications on the same mount and reopen
/// the exact independently encoded image in a fresh read-only guest.
pub(crate) fn storage_native_nested_service() -> Result {
    use super::virtio_namespace::nested_service::{GENERAL_PUBLISHED_SHA256, create_general_disk};
    native_nested_cases(
        "storage-native-nested-general",
        &NESTED_GENERAL_MUTATION,
        ReportReopen::NestedGeneral,
        create_general_disk,
        GENERAL_PUBLISHED_SHA256,
    )
}

/// Run a single descriptor-bound rename on a new tag3d fixture and verify the
/// same medium in a fresh readonly boot. No extra device authority is needed.
pub(crate) fn storage_native_nested_rename_service() -> Result {
    use super::virtio_namespace::nested_service::{
        GENERAL_RENAME_SHA256, create_general_rename_disk,
    };
    native_nested_cases(
        "storage-native-nested-rename",
        &NESTED_GENERAL_RENAME_MUTATION,
        ReportReopen::NestedGeneralRename,
        create_general_rename_disk,
        GENERAL_RENAME_SHA256,
    )
}

/// Publish and remove one empty nested directory, then independently reopen
/// the exact medium readonly and exercise the readonly device refusal.
pub(crate) fn storage_native_nested_directory_service() -> Result {
    use super::virtio_namespace::nested_service::{
        DIRECTORY_PUBLISHED_SHA256, create_directory_disk,
    };
    native_nested_cases(
        "storage-native-nested-dir",
        &NESTED_DIRECTORY_MUTATION,
        ReportReopen::NestedDirectory,
        create_directory_disk,
        DIRECTORY_PUBLISHED_SHA256,
    )
}

/// Publish one bounded fixed-range COW update, preserve the original suffix and
/// both predecessor trees, and require the independent whole-image oracle.
pub(crate) fn storage_nested_fixed_range_service() -> Result {
    use super::virtio_namespace::nested_service::{
        FIXED_RANGE_PUBLISHED_SHA256, create_fixed_range_disk,
    };
    native_nested_cases(
        "storage-native-nested-fixed-range",
        &NESTED_FIXED_RANGE_MUTATION,
        ReportReopen::NestedFixedRange,
        create_fixed_range_disk,
        FIXED_RANGE_PUBLISHED_SHA256,
    )
}

fn native_nested_cases(
    directory: &str,
    mutation: &NamespaceMutation,
    kind: ReportReopen,
    fixture: fn(&Path, bool) -> Result<super::virtio_write::Disk>,
    published: &str,
) -> Result {
    use super::virtio_namespace::nested_service::{
        DIRECTORY_INITIAL_SHA256, FIXED_RANGE_INITIAL_SHA256, GENERAL_INITIAL_SHA256,
    };
    let (initial, commit_profile, reopen_profile) = match kind {
        ReportReopen::NestedDirectory => (
            DIRECTORY_INITIAL_SHA256,
            Profile::StorageNativeNestedDirectoryService,
            Profile::StorageNativeNestedDirectoryReopenService,
        ),
        ReportReopen::NestedFixedRange => (
            FIXED_RANGE_INITIAL_SHA256,
            Profile::StorageNestedFixedRangeService,
            Profile::StorageNestedFixedRangeReopenService,
        ),
        _ => (
            GENERAL_INITIAL_SHA256,
            Profile::StorageNativeNestedService,
            Profile::StorageNativeNestedReopenService,
        ),
    };
    let output = std::path::PathBuf::from("target/bnix").join(directory);
    let commit = private_shell_image(
        commit_profile,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen = private_shell_image(
        reopen_profile,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let disk = fixture(&output, false)?;
        if !crate::matches_hash(disk.path(), initial)? {
            return Err("nested general initial independent image differs".into());
        }
        native_namespace_write(&commit, &output, &disk, cpu, mutation)?;
        if !crate::matches_hash(disk.path(), published)? {
            return Err("nested general published independent image differs".into());
        }
        native_report_reopen(&reopen, &output, &disk, cpu, kind)?;
        if !crate::matches_hash(disk.path(), published)? {
            return Err("nested general reopened independent image differs".into());
        }
        let readonly = fixture(&output, true)?;
        native_namespace_refusal_on_disk(&commit, &output, &readonly, cpu, mutation)?;
        if !crate::matches_hash(readonly.path(), initial)? {
            return Err("nested general refused independent image differs".into());
        }
        println!(
            "PASS native-{}-{cpu} independent image sha256={published} readonly_sha256={initial}",
            mutation.name
        );
    }
    Ok(())
}

struct RestartStep {
    root: u64,
    directories: usize,
    files: usize,
    bytes: usize,
    writes: usize,
    opens: usize,
    written: usize,
}

const RESTART_STEPS: [RestartStep; 8] = [
    RestartStep {
        root: 17,
        directories: 1,
        files: 2,
        bytes: 600,
        writes: 5,
        opens: 0,
        written: 0,
    },
    RestartStep {
        root: 5,
        directories: 1,
        files: 2,
        bytes: 605,
        writes: 5,
        opens: 1,
        written: 5,
    },
    RestartStep {
        root: 9,
        directories: 2,
        files: 2,
        bytes: 605,
        writes: 5,
        opens: 0,
        written: 0,
    },
    RestartStep {
        root: 19,
        directories: 2,
        files: 2,
        bytes: 1114,
        writes: 6,
        opens: 1,
        written: 5,
    },
    RestartStep {
        root: 5,
        directories: 2,
        files: 2,
        bytes: 1114,
        writes: 3,
        opens: 1,
        written: 0,
    },
    RestartStep {
        root: 23,
        directories: 2,
        files: 3,
        bytes: 1114,
        writes: 5,
        opens: 0,
        written: 0,
    },
    RestartStep {
        root: 26,
        directories: 2,
        files: 2,
        bytes: 1114,
        writes: 4,
        opens: 0,
        written: 0,
    },
    RestartStep {
        root: 4,
        directories: 1,
        files: 2,
        bytes: 1114,
        writes: 4,
        opens: 0,
        written: 0,
    },
];

// Generated independently from the versioned on-disk byte specification.
// These digests supplement the full Rust fixture comparison after every boot.
const RESTART_DIGESTS: [&str; 8] = [
    "78438914cb49bf34f752b66494669d2d01ad012a0b4678b78adf6f0910afdb0a",
    "4f8efec6d77b9e34867d5fdbfe936d774a7381660630c0ab09ed188d80d1d4d5",
    "aed47bd4c308d4e829967e78b66a42e0af41c8b59edf61a9cb99182af4a23871",
    "91b8a682ea0571c0c9a0016a3f6f3e970d793b76ef66506d3992d3109259633a",
    "9b169321680aa49a5732ae1477104b8681cb55175a831358f876e04c6eb34157",
    "41668c471de228fb50b96e6124f62cf5f2852a59a258aca332184806adf22d5f",
    "b47e8b0079399b5320bae5c5c6bdeaf8099426199e5fe87bb1e1d1adf4da044e",
    "4b6f498b823752e06fbdcf805d05679cfb73d17a218f672051ad613723739e4f",
];

/// Start a fresh ordinary native owner after every acknowledged publication.
pub(crate) fn storage_native_restarts() -> Result {
    let output = std::path::PathBuf::from("target/bnix/storage-native-restarts");
    let commit = private_shell_image(
        Profile::StorageNativeService,
        &output.join("commit"),
        "storage-probe",
        true,
    )?;
    let reopen = private_shell_image(
        Profile::StorageNativeReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        let (disk, history) = super::virtio_namespace::native_service::restart_disk(&output)?;
        if history.len() != RESTART_STEPS.len()
            || !crate::matches_hash(
                disk.path(),
                "716f42d060f3ded8518602e7ba530fe74eddd256aa65d5395b0da0b6d60994df",
            )?
        {
            return Err("native restart initial image or phase count differs".into());
        }
        for (index, expected) in history.iter().enumerate() {
            let step = index + 1;
            native_restart_stage(
                &commit,
                &output,
                &disk,
                expected,
                cpu,
                step,
                Restart::Commit,
            )?;
            native_restart_stage(
                &reopen,
                &output,
                &disk,
                expected,
                cpu,
                step,
                Restart::Reopen,
            )?;
        }
        disk.verify_committed()?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Restart {
    Commit,
    Reopen,
    StagedSecond,
    StagedSeventh,
}

const STAGED_SECOND: &str = "fad78689eef2d1fcba150991a8f0d67ec957a05ff70312de305ece24cf288eac";

/// Recreate the failed writer's exact media from the fixture and a complete
/// publication as a separate positive control. No retry of the failed writer.
pub(crate) fn storage_second_recovery() -> Result {
    let [staged, published] = super::virtio_namespace::native_service::second_barrier()?;
    barrier_recovery(
        Path::new("target/bnix/storage-second-recovery"),
        [
            (1, Restart::StagedSecond, &staged, STAGED_SECOND),
            (2, Restart::Reopen, &published, RESTART_DIGESTS[1]),
        ],
    )
}

// Independent of the encoder: archive 18142182213 generation 19 with only
// slot zero replaced by the generation 17 record for retained root five.
const STAGED_SEVENTH: &str = "1d6df29f7865fa85f2e98d5f445f599e0cb88ed4a2147b793ebe551483d0f76c";

/// Replay both complete record outcomes on new media. This does not
/// simulate a timeout or turn a lost acknowledgement into a success.
pub(crate) fn storage_seventh_recovery() -> Result {
    let [staged, published] = super::virtio_namespace::native_service::seventh_barrier()?;
    barrier_recovery(
        Path::new("target/bnix/storage-seventh-recovery"),
        [
            (6, Restart::StagedSeventh, &staged, STAGED_SEVENTH),
            (7, Restart::Reopen, &published, RESTART_DIGESTS[6]),
        ],
    )
}

fn barrier_recovery(output: &Path, cases: [(usize, Restart, &[u8], &str); 2]) -> Result {
    let iso = private_shell_image(
        Profile::StorageNativeReopenService,
        &output.join("reopen"),
        "storage-probe",
        true,
    )?;
    for cpu in ["qemu64", "max"] {
        for (step, mode, bytes, digest) in cases {
            let disk =
                super::virtio_write::Disk::create_with_images(output, bytes, bytes.to_vec())?;
            if !crate::matches_hash(disk.path(), digest)? {
                return Err("barrier input differs from the independent oracle".into());
            }
            native_restart_stage(&iso, output, &disk, bytes, cpu, step, mode)?;
        }
    }
    Ok(())
}

fn native_restart_stage(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    expected: &[u8],
    cpu: &str,
    step: usize,
    mode: Restart,
) -> Result {
    let readonly = !matches!(mode, Restart::Commit);
    let (phase, digest) = match mode {
        Restart::Commit => ("commit", RESTART_DIGESTS[step - 1]),
        Restart::Reopen => ("reopen", RESTART_DIGESTS[step - 1]),
        Restart::StagedSecond if step == 1 => ("staged-second", STAGED_SECOND),
        Restart::StagedSeventh if step == 6 => ("staged-seventh", STAGED_SEVENTH),
        Restart::StagedSecond | Restart::StagedSeventh => {
            return Err("unexpected staged recovery step".into());
        }
    };
    let id = format!("native-restart-{step}-{phase}-{cpu}");
    let failed_image = output.join(format!("{id}.failed.raw"));
    if !readonly && failed_image.try_exists()? {
        return Err(
            format!("{id}: retained failure evidence requires a fresh output directory").into(),
        );
    }
    let spec = &RESTART_STEPS[step - 1];
    let generation = 12 + step;
    let previous = generation - 1;
    let slot = 1 - generation % 2;
    let (root, dirs, files, bytes) = (spec.root, spec.directories, spec.files, spec.bytes);
    let cleanup =
        "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    let (prefix, marker, owner_prefix, owner, command, success) = if readonly {
        let opens = if step == 6 { 3 } else { 2 };
        (
            "BNIX_STORAGE_SERVICE ",
            format!(
                "BNIX_STORAGE_SERVICE outcome=native-reopened bdf=01:00.0 generation={generation} slot={slot} previous_generation={previous} root_lba={root} directories={dirs} files={files} file_bytes={bytes} readonly=1 {cleanup}"
            ),
            "BNIX_STORAGE_NATIVE_FILES ",
            format!(
                "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens={opens} persistent_read_bytes={bytes} retired_open=0 descriptors=0"
            ),
            format!("ro-step {step}\r"),
            "storage-ro-step-ok",
        )
    } else {
        (
            "BNIX_STORAGE_NATIVE_SERVICE ",
            format!(
                "BNIX_STORAGE_NATIVE_SERVICE outcome=ready bdf=01:00.0 initial_generation={previous} generation={generation} slot={slot} previous_generation={previous} root_lba={root} directories={dirs} files={files} file_bytes={bytes} commits=1 writes={} flushes=2 readonly=0 {cleanup}",
                spec.writes
            ),
            "BNIX_STORAGE_NATIVE_WRITE_FILES ",
            format!(
                "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens={} persistent_read_bytes=0 persistent_written_bytes={} retired_open=0 descriptors=0",
                spec.opens, spec.written
            ),
            format!("rw-step {step}\r"),
            "storage-rw-step-ok",
        )
    };
    let report: Vec<u8> = (0..600)
        .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    let tail = report
        .rsplit(|&byte| byte == b'\n')
        .next()
        .ok_or("missing report bytes")?;
    let prompt = format!("{}bnix> ", String::from_utf8_lossy(tail));
    let mut input = COMMANDS[..4].to_vec();
    input.push((MISSING, command.as_bytes()));
    if readonly {
        input.push((success, b"cat /mnt/rootfs/report\r"));
        input.push((&prompt, b"exit 23\r"));
    } else {
        input.push((success, b"exit 23\r"));
    }
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), readonly, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &input,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            boot_route_verdict(log, 1, true)?;
            storage_result_verdict(log, prefix, &marker, true)?;
            native_owner_verdict(log, owner_prefix, Some(&owner), &marker, disk.path())?;
            if log.lines().filter(|&line| line == success).count() != 1
                || log.contains("storage-probe-failed")
            {
                return Err("missing exact native restart operation evidence".into());
            }
            if readonly {
                let raw = fs::read(output.join(format!("{id}.serial.log")))?;
                if raw
                    .windows(report.len())
                    .filter(|window| *window == report)
                    .count()
                    != 1
                {
                    return Err("native restart report differs".into());
                }
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                input.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    let verified = verify_guest_media(boot, disk.verify_image(expected)).and_then(|()| {
        if !crate::matches_hash(disk.path(), digest)? {
            return Err(
                format!("native generation {generation} independent image hash differs").into(),
            );
        }
        Ok(())
    });
    if let Err(failure) = verified {
        // A later step normally mutates this disk in place. Only the failed
        // writer has a final image that CI can bind to this exact serial log.
        if !readonly && let Err(error) = retain_failed_writer(disk.path(), &failed_image) {
            return Err(format!("{failure}; failure image capture: {error}").into());
        }
        return Err(failure);
    }
    println!("PASS {id} exact native generation {generation} media sha256={digest}");
    Ok(())
}

fn retain_failed_writer(source: &Path, destination: &Path) -> Result {
    let metadata = fs::symlink_metadata(source)?;
    if !metadata.is_file() || metadata.len() != 2 * 1024 * 1024 {
        return Err("unexpected native restart image".into());
    }
    let mut input = File::open(source)?.take(metadata.len());
    let mut output = File::create_new(destination)?;
    if std::io::copy(&mut input, &mut output)? != metadata.len() {
        return Err("truncated native restart evidence".into());
    }
    output.sync_all()?;
    Ok(())
}

#[test]
fn failed_writer_snapshot_is_exact_and_cannot_replace_earlier_evidence() -> Result {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let output =
        std::env::temp_dir().join(format!("bnix-failed-writer-{}-{nonce}", std::process::id()));
    fs::create_dir(&output)?;
    let path = output.join("commit-max.failed.raw");
    let [staged, published] = super::virtio_namespace::native_service::second_barrier()?;
    let disk = super::virtio_write::Disk::create_with_images(&output, &staged, published.clone())?;
    assert!(retain_failed_writer(&output, &path).is_err());
    assert!(!path.try_exists()?);
    retain_failed_writer(disk.path(), &path)?;
    assert_eq!(fs::read(&path)?, staged);
    let other =
        super::virtio_write::Disk::create_with_images(&output, &published, published.clone())?;
    assert!(retain_failed_writer(other.path(), &path).is_err());
    assert!(crate::matches_hash(&path, STAGED_SECOND)?);
    disk.verify_image(&staged)?;
    other.verify_committed()?;
    // Only this unit test's private synthetic files are temporary.
    for file in [disk.path(), other.path()] {
        fs::remove_file(file)?;
        fs::remove_dir(file.parent().unwrap())?;
    }
    fs::remove_file(path)?;
    fs::remove_dir(output)?;
    Ok(())
}

fn native_namespace_write(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
    mutation: &NamespaceMutation,
) -> Result {
    let input: [(&str, &[u8]); 6] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, mutation.command),
        (mutation.success, b"exit 23\r"),
    ];
    let id = format!("native-{}-{cpu}", mutation.name);
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), false, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &input,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, mutation.prefix, mutation.published, true)?;
            native_owner_verdict(
                log,
                "BNIX_STORAGE_NATIVE_WRITE_FILES ",
                Some(mutation.owner),
                mutation.published,
                disk.path(),
            )?;
            if log.lines().filter(|&line| line == mutation.success).count() != 1
                || log.contains("storage-probe-failed")
            {
                return Err(format!(
                    "missing exact native {} and descriptor evidence",
                    mutation.name
                )
                .into());
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                input.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} exact committed {} image", mutation.name);
    Ok(())
}

fn native_rename_reopen(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
) -> Result {
    let expected: Vec<u8> = (0..600)
        .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    let last_line = expected
        .rsplit(|&byte| byte == b'\n')
        .next()
        .expect("fixture payload");
    let prompt = format!("{}bnix> ", String::from_utf8_lossy(last_line));
    let input: [(&str, &[u8]); 7] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"rw-rename-refused\r"),
        ("storage-rw-rename-refused-ok", b"cat /mnt/rootfs/renamed\r"),
        (&prompt, b"exit 23\r"),
    ];
    let id = format!("native-rename-reopen-{cpu}");
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), true, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &input,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, "BNIX_STORAGE_SERVICE ", RENAME_REOPENED, true)?;
            mounted_owner_verdict(
                log,
                Some(
                    "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=600 retired_open=0 descriptors=0",
                ),
                RENAME_REOPENED,
                disk.path(),
            )?;
            if log
                .lines()
                .filter(|&line| line == "storage-rw-rename-refused-ok")
                .count()
                != 1
                || log.contains("storage-probe-failed")
            {
                return Err("missing native read-only rename refusal".into());
            }
            let raw = fs::read(output.join(format!("{id}.serial.log")))?;
            if raw
                .windows(expected.len())
                .filter(|window| *window == expected)
                .count()
                != 1
            {
                return Err("renamed file contents differ after fresh native reopen".into());
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                input.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} exact durable renamed image unchanged");
    Ok(())
}

fn native_unlink_reopen(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
) -> Result {
    const INPUT: [(&str, &[u8]); 7] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"rw-unlink-refused\r"),
        ("storage-rw-unlink-refused-ok", b"cat /mnt/rootfs/report\r"),
        (MISSING, b"exit 23\r"),
    ];
    let id = format!("native-unlink-reopen-{cpu}");
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), true, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &INPUT,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, "BNIX_STORAGE_SERVICE ", UNLINK_REOPENED, true)?;
            mounted_owner_verdict(
                log,
                Some(
                    "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=0 persistent_read_bytes=0 retired_open=0 descriptors=0",
                ),
                UNLINK_REOPENED,
                disk.path(),
            )?;
            if log
                .lines()
                .filter(|&line| line == "storage-rw-unlink-refused-ok")
                .count()
                != 1
                || log.lines().filter(|&line| line == MISSING).count() != 2
                || log.contains("storage-probe-failed")
            {
                return Err("missing native read-only unlink refusal or old file absence".into());
            }
            let raw = fs::read(output.join(format!("{id}.serial.log")))?;
            let old: Vec<u8> = (0..600)
                .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
                .collect();
            if raw.windows(old.len()).any(|window| window == old) {
                return Err(
                    "unlinked file content was exposed by selected native namespace".into(),
                );
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                INPUT.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} exact durable unlinked image unchanged");
    Ok(())
}

fn native_report_reopen(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
    kind: ReportReopen,
) -> Result {
    let (name, command, success, marker, owner) = match kind {
        ReportReopen::DirectoryCreated => (
            "mkdir",
            b"rw-mkdir-refused\r".as_slice(),
            "storage-rw-mkdir-refused-ok",
            MKDIR_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0",
        ),
        ReportReopen::FileCreated => (
            "create",
            b"rw-create-refused\r".as_slice(),
            "storage-rw-create-refused-ok",
            CREATE_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=600 retired_open=0 descriptors=0",
        ),
        ReportReopen::DirectoryRemoved => (
            "rmdir",
            b"rw-rmdir-refused\r".as_slice(),
            "storage-rw-rmdir-refused-ok",
            RMDIR_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0",
        ),
        ReportReopen::Native => (
            "multi",
            b"rw-native-refused\r".as_slice(),
            "storage-rw-native-refused-ok",
            NATIVE_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=1114 retired_open=0 descriptors=0",
        ),
        ReportReopen::Nested => (
            "nested",
            b"rw-nested-refused\r".as_slice(),
            "storage-rw-nested-refused-ok",
            NESTED_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=1205 retired_open=0 descriptors=0",
        ),
        ReportReopen::NestedCreate => (
            "nested-create",
            b"rw-nested-create-refused\r".as_slice(),
            "storage-rw-nested-create-refused-ok",
            NESTED_CREATE_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=605 retired_open=0 descriptors=0",
        ),
        ReportReopen::NestedFixedRange => (
            "nested-fixed-range",
            b"rw-nested-fixed-range-refused\r".as_slice(),
            "storage-rw-nested-fixed-range-refused-ok",
            NESTED_FIXED_RANGE_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=1205 retired_open=0 descriptors=0",
        ),
        ReportReopen::NestedGeneral => (
            "nested-general",
            b"rw-nested-general-refused\r".as_slice(),
            "storage-rw-nested-general-refused-ok",
            NESTED_GENERAL_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=1205 retired_open=0 descriptors=0",
        ),
        ReportReopen::NestedDirectory => (
            "nested-dir",
            b"rw-nested-dir-refused\r".as_slice(),
            "storage-rw-nested-dir-refused-ok",
            NESTED_DIRECTORY_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=1205 retired_open=0 descriptors=0",
        ),
        ReportReopen::NestedGeneralRename => (
            "nested-general-rename",
            b"rw-nested-general-rename-refused\r".as_slice(),
            "storage-rw-nested-general-rename-refused-ok",
            NESTED_GENERAL_RENAME_REOPENED,
            "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=3 persistent_read_bytes=1205 retired_open=0 descriptors=0",
        ),
    };
    let mut expected: Vec<u8> = (0..600)
        .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    if matches!(kind, ReportReopen::Nested | ReportReopen::NestedGeneral) {
        expected[510..516].copy_from_slice(b"nested");
    }
    if matches!(kind, ReportReopen::NestedFixedRange) {
        expected[75..80].copy_from_slice(b"RANGE");
    }
    let cat = if matches!(kind, ReportReopen::NestedGeneralRename) {
        b"cat /mnt/rootfs/docs/notes/renamed\r".as_slice()
    } else if matches!(
        kind,
        ReportReopen::Nested
            | ReportReopen::NestedCreate
            | ReportReopen::NestedGeneral
            | ReportReopen::NestedDirectory
            | ReportReopen::NestedFixedRange
    ) {
        b"cat /mnt/rootfs/docs/notes/report\r".as_slice()
    } else {
        b"cat /mnt/rootfs/report\r".as_slice()
    };
    let last_line = expected
        .rsplit(|&byte| byte == b'\n')
        .next()
        .expect("fixture payload");
    let prompt = format!("{}bnix> ", String::from_utf8_lossy(last_line));
    let input: [(&str, &[u8]); 7] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, command),
        (success, cat),
        (&prompt, b"exit 23\r"),
    ];
    let id = format!("native-{name}-reopen-{cpu}");
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), true, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &input,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, "BNIX_STORAGE_SERVICE ", marker, true)?;
            mounted_owner_verdict(log, Some(owner), marker, disk.path())?;
            if log.lines().filter(|&line| line == success).count() != 1
                || log.contains("storage-probe-failed")
            {
                return Err("missing native read-only namespace refusal".into());
            }
            let raw = fs::read(output.join(format!("{id}.serial.log")))?;
            if raw
                .windows(expected.len())
                .filter(|window| *window == expected)
                .count()
                != 1
            {
                return Err("retained report differs after fresh namespace reopen".into());
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                input.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} exact durable namespace image unchanged");
    Ok(())
}

fn native_namespace_refusal(
    iso: &Path,
    output: &Path,
    cpu: &str,
    mutation: &NamespaceMutation,
) -> Result {
    let disk = super::virtio_namespace::service_disk(
        output,
        super::virtio_namespace::ServiceMedia::Healthy,
    )?;
    native_namespace_refusal_on_disk(iso, output, &disk, cpu, mutation)
}

fn native_namespace_refusal_on_disk(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
    mutation: &NamespaceMutation,
) -> Result {
    let id = format!("native-{}-readonly-refused-{cpu}", mutation.name);
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), true, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &COMMANDS,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, mutation.prefix, mutation.refused, true)?;
            native_owner_verdict(
                log,
                "BNIX_STORAGE_NATIVE_WRITE_FILES ",
                None,
                mutation.refused,
                disk.path(),
            )?;
            ready_verdict(log, cpu == "max")
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} whole disposable image unchanged");
    Ok(())
}

fn native_storage_write(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
) -> Result {
    const INPUT: [(&str, &[u8]); 6] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"rw-write\r"),
        ("storage-rw-write-ok", b"exit 23\r"),
    ];
    let id = format!("native-write-{cpu}");
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), false, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &INPUT,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, "BNIX_STORAGE_WRITE_SERVICE ", WRITE_PUBLISHED, true)?;
            native_owner_verdict(
                log,
                "BNIX_STORAGE_NATIVE_WRITE_FILES ",
                Some(
                    "BNIX_STORAGE_NATIVE_WRITE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=2 persistent_read_bytes=30 persistent_written_bytes=10 retired_open=0 descriptors=0",
                ),
                WRITE_PUBLISHED,
                disk.path(),
            )?;
            if log
                .lines()
                .filter(|&line| line == "storage-rw-write-ok")
                .count()
                != 1
                || log.contains("storage-probe-failed")
            {
                return Err("missing native write syscall evidence".into());
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                INPUT.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} exact committed whole image");
    Ok(())
}

fn native_storage_reopen(
    iso: &Path,
    output: &Path,
    disk: &super::virtio_write::Disk,
    cpu: &str,
) -> Result {
    let mut expected: Vec<u8> = (0..600)
        .map(|index| (index as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    expected[509..519].copy_from_slice(b"BNIX-RANGE");
    let last_line = expected
        .rsplit(|&byte| byte == b'\n')
        .next()
        .expect("fixture payload");
    let prompt = format!("{}bnix> ", String::from_utf8_lossy(last_line));
    let input: [(&str, &[u8]); 6] = [
        COMMANDS[0],
        COMMANDS[1],
        COMMANDS[2],
        COMMANDS[3],
        (MISSING, b"cat /mnt/rootfs/report\r"),
        (&prompt, b"exit 23\r"),
    ];
    let id = format!("native-write-reopen-{cpu}");
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), true, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &input,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, "BNIX_STORAGE_SERVICE ", WRITE_REOPENED, true)?;
            mounted_owner_verdict(
                log,
                Some(
                    "BNIX_STORAGE_NATIVE_FILES owners=1 retired=1 archive_opens=1 persistent_opens=1 persistent_read_bytes=600 retired_open=0 descriptors=0",
                ),
                WRITE_REOPENED,
                disk.path(),
            )?;
            let raw = fs::read(output.join(format!("{id}.serial.log")))?;
            if raw
                .windows(expected.len())
                .filter(|window| *window == expected)
                .count()
                != 1
            {
                return Err(
                    "reopened native file bytes did not match the durable publication".into(),
                );
            }
            ready_verdict_with_count(
                log,
                cpu == "max",
                input.iter().map(|(_, bytes)| bytes.len()).sum(),
            )
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} exact durable whole image unchanged");
    Ok(())
}

fn native_storage_refusal(iso: &Path, output: &Path, cpu: &str) -> Result {
    let disk = super::virtio_namespace::service_disk(
        output,
        super::virtio_namespace::ServiceMedia::Healthy,
    )?;
    let id = format!("native-write-readonly-refused-{cpu}");
    let vars = copy_vars(output, &id)?;
    let (command, endpoint) = late_storage_command(iso, &vars, disk.path(), true, cpu)?;
    let boot = boot_case_with_fault(
        command,
        output,
        &id,
        &COMMANDS,
        false,
        Some(&endpoint),
        |log| {
            super::native_topology_verdict(log, 1)?;
            ap_timer_verdict(log, 1, true)?;
            storage_result_verdict(log, "BNIX_STORAGE_WRITE_SERVICE ", WRITE_REFUSED, true)?;
            native_owner_verdict(
                log,
                "BNIX_STORAGE_NATIVE_WRITE_FILES ",
                None,
                WRITE_REFUSED,
                disk.path(),
            )?;
            ready_verdict(log, cpu == "max")
        },
    );
    verify_guest_media(boot, disk.verify_committed())?;
    println!("PASS {id} whole disposable image unchanged");
    Ok(())
}

fn late_storage_command(
    iso: &Path,
    vars: &Path,
    disk: &Path,
    readonly: bool,
    cpu: &str,
) -> Result<(std::process::Command, super::pci_hotplug::Endpoint)> {
    let endpoint = super::pci_hotplug::Endpoint::create()?;
    let mut command = qemu(iso, vars, 256, 1, true, cpu);
    let path = disk.to_string_lossy().replace(',', ",,");
    let media = if readonly {
        "readonly=on,cache=writeback,werror=report,rerror=report"
    } else {
        "cache=writeback,werror=report,rerror=report"
    };
    command.args(["-device", "pcie-root-port,id=p416rp,bus=pcie.0,addr=0x6,slot=6,chassis=6,bus-reserve=1,mem-reserve=1M,pref64-reserve=1M", "-drive", &format!("if=none,id=pci-probe,format=raw,{media},file={path}"), "-qmp", &endpoint.qemu_argument()]);
    Ok((command, endpoint))
}

fn verify_guest_media(boot: Result, media: Result) -> Result {
    match (boot, media) {
        (Ok(()), result) | (result, Ok(())) => result,
        (Err(guest), Err(disk)) => {
            Err(format!("guest verdict: {guest}; whole-image verdict: {disk}").into())
        }
    }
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
            |log| {
                frozen_tables_verdict(log, example.marker())?;
                sdk_verdict(log, cpu == "max", example)
            },
        )?;
    }
    Ok(())
}

fn ordinary_protection_verdict(log: &str, cpu: &str) -> Result {
    let expected = match cpu {
        "max" => "BNIX_USER_PROTECTIONS smep=1 smap=1",
        "qemu64" => "BNIX_USER_PROTECTIONS smep=0 smap=0",
        _ => return Err("unknown production CPU protection policy".into()),
    };
    let mut lines = log
        .lines()
        .filter(|s| s.starts_with("BNIX_USER_PROTECTIONS"));
    if lines.next() != Some(expected) || lines.next().is_some() {
        return Err(format!("missing or ambiguous production policy {expected}").into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn production_protection_report_is_unique_and_matches_the_cpu() {
    let base = "BNIX_USER_PROTECTIONS smep=0 smap=0";
    let hard = "BNIX_USER_PROTECTIONS smep=1 smap=1";
    for (cpu, right, wrong) in [("max", hard, base), ("qemu64", base, hard)] {
        assert!(ordinary_protection_verdict(right, cpu).is_ok());
        for rejected in [
            "",
            wrong,
            &format!("{right}\n{right}"),
            &format!("{right}\n{wrong}"),
        ] {
            assert!(ordinary_protection_verdict(rejected, cpu).is_err());
        }
    }
}

fn shell_case(
    command: std::process::Command,
    output: &Path,
    id: &str,
    cpu: &str,
    cpus: u8,
) -> Result {
    boot_case(command, output, id, &COMMANDS, |log| {
        super::native_topology_verdict(log, cpus)?;
        ordinary_protection_verdict(log, cpu)?;
        ap_timer_verdict(log, cpus, true)?;
        boot_route_verdict(log, cpus, true)?;
        frozen_tables_verdict(log, INIT_STARTED)?;
        no_device_registry_claim(log)?;
        ready_verdict(log, cpu == "max")
    })
}

fn frozen_tables_verdict(log: &str, execution_marker: &str) -> Result {
    let mut installed = None;
    let mut frozen = false;
    let mut executed = false;
    for line in log.lines() {
        if let Some(fields) = line.strip_prefix("BNIX_VMM_READY ") {
            let root = fields
                .strip_suffix(" nxe=1 wp=1")
                .and_then(|roots| roots.split_once(' '))
                .and_then(|(root, previous)| {
                    let root = super::root_field(root, "root=")?;
                    let previous = super::root_field(previous, "previous=")?;
                    (root != previous).then_some(root)
                });
            if installed.is_some() || root.is_none() {
                return Err("invalid or duplicate installed kernel root".into());
            }
            installed = root;
        }
        if let Some(fields) = line.strip_prefix("BNIX_KERNEL_TABLES_FROZEN ") {
            let roots = fields
                .strip_suffix(" owner=bsp static=1 copy=verified frames=recovered")
                .and_then(|roots| roots.split_once(' '))
                .and_then(|(root, user)| {
                    Some((
                        super::root_field(root, "root=")?,
                        super::root_field(user, "user_root=")?,
                    ))
                });
            if frozen || !roots.is_some_and(|(root, user)| Some(root) == installed && root != user)
            {
                return Err(
                    "missing distinct frozen kernel and user roots or reclaimed frames".into(),
                );
            }
            frozen = true;
        }
        if line == execution_marker {
            if !frozen {
                return Err("native init ran before frozen kernel table ownership".into());
            }
            executed = true;
        }
    }
    if !frozen || !executed {
        return Err("missing frozen kernel table ownership or native execution evidence".into());
    }
    Ok(())
}

fn boot_case(
    command: std::process::Command,
    output: &Path,
    id: &str,
    commands: &[(&str, &[u8])],
    verdict: impl FnOnce(&str) -> Result,
) -> Result {
    boot_case_with_fault(command, output, id, commands, false, None, verdict)
}

fn boot_case_with_fault(
    command: std::process::Command,
    output: &Path,
    id: &str,
    commands: &[(&str, &[u8])],
    allow_user_fault: bool,
    hotplug: Option<&super::pci_hotplug::Endpoint>,
    verdict: impl FnOnce(&str) -> Result,
) -> Result {
    boot_case_with_budget(
        command,
        output,
        id,
        commands,
        BootGate {
            allow_user_fault,
            hotplug,
            timeout: TIMEOUT,
        },
        verdict,
    )
}

struct BootGate<'a> {
    allow_user_fault: bool,
    hotplug: Option<&'a super::pci_hotplug::Endpoint>,
    timeout: Duration,
}

// Every existing ordinary profile uses the default wrapper above. A specific
// caller may supply a bounded host-only readiness budget for a larger workload.
fn boot_case_with_budget(
    mut command: std::process::Command,
    output: &Path,
    id: &str,
    commands: &[(&str, &[u8])],
    gate: BootGate<'_>,
    verdict: impl FnOnce(&str) -> Result,
) -> Result {
    let BootGate {
        allow_user_fault,
        hotplug,
        timeout,
    } = gate;
    let serial_path = output.join(format!("{id}.serial.log"));
    let stderr_path = output.join(format!("{id}.qemu.log"));
    if hotplug.is_some() {
        super::storage_trace(
            &mut command,
            output,
            id,
            super::TraceSource::Hotplug,
            std::env::var_os("BNIX_STORAGE_QEMU_TRACE").as_deref(),
        )?;
    }
    let mut guest = command
        .args(["-serial", "stdio"])
        .stdin(Stdio::piped())
        .stdout(File::create(&serial_path)?)
        .stderr(File::create(&stderr_path)?)
        .spawn()?;
    let started = Instant::now();
    let result = (|| {
        if let Some(endpoint) = hotplug {
            match endpoint.attach(&serial_path, true)? {
                super::pci_hotplug::AttachReply::Confirmed => {}
                super::pci_hotplug::AttachReply::LostAfterDeviceAdd => {
                    return Err("production storage hotplug reply was lost".into());
                }
            }
        }
        let mut input = guest
            .stdin
            .take()
            .ok_or("missing production serial input")?;
        let mut sent = 0;
        let mut next_line = 0;
        loop {
            let bytes = fs::read(&serial_path)?;
            let log = String::from_utf8_lossy(&bytes);
            if log.contains("BNIX_PANIC") || unexpected_exception(&log, allow_user_fault) {
                return Err("fatal diagnostic during production boot".into());
            }
            if let Some(status) = guest.try_wait()? {
                return Err(
                    format!("production guest exited before stop request ({status})").into(),
                );
            }
            if let Some((required, command)) = commands.get(sent) {
                if let Some((number, _)) = log
                    .lines()
                    .enumerate()
                    .skip(next_line)
                    .find(|(_, line)| *line == *required)
                {
                    input.write_all(command)?;
                    input.flush()?;
                    sent += 1;
                    next_line = number + 1;
                }
            }
            if log.split_inclusive('\n').any(|line| {
                line.strip_suffix('\n')
                    .is_some_and(|s| s.strip_suffix('\r').unwrap_or(s) == READY)
            }) {
                if sent != commands.len() {
                    return Err("production guest completed before all CLI input".into());
                }
                return Ok(());
            }
            if started.elapsed() >= timeout {
                return Err(format!("missing production readiness after {timeout:?}").into());
            }
            thread::sleep(Duration::from_millis(50));
        }
    })();
    let _ = guest.kill();
    guest.wait()?;
    // The UART may have appended a diagnostic between the readiness poll
    // and stop. Judge the same closed file that will be archived as evidence.
    let result = result.and_then(|()| {
        let bytes = fs::read(&serial_path)?;
        let log = String::from_utf8_lossy(&bytes);
        terminal_boot(&log, allow_user_fault)?;
        verdict(&log)
    });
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

fn terminal_boot(log: &str, allow_user_fault: bool) -> Result {
    let mut archive = log
        .lines()
        .filter(|line| line.contains("BNIX_INITRAMFS_READY"));
    if archive.next() != Some(ARCHIVE_READY) || archive.next().is_some() {
        return Err("missing or conflicting read-only init archive evidence".into());
    }
    if log
        .lines()
        .take_while(|line| *line != ARCHIVE_READY)
        .any(|line| line == INIT_STARTED || line.starts_with("BNIX_INIT_READY ") || line == READY)
    {
        return Err("native execution preceded init archive validation".into());
    }
    if !log.ends_with('\n')
        || log.lines().next_back() != Some(READY)
        || log.lines().filter(|line| *line == READY).count() != 1
        || log.contains("BNIX_PANIC")
        || unexpected_exception(log, allow_user_fault)
    {
        return Err("production serial did not end with one clean boot verdict".into());
    }
    Ok(())
}

fn user_invalid_opcode(line: &str) -> bool {
    line.starts_with("BNIX_EXCEPTION vector=6 error=0x0 ")
        && line.contains(" cs=0x23 ")
        && line.contains(" df_ist=false ")
}

fn unexpected_exception(log: &str, allow_user_fault: bool) -> bool {
    if !allow_user_fault {
        return log.contains("BNIX_EXCEPTION ");
    }
    // Do not interpret an incomplete UART line as a complete fault record.
    let mut faults = log
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n') && line.starts_with("BNIX_EXCEPTION "));
    match faults.next() {
        None => false,
        Some(line) => !user_invalid_opcode(line) || faults.next().is_some(),
    }
}

fn supervision_verdict(log: &str, expect_smap: bool) -> Result {
    supervision_verdict_with_count(log, expect_smap, 20)
}

fn supervision_verdict_with_count(log: &str, expect_smap: bool, byte_count: usize) -> Result {
    let lines: Vec<_> = log.lines().collect();
    if unexpected_exception(log, true)
        || lines
            .iter()
            .filter(|line| user_invalid_opcode(line))
            .count()
            != 1
        || lines.iter().filter(|&&line| line == BLOCKED).count() != 2
        || lines.iter().filter(|&&line| line == IPC_DELIVERED).count() != 2
        || (expect_smap && !lines.contains(&"BNIX_USER_PROTECTIONS smep=1 smap=1"))
    {
        return Err("incorrect fault attribution or repeated session readiness".into());
    }
    let mut remaining = lines.iter().copied();
    let first_block = lines.iter().position(|&line| line == BLOCKED);
    let fault = lines.iter().position(|line| user_invalid_opcode(line));
    let restart = lines
        .iter()
        .position(|&line| line == "init: native child fault reaped; restarting");
    if !matches!((first_block, fault, restart), (Some(block), Some(fault), Some(restart)) if block < fault && fault < restart)
    {
        return Err("user fault was not between original readiness and restart".into());
    }
    for expected in [
        IPC_DELIVERED,
        BLOCKED,
        "init: native child fault reaped; restarting",
        IPC_DELIVERED,
        BLOCKED,
        "init: native child reaped status=23",
        "BNIX_BOOT_LIFECYCLE spawned=2 reaped=2",
        "BNIX_BOOT_WAIT parked=2",
        "BNIX_INIT_READY abi=1 exit=0 frames=restored",
        READY,
    ] {
        if !remaining.any(|line| line == expected) {
            return Err(format!("missing ordered supervision diagnostic {expected:?}").into());
        }
    }
    let console_prefix =
        format!("BNIX_BOOT_CONSOLE reads={byte_count} bytes={byte_count} idle_ticks=");
    if !lines.iter().any(|line| {
        line.starts_with("BNIX_BOOT_SCHEDULER tasks=3 ") && line.ends_with("frames=restored")
    }) || !lines.iter().any(|line| {
        line.strip_prefix(&console_prefix)
            .is_some_and(|ticks| ticks.parse::<u64>().is_ok_and(|value| value > 0))
    }) {
        return Err("supervision did not conserve process frames or UART input".into());
    }
    Ok(())
}

fn sdk_verdict(log: &str, expect_smap: bool, example: SdkExample) -> Result {
    let mut lines = log.lines();
    if expect_smap && !lines.any(|line| line == "BNIX_USER_PROTECTIONS smep=1 smap=1") {
        return Err("missing SMEP and SMAP on the max CPU".into());
    }
    for marker in [
        ARCHIVE_READY,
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
    native_owner_checkpoint_verdict(log, RO_OWNER_PREFIX, None, "", None)?;
    ready_verdict_with_count(
        log,
        expect_smap,
        COMMANDS.iter().map(|(_, bytes)| bytes.len()).sum(),
    )
}

struct HeapReservation {
    before: u64,
    held: u64,
    allocations_before: u64,
}

fn heap_owner_verdict(log: &str) -> Result<HeapReservation> {
    // Match the native Processes<8> size assertion and the buddy block it owns.
    const OWNER_BLOCK: u64 = 16 * 1024;
    const PREFIX: &str = "BNIX_BOOT_HEAP_OWNER ";
    const NAMES: [&str; 9] = [
        "requested",
        "reserved",
        "live_before",
        "live_held",
        "live_after",
        "free_before",
        "free_after",
        "allocations_before",
        "allocations_after",
    ];
    let mut markers = log.lines().filter_map(|line| line.strip_prefix(PREFIX));
    let marker = markers
        .next()
        .ok_or("missing scheduler heap ownership evidence")?;
    if markers.next().is_some() {
        return Err("duplicate scheduler heap ownership evidence".into());
    }
    let mut fields = marker.split_ascii_whitespace();
    let mut values = [0_u64; NAMES.len()];
    for (name, value) in NAMES.into_iter().zip(&mut values) {
        *value = fields
            .next()
            .and_then(|field| field.split_once('='))
            .filter(|(key, _)| *key == name)
            .and_then(|(_, number)| number.parse().ok())
            .ok_or("invalid scheduler heap ownership field")?;
    }
    let [
        requested,
        reserved,
        before,
        held,
        after,
        free_before,
        free_after,
        allocations_before,
        allocations_after,
    ] = values;
    if fields.next() != Some("stable=1")
        || fields.next().is_some()
        || requested <= OWNER_BLOCK / 2
        || requested > reserved
        || reserved != OWNER_BLOCK
        || reserved > free_before
        || before.checked_add(reserved) != Some(held)
        || before != after
        || free_before != free_after
        || before.checked_add(free_before) != Some(262_144)
        || allocations_before != allocations_after
        || !matches!(
            (log.find(PREFIX), log.find("BNIX_BOOT_LIFECYCLE ")),
            (Some(owner), Some(lifecycle)) if owner < lifecycle
        )
    {
        return Err("scheduler heap reservation or reclamation was not verified".into());
    }
    Ok(HeapReservation {
        before,
        held,
        allocations_before,
    })
}

fn ready_verdict_with_count(log: &str, expect_smap: bool, byte_count: usize) -> Result {
    heap_owner_verdict(log)?;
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
    fn final_serial_rejects_late_diagnostics_and_partial_or_duplicate_readiness() {
        let boot = format!("{ARCHIVE_READY}\r\ninit\r\n{READY}\r\n");
        terminal_boot(&boot, false).unwrap();
        assert!(terminal_boot(&format!("{READY}\n"), false).is_err());
        assert!(terminal_boot(&format!("{ARCHIVE_READY}\n{boot}"), false).is_err());
        assert!(terminal_boot(&boot.replace("ro-nx", "rw-nx"), false).is_err());
        for marker in [INIT_STARTED, "BNIX_INIT_READY abi=1 exit=0 frames=restored"] {
            assert!(terminal_boot(&format!("{marker}\n{boot}"), false).is_err());
        }
        for suffix in ["BNIX_PANIC", "BNIX_AP_REPEAT_WAKE_FAILURE\n", READY, "\n"] {
            assert!(terminal_boot(&format!("{boot}{suffix}"), false).is_err());
        }
        assert!(terminal_boot(&format!("{boot}{READY}\n"), true).is_err());
        assert!(terminal_boot(&format!("BNIX_PANIC\n{boot}"), true).is_err());
        assert!(terminal_boot(&format!("BNIX_EXCEPTION vector=14\n{boot}"), true).is_err());
        assert!(terminal_boot(boot.trim_end(), false).is_err());
    }

    #[test]
    fn frozen_tables_require_exact_installed_root_and_ordered_reclamation() {
        let installed = "BNIX_VMM_READY root=0x3000 previous=0x1000 nxe=1 wp=1";
        let frozen = "BNIX_KERNEL_TABLES_FROZEN root=0x3000 user_root=0x4000 owner=bsp static=1 copy=verified frames=recovered";
        let init = INIT_STARTED;
        let log = format!("{installed}\n{frozen}\n{init}\n");
        let verify = |log: &str| frozen_tables_verdict(log, init);
        assert!(verify(&log).is_ok());
        assert!(verify(&log.replace("previous=0x1000", "previous=0x3000")).is_err());
        assert!(verify(&log.replace("wp=1", "wp=0")).is_err());
        assert!(verify(&log.replace("user_root=0x4000", "user_root=0x3000")).is_err());
        assert!(verify(&log.replace("user_root=0x4000", "user_root=0x4001")).is_err());
        assert!(verify(&log.replace("FROZEN root=0x3000", "FROZEN root=0x5000")).is_err());
        assert!(verify(&log.replace("frames=recovered", "frames=lost")).is_err());
        assert!(verify(&format!("{installed}\n{init}\n{frozen}\n")).is_err());
        assert!(verify(&format!("{installed}\n{frozen}\n{frozen}\n{init}\n")).is_err());
        assert!(verify(&format!("{installed}\n{init}\n")).is_err());
        assert!(verify(&format!("{installed}\n{frozen}\n")).is_err());
        let sample = SdkExample::Cli.marker();
        assert!(
            frozen_tables_verdict(&format!("{installed}\n{frozen}\n{sample}\n"), sample).is_ok()
        );
    }

    #[test]
    fn supervision_requires_exact_user_fault_and_fresh_session() {
        let log = "BNIX_USER_PROTECTIONS smep=1 smap=1\nBNIX_BOOT_IPC delivered=1 bytes=13\nBNIX_BOOT_SESSION_READY console=blocked\nBNIX_EXCEPTION vector=6 error=0x0 rip=0x400000 cs=0x23 frame=0x123 df_ist=false cr2=0x0\ninit: native child fault reaped; restarting\nBNIX_BOOT_IPC delivered=1 bytes=13\nBNIX_BOOT_SESSION_READY console=blocked\ninit: native child reaped status=23\nBNIX_BOOT_LIFECYCLE spawned=2 reaped=2\nBNIX_BOOT_WAIT parked=2\nBNIX_BOOT_CONSOLE reads=20 bytes=20 idle_ticks=5\nBNIX_BOOT_SCHEDULER tasks=3 preemptions=1 frames=restored\nBNIX_INIT_READY abi=1 exit=0 frames=restored\nBNIX_BOOT_OK\n";
        assert!(supervision_verdict(log, true).is_ok());
        assert!(unexpected_exception(log, false));
        assert!(supervision_verdict(&log.replace("cs=0x23", "cs=0x08"), true).is_err());
        assert!(supervision_verdict(&log.replace("reaped=2", "reaped=1"), true).is_err());
        assert!(supervision_verdict(&log.replacen(BLOCKED, "missing", 1), true).is_err());
    }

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
    fn scheduler_owner_requires_the_single_16_kib_heap_class() {
        for (requested, reserved, valid) in [
            (0, 16_384, false),
            (8_192, 8_192, false),
            (8_192, 16_384, false),
            (8_193, 16_384, true),
            (16_384, 16_384, true),
            (16_385, 16_384, false),
            (10_928, 32_768, false),
            (16_385, 32_768, false),
        ] {
            // Keep every accounting field balanced so only the size class can fail.
            let log = format!(
                "BNIX_BOOT_HEAP_OWNER requested={requested} reserved={reserved} \
                 live_before=0 live_held={reserved} live_after=0 free_before=262144 \
                 free_after=262144 allocations_before=0 allocations_after=0 stable=1\n\
                 BNIX_BOOT_LIFECYCLE spawned=1 reaped=1\n"
            );
            assert_eq!(
                heap_owner_verdict(&log).is_ok(),
                valid,
                "requested={requested} reserved={reserved}"
            );
        }
    }

    #[test]
    fn production_ready_requires_native_output_and_scheduler_marker() {
        let boot = "BNIX_USER_PROTECTIONS smep=1 smap=1\ninit: native userspace started\nBNIX_BOOT_IPC delivered=1 bytes=13\nshell: init channel ready\nbnix> \nBNIX_BOOT_SESSION_READY console=blocked\ntty-ok\ncommands: help, echo TEXT, cat PATH, exit [STATUS]\nB-nix OS archive file ready\ncat: open failed\ninit: native child reaped status=23\nBNIX_BOOT_CONSOLE reads=54 bytes=54 idle_ticks=10\nBNIX_BOOT_HEAP_OWNER requested=8704 reserved=16384 live_before=0 live_held=16384 live_after=0 free_before=262144 free_after=262144 allocations_before=0 allocations_after=0 stable=1\nBNIX_BOOT_LIFECYCLE spawned=1 reaped=1\nBNIX_BOOT_WAIT parked=1\nBNIX_BOOT_SCHEDULER tasks=2 preemptions=1 frames=restored\nBNIX_INIT_READY abi=1 exit=0 frames=restored\nBNIX_BOOT_OK\n";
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
        assert!(ready_verdict(&boot.replace("stable=1", "stable=0"), true).is_err());
        assert!(ready_verdict(&boot.replace("live_held=16384", "live_held=16383"), true).is_err());
        assert!(
            ready_verdict(
                &boot.replace("allocations_after=0", "allocations_after=1"),
                true
            )
            .is_err()
        );
        assert!(ready_verdict(&boot.replace("parked=1", "parked=0"), true).is_err());
        assert!(ready_verdict(&boot.replace(IPC_DELIVERED, "missing"), true).is_err());
        assert!(ready_verdict(&boot.replace(IPC_READY, "missing"), true).is_err());
    }
}
