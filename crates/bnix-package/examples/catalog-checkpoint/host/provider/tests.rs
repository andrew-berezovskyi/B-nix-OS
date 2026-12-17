use super::*;
use bnix_package::{
    catalog_index::Releases,
    catalog_trust::{Baseline, Evidence, Policy},
};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    num::NonZeroU64,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink},
    path::PathBuf,
    process::{self, Command, Stdio},
    sync::{
        Barrier,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

const SCOPE: Scope = Scope {
    repository: [0x5d; 32],
    channel: Channel::Stable,
};

fn checkpoint(sequence: u64) -> Checkpoint {
    Checkpoint {
        scope: SCOPE,
        sequence: NonZeroU64::new(sequence).unwrap(),
        issued_at: 100,
        expires_at: 130,
        index_sha256: [sequence as u8; 32],
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "bnix-checkpoint-test-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create private test directory: {error}"),
            }
        }
    }

    fn store(&self) -> Store {
        let flock = std::env::var_os("BNIX_TEST_FLOCK").expect("set BNIX_TEST_FLOCK");
        Store::open(&self.0, Path::new(&flock)).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove only the fresh test directory");
    }
}

#[test]
#[ignore = "requires explicitly selected util-linux flock and a local Linux filesystem"]
fn persists_exact_checkpoint_and_rejects_stale_or_conflicting_updates() -> io::Result<()> {
    let scratch = Scratch::fresh();
    let store = scratch.store();
    let old = checkpoint(1);
    let new = checkpoint(2);
    assert_eq!(store.current(SCOPE)?, None);
    let statement = old.encode_statement().unwrap();
    let pending = Policy {
        scope: SCOPE,
        max_age_seconds: NonZeroU64::new(30).unwrap(),
        max_validity_seconds: NonZeroU64::new(30).unwrap(),
    }
    .prepare(
        Evidence {
            statement: &statement,
            index: b"BNIX-CATALOG\t1\tstable\tpartial\n",
        },
        Releases {
            manifests: &[],
            original: &[],
            channels: &[],
        },
        101,
        Baseline::Bootstrap,
        |_| true,
        |_| old.index_sha256,
    )
    .unwrap();
    let active = pending
        .activate(101, |expected, candidate| {
            matches!(
                store.compare_and_persist(SCOPE, expected, candidate),
                Ok(true)
            )
        })
        .unwrap();
    assert_eq!(active.checkpoint(), old);
    assert!(store.compare_and_persist(SCOPE, Some(old), old)?);
    assert!(!store.compare_and_persist(SCOPE, None, new)?);
    assert!(store.compare_and_persist(SCOPE, Some(old), new)?);
    assert!(!store.compare_and_persist(SCOPE, Some(old), checkpoint(3))?);
    assert!(store.compare_and_persist(SCOPE, Some(new), old).is_err());
    assert!(
        store
            .compare_and_persist(
                SCOPE,
                Some(new),
                Checkpoint {
                    index_sha256: [4; 32],
                    ..new
                }
            )
            .is_err()
    );
    assert_eq!(scratch.store().current(SCOPE)?, Some(new));
    assert_eq!(
        fs::read(store.directory.anchor().join(record_name(SCOPE)))?,
        new.encode_statement().unwrap()
    );
    assert_eq!(fs::read_dir(&scratch.0)?.count(), 1);
    Ok(())
}

