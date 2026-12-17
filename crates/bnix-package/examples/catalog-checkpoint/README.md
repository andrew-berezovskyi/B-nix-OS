# Local catalogue checkpoint provider

This Linux/WSL example provides the compare-and-persist operation for `catalog_trust::Pending::activate`. Use a provisioned, service-owned private directory on a local Linux filesystem with support for file and directory synchronization. The directory and its parents must be trusted and stable. Every service writer for that directory must obey the same advisory lock. Supply an absolute path to the trusted util-linux `flock` executable. Use an existing checkpoint from trusted storage for normal updates. Bootstrap is explicit for first enrollment.

Each repository and coverage channel has one derived filename. The file holds the exact 98-byte canonical checkpoint statement. The provider rejects invalid lengths, malformed framing, unexpected scope, nonregular entries, and insecure directory or record permissions. Only a missing directory entry is reported as absent. The standalone `compare` command expects the caller to have already verified the proposed checkpoint. It does not verify a signature, authorize packages, or perform native activation.

```sh
cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  compare /usr/bin/flock "$CHECKPOINT_DIRECTORY" "$REPOSITORY_HEX" stable bootstrap accepted.bin

cargo run --locked --offline -p bnix-package --example catalog-checkpoint -- \
  read /usr/bin/flock "$CHECKPOINT_DIRECTORY" "$REPOSITORY_HEX" stable
```

A normal update substitutes a file containing the exact previous checkpoint for `bootstrap`. The read command writes the exact current checkpoint bytes to standard output and exits unsuccessfully if the checkpoint is unavailable.

## Lock and durability

The provider keeps a directory descriptor open and resolves its bounded filenames under that directory through `/proc/self/fd`. Each call separately opens the anchored directory inode and gives `flock` a duplicate of the new descriptor. Linux associates the lock with that open file description, so the parent retains the lock after the child exits and until the parent closes its guard. Separate calls have separate lock descriptions even when using one provider. [flock(2)](https://man7.org/linux/man-pages/man2/flock.2.html) · [flock(1)](https://man7.org/linux/man-pages/man1/flock.1.html)

The provider compares the exact prior checkpoint or absence while locked. It writes a fresh private regular file, synchronizes its contents, atomically renames it within the anchored directory, and synchronizes the directory before returning success. An identical candidate still requires the comparison and synchronization. If publication or synchronization returns an error, no success is acknowledged and the caller must reload the current checkpoint before proceeding. A crash before rename can leave a staging file, which is never interpreted as a checkpoint. [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html) · [fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)

An activation adapter passes the prior and candidate values from `Pending::activate` into `Store::compare_and_persist` and maps only `Ok(true)` to an activation acknowledgement. Preserve any I/O error in the service diagnostic. The standalone command proves neither native installation nor recovery after power loss.

The opt-in tests use fresh private directories on the local Linux filesystem. Run them with `BNIX_TEST_FLOCK=/usr/bin/flock cargo test --locked --offline -p bnix-package --example catalog-checkpoint -- --ignored`.
