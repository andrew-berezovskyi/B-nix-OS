# First-run preference persistence fixture

This x86-64 Linux or WSL example stores first-run language and keyboard choices
in a disposable private directory. Use a freshly created, service-owned local
directory and the trusted util-linux `flock` executable. All processes using
that directory must cooperate with the same lock. The directory and its
ancestors must stay under the fixture operator's control. The installation ID
is a caller-selected nonzero decimal fixture ID.

```sh
cargo build --locked --offline -p bnix-installer-model --example first-run-fixture
tool="$PWD/target/debug/examples/first-run-fixture"
directory=$(mktemp -d)
"$tool" /usr/bin/flock "$directory" 42 save absent ukrainian -
first=$("$tool" /usr/bin/flock "$directory" 42 draft | awk '{print $NF}')
"$tool" /usr/bin/flock "$directory" 42 save "$first" ukrainian us
"$tool" /usr/bin/flock "$directory" 42 draft
```

Review the printed choices. To confirm that exact draft, supply the displayed
token in a separate process and read the saved confirmation back.

```sh
"$tool" /usr/bin/flock "$directory" 42 confirm "$REVIEWED_TOKEN"
"$tool" /usr/bin/flock "$directory" 42 confirmed
```

Both files use the model's canonical draft bytes. A subsequent draft leaves
the previous confirmed preferences in place until an explicit confirmation
succeeds. Each update compares exact bytes under a directory lock before
writing to a private temporary file, syncing it, replacing its fixed record
and syncing the directory. A visible record may remain after a failed sync.
On such an error, reload through the same anchored and synchronized read path
before retrying. Repeating an exact current confirmation rechecks the draft
and synchronizes the confirmed record without replacing it.

The example writes only its fixture records. The native settings service,
account creation, actual application of preferences, and testing after power
loss remain separate work.

```sh
python3 crates/bnix-installer-model/examples/first-run-fixture/test-fixture.py \
  "$tool" --flock /usr/bin/flock
```