#[test]
#[ignore = "requires explicitly selected util-linux flock and a local Linux filesystem"]
fn malformed_wrong_scope_and_symlink_checkpoints_are_never_bootstrap() -> io::Result<()> {
    let scratch = Scratch::fresh();
    let store = scratch.store();
    let path = store.directory.anchor().join(record_name(SCOPE));
    let foreign = Checkpoint {
        scope: Scope {
            channel: Channel::Beta,
            ..SCOPE
        },
        ..checkpoint(1)
    };
    assert!(store.compare_and_persist(SCOPE, None, foreign).is_err());
    assert_eq!(store.current(SCOPE)?, None);
    for bytes in [b"partial".as_slice(), &foreign.encode_statement().unwrap()] {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?
            .write_all(bytes)?;
        assert!(store.current(SCOPE).is_err());
        assert!(
            store
                .compare_and_persist(SCOPE, None, checkpoint(1))
                .is_err()
        );
        assert_eq!(fs::read(&path)?, bytes);
        fs::remove_file(&path)?;
    }
    symlink("missing-target", &path)?;
    assert!(store.current(SCOPE).is_err());
    assert!(
        store
            .compare_and_persist(SCOPE, None, checkpoint(1))
            .is_err()
    );
    assert!(fs::symlink_metadata(&path)?.file_type().is_symlink());
    Ok(())
}

#[test]
#[ignore = "requires explicitly selected util-linux flock and a local Linux filesystem"]
fn competing_calls_share_the_directory_lock_and_only_one_matches() -> io::Result<()> {
    let scratch = Scratch::fresh();
    let store = scratch.store();
    let original = checkpoint(1);
    assert!(store.compare_and_persist(SCOPE, None, original)?);
    let start = Barrier::new(2);
    let (a, b) = thread::scope(|thread| {
        let a = thread.spawn(|| {
            start.wait();
            store.compare_and_persist(SCOPE, Some(original), checkpoint(2))
        });
        let b = thread.spawn(|| {
            start.wait();
            store.compare_and_persist(SCOPE, Some(original), checkpoint(3))
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    let a = a?;
    let b = b?;
    assert_ne!(a, b);
    assert_eq!(
        store.current(SCOPE)?,
        Some(checkpoint(if a { 2 } else { 3 }))
    );
    assert_eq!(fs::read_dir(&scratch.0)?.count(), 1);
    Ok(())
}

#[test]
#[ignore = "requires explicitly selected util-linux flock and a local Linux filesystem"]
fn exact_read_only_query_holds_the_directory_lock_through_its_callback() -> io::Result<()> {
    let scratch = Scratch::fresh();
    let store = scratch.store();
    let original = checkpoint(1);
    assert!(store.compare_and_persist(SCOPE, None, original)?);

    let competing_lock = || {
        let descriptor = File::open(store.directory.anchor())?;
        Command::new(std::env::var_os("BNIX_TEST_FLOCK").expect("set BNIX_TEST_FLOCK"))
            .env_clear()
            .args(["-x", "-n", "-E", "77", "0"])
            .stdin(Stdio::from(descriptor))
            .status()
    };
    let result = store.with_durable_checkpoint(original, |current| {
        assert_eq!(current, original);
        competing_lock()
    })??;
    assert_eq!(result.code(), Some(77));
    assert!(competing_lock()?.success());
    assert_eq!(store.current(SCOPE)?, Some(original));
    Ok(())
}

#[test]
#[ignore = "requires explicitly selected util-linux flock and a local Linux filesystem"]
fn an_open_store_keeps_checkpoint_io_on_the_original_directory_inode() -> io::Result<()> {
    let scratch = Scratch::fresh();
    let path = scratch.0.join("trusted");
    let moved = scratch.0.join("moved");
    fs::DirBuilder::new().mode(0o700).create(&path)?;
    let flock = std::env::var_os("BNIX_TEST_FLOCK").expect("set BNIX_TEST_FLOCK");
    let store = Store::open(&path, Path::new(&flock))?;
    fs::rename(&path, &moved)?;
    fs::DirBuilder::new().mode(0o700).create(&path)?;
    assert!(store.compare_and_persist(SCOPE, None, checkpoint(1))?);
    assert_eq!(store.current(SCOPE)?, Some(checkpoint(1)));
    assert_eq!(fs::read_dir(&path)?.count(), 0);
    assert_eq!(fs::read_dir(&moved)?.count(), 1);
    Ok(())
}
