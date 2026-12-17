use std::fs;

use bnix_initramfs::{Archive, MAGIC, MAX_BYTES, crc32};

use super::{Profile, Result, image_with_archive, test_case};

pub(super) fn pack(files: &[(&[u8], &[u8])]) -> Result<Vec<u8>> {
    let archive = encode(files)?;
    Archive::parse(&archive).map_err(|error| format!("cannot pack initramfs: {error:?}"))?;
    Ok(archive)
}

fn encode(files: &[(&[u8], &[u8])]) -> Result<Vec<u8>> {
    let mut bytes = Vec::from(MAGIC.as_slice());
    bytes.extend(u32::try_from(files.len())?.to_le_bytes());
    for &(path, data) in files {
        if bytes.len() + 8 + 4 > MAX_BYTES
            || path.len() > MAX_BYTES - bytes.len() - 8 - 4
            || data.len() > MAX_BYTES - bytes.len() - 8 - 4 - path.len()
        {
            return Err("initramfs exceeds the boot length limit".into());
        }
        bytes.extend(u16::try_from(path.len())?.to_le_bytes());
        bytes.extend([0, 0]);
        bytes.extend(u32::try_from(data.len())?.to_le_bytes());
        bytes.extend(path);
        bytes.extend(data);
    }
    seal(&mut bytes);
    Ok(bytes)
}

fn seal(bytes: &mut Vec<u8>) {
    bytes.extend(crc32(bytes).to_le_bytes());
}

const REJECTIONS: [(&str, &str); 7] = [
    ("initramfs-checksum", "initramfs archive rejected: Checksum"),
    (
        "initramfs-truncated",
        "initramfs archive rejected: Truncated",
    ),
    ("initramfs-duplicate", "initramfs archive rejected: Order"),
    ("initramfs-traversal", "initramfs archive rejected: Path"),
    ("initramfs-no-init", "initramfs missing /sbin/init"),
    ("initramfs-bad-elf", "native init: Format(Header)"),
    (
        "initramfs-oversize",
        "initramfs module size outside boot limit",
    ),
];

pub(super) fn expected_rejection(id: &str) -> Option<&'static str> {
    REJECTIONS
        .iter()
        .find_map(|&(case, expected)| (case == id).then_some(expected))
}

pub(super) fn test_rejections(profile: Profile) -> Result {
    let output = profile.output();
    let programs = output.join("cargo").join(super::TARGET).join("release");
    let init = fs::read(programs.join("bnix-init"))?;
    let kernel = programs.join("bnix-kernel");
    let mut corrupted = pack(&[(b"sbin/init", &init)])?;
    let last = corrupted.len() - 5;
    corrupted[last] ^= 1;
    let mut truncated = corrupted[..last].to_vec();
    seal(&mut truncated);
    let archives = [
        corrupted,
        truncated,
        encode(&[(b"sbin/init", &init), (b"sbin/init", b"duplicate")])?,
        encode(&[(b"sbin/../init", &init)])?,
        pack(&[(b"sbin/other", &init)])?,
        pack(&[(b"sbin/init", b"bad executable")])?,
        vec![0; MAX_BYTES + 1],
    ];
    for ((case, _), archive) in REJECTIONS.into_iter().zip(archives) {
        let iso = image_with_archive(&kernel, &output.join(case), &archive, None)?;
        test_case(profile, &iso, case, 1, true, 256)?;
    }
    Ok(())
}

pub(super) fn rejection_verdict(serial: &str, status: Option<i32>, expected: &str) -> Result {
    if status != Some(35)
        || serial.matches("BNIX_PANIC ").count() != 1
        || !serial.lines().any(|line| line == expected)
        || serial.contains("BNIX_EXCEPTION ")
        || serial.contains("init: native userspace started")
        || serial.contains("BNIX_INIT_READY ")
        || serial.contains(super::READY)
    {
        return Err(
            format!("expected initramfs boot refusal with QEMU exit 35 and {expected:?}").into(),
        );
    }
    Ok(())
}
