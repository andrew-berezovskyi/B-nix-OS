use std::{
    env,
    fmt::Write as _,
    fs::{File, Metadata, OpenOptions},
    io::{self, Read, Write},
    num::NonZeroU128,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
    process::{Command, Stdio},
};

use bnix_installer_model::{
    Components, Event, Fixture, Keyboard, Locale, Mode, Model, Privacy, Profile, Target, Updates,
    boot_media::{
        self, PATHS, REPORT_BYTES,
        dispatch::{EVIDENCE_BYTES, Evidence, FixtureTimes, Review},
    },
    execution::{Coordinator, Revalidation},
    inventory::{Inventory, StagedFile},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "usage: efi-fixture-dispatch review SHA256SUM TARGET INVENTORY RESERVED_BYTES\n       efi-fixture-dispatch verify|evidence SHA256SUM TARGET INVENTORY RESERVED_BYTES STAGED_TREE REVIEW_TOKEN\n       efi-fixture-dispatch inspect SHA256SUM < EVIDENCE";

#[derive(Clone, Copy, Eq, PartialEq)]
struct TargetStamp {
    device: u64,
    inode: u64,
    length: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl TargetStamp {
    fn from(metadata: Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            length: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }

    fn fixture(self) -> Result<Fixture> {
        Fixture::new(self.inode, self.device, self.length)
            .map_err(|error| format!("invalid disposable target geometry: {error:?}").into())
    }
}

pub(super) fn run() -> Result<()> {
    let args = env::args_os().skip(1).take(8).collect::<Vec<_>>();
    if let [mode, sha256sum] = args.as_slice()
        && mode == "inspect"
    {
        return inspect(provider(Path::new(sha256sum))?);
    }
    let [mode, sha256sum, target_path, inventory, reserve, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let verify = match (mode.to_str(), rest) {
        (Some("review"), []) => None,
        (Some("verify" | "evidence"), [tree, token]) => Some((Path::new(tree), token)),
        _ => return Err(USAGE.into()),
    };
    let sha256sum = provider(Path::new(sha256sum))?;
    let reserve = reserve
        .to_str()
        .filter(|input| input.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|input| input.parse::<u64>().ok())
        .ok_or("reserved bytes must be unsigned decimal")?;
    let target_path = Path::new(target_path);
    let target = pin_regular(target_path)?;
    let stamp = TargetStamp::from(target.metadata()?);
    let fixture = stamp.fixture()?;
    let report = read_exact(Path::new(inventory), REPORT_BYTES as u64)?;
    let expected =
        boot_media::decode(&report).map_err(|error| format!("invalid EFI inventory: {error:?}"))?;
    let review = Review::new(
        fixture,
        reserve,
        FixtureTimes {
            modified: stamp.modified,
            changed: stamp.changed,
        },
        &report,
    )
    .map_err(|error| format!("invalid fixture review: {error:?}"))?;
    let digest_input = review.digest_input();
    let review_digest = sha256(sha256sum, &digest_input)?;
    let token = hex(&review_digest);

    let Some((tree, approved)) = verify else {
        ensure_target(&target, target_path, stamp)?;
        println!(
            "disposable EFI copy fixture device={} inode={} capacity={} reserve={}",
            fixture.revision(),
            fixture.id(),
            fixture.capacity_bytes(),
            reserve
        );
        for (path, file) in PATHS.iter().zip(expected) {
            println!(
                "{} {path} bytes={} sha256={}",
                file.id,
                file.bytes,
                hex(&file.sha256)
            );
        }
        println!("review={token}");
        return Ok(());
    };
    if approved != token.as_str() {
        return Err("review token does not match the target, inventory and reserve".into());
    }
    ensure_target(&target, target_path, stamp)?;

    let staged = PATHS
        .iter()
        .zip(expected.iter())
        .map(|(path, entry)| {
            let bytes = read_exact(&tree.join(path), entry.bytes)
                .map_err(|error| format!("staged EFI file {path}: {error}"))?;
            let digest = sha256(sha256sum, &bytes)?;
            Ok((bytes, digest))
        })
        .collect::<Result<Vec<_>>>()?;
    let staged_files = expected
        .iter()
        .zip(staged.iter())
        .map(|(entry, (bytes, _))| StagedFile {
            id: entry.id,
            bytes,
        })
        .collect::<Vec<_>>();

    let mut wizard = wizard(fixture)?;
    let reviewed = wizard
        .review()
        .map_err(|error| format!("fixture review failed: {error:?}"))?;
    wizard
        .apply(Event::ApprovePlan(reviewed))
        .map_err(|error| format!("fixture approval failed: {error:?}"))?;
    let (operation, lease) = review_digest.split_at(16);
    let mut coordinator = Coordinator::begin(wizard, ticket_id(operation)?)
        .map_err(|error| format!("fixture approval refused: {error:?}"))?;
    let request = coordinator
        .revalidation_ticket()
        .ok_or("fixture revalidation ticket absent")?;
    ensure_target(&target, target_path, stamp)?;
    coordinator
        .revalidate(
            request,
            Revalidation::Granted {
                observed: fixture,
                lease: ticket_id(lease)?,
            },
        )
        .map_err(|error| format!("fixture identity refused: {error:?}"))?;

    let mut digests = staged.iter();
    let ready = coordinator
        .start_with_inventory(
            Inventory {
                expected: &expected,
                staged: &staged_files,
                reserved_bytes: reserve,
            },
            |bytes| {
                // The model checks the ordered immutable slices supplied in this call.
                let (source, digest) = digests
                    .next()
                    .expect("digest for each supplied staged file");
                assert!(core::ptr::eq(bytes, source.as_slice()));
                *digest
            },
        )
        .map_err(|error| format!("fixture ticket refused: {error:?}"))?;
    if mode == "evidence" {
        let evidence = Evidence::from_execution(&ready, review, |canonical| {
            // The review token was already hashed over these exact bytes.
            assert_eq!(canonical, digest_input);
            review_digest
        })
        .map_err(|error| format!("fixture evidence refused: {error:?}"))?;
        io::stdout().lock().write_all(&evidence.encode())?;
        return Ok(());
    }
    println!(
        "verified disposable EFI copy ticket operation={} lease={} files={} required_bytes={} remaining_bytes={}",
        ready.ticket().operation(),
        ready
            .ticket()
            .lease()
            .ok_or("fixture execution lease absent")?,
        ready.files().count(),
        ready.fit().required_bytes,
        ready.fit().remaining_bytes
    );
    Ok(())
}

fn inspect(sha256sum: &Path) -> Result<()> {
    let mut bytes = Vec::new();
    io::stdin()
        .take(EVIDENCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let mut digest_error = None;
    let evidence = Evidence::decode(&bytes, |canonical| match sha256(sha256sum, canonical) {
        Ok(digest) => digest,
        Err(error) => {
            digest_error = Some(error);
            [0; 32]
        }
    });
    if let Some(error) = digest_error {
        return Err(error);
    }
    let evidence = evidence.map_err(|error| format!("invalid fixture evidence: {error:?}"))?;
    let review = evidence.review();
    let files = boot_media::decode(review.inventory())
        .map_err(|error| format!("invalid EFI inventory: {error:?}"))?;
    let fixture = review.fixture();
    println!(
        "verified EFI fixture evidence device={} inode={} capacity={} reserve={} required_bytes={} remaining_bytes={} review={}",
        fixture.revision(),
        fixture.id(),
        fixture.capacity_bytes(),
        review.reserve(),
        evidence.fit().required_bytes,
        evidence.fit().remaining_bytes,
        hex(&evidence.digest())
    );
    for (path, file) in PATHS.iter().zip(files) {
        println!(
            "{} {path} bytes={} sha256={}",
            file.id,
            file.bytes,
            hex(&file.sha256)
        );
    }
    Ok(())
}

fn provider(path: &Path) -> Result<&Path> {
    if !path.is_absolute() || !path.is_file() {
        return Err("supply the absolute path to trusted sha256sum".into());
    }
    Ok(path)
}

fn wizard(fixture: Fixture) -> Result<Model<'static>> {
    let mut model = Model::new();
    for event in [
        Event::Continue,
        Event::ChooseLocale(Locale::English),
        Event::ChooseKeyboard(Keyboard::Us),
        Event::ChooseMode(Mode::Install),
        Event::ChooseComponents(Components::Base),
        Event::ChooseTarget(Target::Disposable(fixture)),
        Event::Continue,
        Event::ChooseProfile(
            Profile::new("fixture", "bnix-fixture")
                .map_err(|error| format!("invalid fixture profile: {error:?}"))?,
        ),
        Event::ChoosePrivacy(Privacy::LocalOnly),
        Event::ChooseUpdates(Updates::Offline),
    ] {
        model
            .apply(event)
            .map_err(|error| format!("fixture planning failed: {error:?}"))?;
    }
    Ok(model)
}

fn ticket_id(bytes: &[u8]) -> Result<NonZeroU128> {
    Ok(NonZeroU128::new(u128::from_le_bytes(bytes.try_into()?)).unwrap_or(NonZeroU128::MIN))
}

fn ensure_target(target: &File, path: &Path, expected: TargetStamp) -> Result<()> {
    let current = pin_regular(path)?;
    if TargetStamp::from(target.metadata()?) != expected
        || TargetStamp::from(current.metadata()?) != expected
    {
        return Err("disposable target changed during verification".into());
    }
    Ok(())
}

fn pin_regular(path: &Path) -> Result<File> {
    const O_PATH: i32 = 0o10000000;
    const O_NOFOLLOW: i32 = 0o400000;
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | O_NOFOLLOW)
        .open(path)?;
    if !handle.metadata()?.is_file() {
        return Err("expected a local regular fixture file".into());
    }
    Ok(handle)
}

fn read_exact(path: &Path, length: u64) -> Result<Vec<u8>> {
    let handle = pin_regular(path)?;
    if handle.metadata()?.len() != length {
        return Err("file length differs from the fixture inventory".into());
    }
    let file = File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
    let mut bytes = Vec::new();
    file.take(length + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != length {
        return Err("file length differs from the fixture inventory".into());
    }
    Ok(bytes)
}

fn sha256(program: &Path, bytes: &[u8]) -> Result<[u8; 32]> {
    let mut child = Command::new(program)
        .env_clear()
        .arg("--binary")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let written = child.stdin.take().expect("piped stdin").write_all(bytes);
    let output = child.wait_with_output()?;
    written?;
    let raw = output
        .stdout
        .strip_suffix(b" *-\n")
        .filter(|digest| digest.len() == 64);
    let Some(raw) = raw.filter(|_| output.status.success()) else {
        return Err("sha256sum failed to return one digest".into());
    };
    let raw = str::from_utf8(raw)?;
    if !raw
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("sha256sum returned a malformed digest".into());
    }
    let mut digest = [0; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&raw[index * 2..index * 2 + 2], 16)?;
    }
    Ok(digest)
}

fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(output, "{byte:02x}").expect("String writes do not fail");
    }
    output
}
