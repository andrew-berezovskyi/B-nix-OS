#!/usr/bin/env python3
"""Exercise signed local catalogue activation on a disposable private directory."""
import argparse
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkpoint_example", type=Path)
    parser.add_argument("--envelope", type=Path, required=True)
    parser.add_argument("--openssl", type=Path, required=True)
    parser.add_argument("--flock", type=Path, required=True)
    args = parser.parse_args()

    tool = args.checkpoint_example.resolve(strict=True)
    envelope_tool = args.envelope.resolve(strict=True)
    openssl = args.openssl.resolve(strict=True)
    flock = args.flock.resolve(strict=True)
    repo = bytes(range(32))
    key_id = bytes(range(32, 64))
    artwork = b"readme"
    content = bytes(range(256)) * 1024
    manifest_data = (
        b"BNIX-PACKAGE\t1\nid\treader\nversion\t1.0.0\narch\tx86_64\n"
        b"kind\tlibrary\nscope\tuser\nmin-os\t1.0.0\ntitle\tReader\n"
        b"description\tReader fixture\npublisher\tB-nix\ncategory\tutilities\n"
        b"license\tExample\nentry\t-\nicon\t-\n"
        + b"file\tdoc/reader\tdata\t6\t" + hashlib.sha256(artwork).hexdigest().encode() + b"\n"
        + b"file\tlib/reader\tdata\t262144\t" + hashlib.sha256(content).hexdigest().encode() + b"\n"
    )

    def pack(original, payload=artwork + content):
        return b"BNIXPKGA\x01" + struct.pack("<I", len(original)) + original + payload

    index_data = (
        b"BNIX-CATALOG\t1\tstable\tcomplete\nrelease\treader\t1.0.0\tstable\t"
        + str(len(manifest_data)).encode() + b"\t"
        + hashlib.sha256(manifest_data).hexdigest().encode() + b"\n"
    )

    with tempfile.TemporaryDirectory(prefix="bnix-test-activate-") as root:
        root = Path(root)
        store = root / "store"
        store.mkdir(mode=0o700)
        index = root / "catalog.index"
        manifest = root / "reader.manifest"
        index.write_bytes(index_data)
        partial_index = root / "partial.index"
        partial_index.write_bytes(index_data.replace(b"complete", b"partial"))
        plan_root_data = manifest_data.replace(
            b"file\tdoc/", b"dep\truntime\t1.0.0\nfile\tdoc/", 1
        )
        runtime_data = manifest_data.replace(b"reader", b"runtime")
        plan_root = root / "plan-reader.manifest"
        runtime = root / "runtime.manifest"
        missing_root = root / "missing-reader.manifest"
        plan_root.write_bytes(plan_root_data)
        runtime.write_bytes(runtime_data)
        missing_root.write_bytes(plan_root_data.replace(b"runtime\t1.0.0", b"runtime\t9.0.0"))

        def make_plan_index(path, root_manifest):
            with path.open("xb") as output:
                output.write(b"BNIX-CATALOG\t1\tstable\tcomplete\n")
                for name, source in [("reader", root_manifest), ("runtime", runtime)]:
                    data = source.read_bytes()
                    output.write(
                        f"release\t{name}\t1.0.0\tstable\t{len(data)}\t".encode()
                        + hashlib.sha256(data).hexdigest().encode() + b"\n"
                    )

        plan_index = root / "plan.index"
        missing_index = root / "missing.index"
        make_plan_index(plan_index, plan_root)
        make_plan_index(missing_index, missing_root)
        manifest.write_bytes(manifest_data)
        archive = root / "reader.bnpkg"
        archive_data = pack(manifest_data)
        archive.write_bytes(archive_data)
        private = root / "ephemeral.pem"
        public = root / "public.der"
        previous_umask = os.umask(0o077)
        try:
            provider = [openssl]
            environment = {"OPENSSL_CONF": "/dev/null"}

            def run_openssl(*command):
                subprocess.run(
                    [*provider, *command], env=environment, check=True, capture_output=True
                )

            run_openssl("genpkey", "-provider", "default", "-algorithm", "ED25519", "-out", private)
            run_openssl("pkey", "-provider", "default", "-in", private, "-pubout", "-outform", "DER", "-out", public)

            def signed(sequence, index_path=index):
                statement = root / f"{sequence}.statement"
                signature = root / f"{sequence}.signature"
                envelope = root / f"{sequence}.envelope"
                statement.write_bytes(
                    b"BNIXTRST\x01" + repo + bytes(1)
                    + struct.pack("<QQQ", sequence, 100, 130)
                    + hashlib.sha256(index_path.read_bytes()).digest()
                )
                run_openssl("pkeyutl", "-provider", "default", "-sign", "-rawin",
                            "-inkey", private, "-in", statement, "-out", signature)
                common = [openssl, repo.hex(), "stable", key_id.hex(), public, statement, index_path]
                subprocess.run(
                    [envelope_tool, "wrap", *common, signature, envelope],
                    check=True, capture_output=True,
                )
                assert envelope.read_bytes() == b"BNIXSIGN\x01\x01" + key_id + signature.read_bytes()
                subprocess.run(
                    [envelope_tool, "verify", *common, envelope],
                    check=True, capture_output=True,
                )
                return statement, envelope

            latest = signed(2)
            older = signed(1)
            newer = signed(3)
            partial = signed(4, partial_index)
            plan_signed = signed(5, plan_index)
            missing_signed = signed(6, missing_index)
            private.unlink()
        finally:
            os.umask(previous_umask)

        def activate(mode, signed_files=latest, now=105, pinned_repo=repo, expected=None, index_path=index, releases=("stable", manifest)):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, "activate", flock, store, openssl, pinned_repo.hex(), "stable",
                 key_id.hex(), public, str(now), "30", "30", mode, statement,
                 index_path, envelope, *releases],
                capture_output=True, text=True,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
            else:
                assert result.returncode != 0 and expected in result.stderr, result.stderr

        def offer(package="reader", version="1.0.0", signed_files=latest,
                  now=105, pinned_repo=repo, expected=None):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, "offer", flock, store, openssl, pinned_repo.hex(), "stable",
                 key_id.hex(), public, str(now), "30", "30", statement, index, envelope,
                 package, "user", version, "stable", manifest],
                capture_output=True, text=True,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and expected in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        def verify_archive(package="reader", release="1.0.0", version="1.0.0",
                           signed_files=latest, file=archive, expected=None):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, "verify-archive", flock, store, openssl, repo.hex(), "stable",
                 key_id.hex(), public, "105", "30", "30", statement, index, envelope,
                 package, release, "user", version, file, "stable", manifest],
                capture_output=True, text=True, timeout=15,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and expected in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        def write_installed(filename, original=manifest_data):
            path = root / filename
            path.write_bytes(original)
            return path

        current = write_installed("current.manifest")
        old = write_installed(
            "old.manifest", manifest_data.replace(b"version\t1.0.0", b"version\t0.5.0")
        )
        ahead = write_installed(
            "ahead.manifest", manifest_data.replace(b"version\t1.0.0", b"version\t2.0.0")
        )
        unknown = write_installed(
            "unknown.manifest", manifest_data.replace(b"id\treader", b"id\tunknown")
        )

        def updates(*installed, version="1.0.0", signed_files=latest,
                    index_path=index, expected=None):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, "updates", flock, store, openssl, repo.hex(), "stable",
                 key_id.hex(), public, "105", "30", "30", statement, index_path, envelope,
                 "user", version, str(len(installed)), *installed, "stable", manifest],
                capture_output=True, text=True, timeout=15,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and expected in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        plan_releases = ("stable", plan_root, "stable", runtime)

        def dependency_plan(*installed, package="reader", version="1.0.0", os_version="1.0.0",
                            signed_files=plan_signed, index_path=plan_index,
                            releases=plan_releases, expected=None):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, "plan", flock, store, openssl, repo.hex(), "stable",
                 key_id.hex(), public, "105", "30", "30", statement, index_path, envelope,
                 package, version, "user", os_version, str(len(installed)), *installed, *releases],
                capture_output=True, text=True, timeout=15,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and expected in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        dependency_plan(expected="no durable checkpoint")
        plan_reader_package = root / "planned-reader.bnpkg"
        plan_runtime_package = root / "planned-runtime.bnpkg"
        plan_reader_bytes = pack(plan_root_data)
        plan_runtime_bytes = pack(runtime_data)
        plan_reader_package.write_bytes(plan_reader_bytes)
        plan_runtime_package.write_bytes(plan_runtime_bytes)
        reader_tuple = ("reader", "1.0.0", plan_reader_package)
        runtime_tuple = ("runtime", "1.0.0", plan_runtime_package)
        both_archives = (reader_tuple, runtime_tuple)

        def verify_plan(*installed, archives=both_archives, os_version="1.0.0",
                        signed_files=plan_signed, index_path=plan_index,
                        releases=plan_releases, expected=None, mode="verify-plan"):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, mode, flock, store, openssl, repo.hex(), "stable",
                 key_id.hex(), public, "105", "30", "30", statement, index_path, envelope,
                 "reader", "1.0.0", "user", os_version, str(len(installed)), str(len(archives)),
                 *installed, *(value for archive in archives for value in archive), *releases],
                capture_output=True, text=True, timeout=20,
            )
            if expected is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and expected in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        verify_plan(expected="no durable checkpoint")
        updates(current, expected="no durable checkpoint")
        verify_archive(expected="no durable checkpoint")
        offer(expected="no durable checkpoint")
        assert not list(store.iterdir())
        activate("resume", expected="no checkpoint to resume")
        activate("bootstrap", now=99, expected="NotYetValid")
        activate("bootstrap", now=130, expected="Expired")
        activate("bootstrap", pinned_repo=bytes(32), expected="pinned repository or channel")
        manifest.write_bytes(manifest_data.replace(b"title\tReader", b"title\tViewer"))
        activate("bootstrap", expected="Digest")
        manifest.write_bytes(manifest_data)
        index.write_bytes(index_data.replace(b"complete", b"partial"))
        activate("bootstrap", expected="IndexDigest")
        index.write_bytes(index_data)
        envelope = latest[1]
        original_envelope = envelope.read_bytes()
        forged_envelope = original_envelope[:-1] + bytes([original_envelope[-1] ^ 1])
        envelope.write_bytes(forged_envelope)
        manifest.unlink()
        activate("bootstrap", expected="signature verification failed")
        manifest.write_bytes(b"invalid release manifest")
        activate("bootstrap", expected="signature verification failed")
        envelope.write_bytes(original_envelope)
        manifest.write_bytes(manifest_data)
        assert not list(store.iterdir())

        activate("bootstrap")
        activate("bootstrap", expected="checkpoint changed")
        activate("resume")
        activate("resume", signed_files=older, expected="Rollback")
        (record,) = store.iterdir()
        previous_bytes = record.read_bytes()
        before = record.stat()
        answers = [offer(), offer(version="0.9.0"), offer(package="missing")]
        assert answers == [
            "Catalogue sequence 2: available reader 1.0.0 (stable)",
            "Catalogue sequence 2: incompatible reader 1.0.0 (stable)",
            "Catalogue sequence 2: absent missing",
        ], answers
        offer(signed_files=newer, expected="not the current durable checkpoint")
        offer(signed_files=older, expected="not the current durable checkpoint")
        offer(now=130, expected="Expired")
        offer(pinned_repo=bytes(32), expected="pinned repository or channel")
        manifest.write_bytes(manifest_data.replace(b"title\tReader", b"title\tViewer"))
        offer(expected="Digest")
        manifest.write_bytes(manifest_data)
        version_check = verify_archive()
        assert version_check == "Catalogue sequence 2: verified archive reader 1.0.0 (2 payload files)"
        verify_archive(release="2.0.0", expected="UnknownRelease")
        verify_archive(package="other", expected="UnknownRelease")
        verify_archive(version="0.9.0", expected="IneligibleRelease")
        verify_archive(signed_files=newer, expected="not the current durable checkpoint")
        verify_archive(signed_files=older, expected="not the current durable checkpoint")
        update_rows = [
            updates(old, unknown), updates(current), updates(ahead),
            updates(old, version="0.9.0"),
        ]
        assert update_rows == [
            "Catalogue sequence 2: update report\navailable reader 0.5.0 -> 1.0.0\nunknown unknown 1.0.0",
            "Catalogue sequence 2: update report\ncurrent reader 1.0.0",
            "Catalogue sequence 2: update report\nahead reader 2.0.0",
            "Catalogue sequence 2: update report\nblocked reader 0.5.0",
        ], update_rows
        updates(current, signed_files=newer, expected="not the current durable checkpoint")
        updates(current, signed_files=older, expected="not the current durable checkpoint")
        updates(current, current, expected="InstalledOrder")
        updates(unknown, current, expected="InstalledOrder")
        foreign = write_installed("foreign.manifest", manifest_data.replace(b"scope\tuser", b"scope\tsystem"))
        updates(foreign, expected="WrongScope")
        invalid = write_installed("invalid.manifest", b"invalid installed evidence")
        updates(current, invalid, expected="installed manifest 2")
        installed_link = root / "installed-link"
        installed_link.symlink_to(current)
        updates(current, installed_link, expected="local regular files")
        installed_fifo = root / "installed-fifo"
        os.mkfifo(installed_fifo)
        updates(current, installed_fifo, expected="local regular files")
        padded = root / "padded.manifest"
        with padded.open("xb") as data:
            data.truncate(64 * 1024)
        updates(*[padded] * 33, expected="installed manifest 33: input exceeds its size limit")
        assert current.read_bytes() == manifest_data
        assert archive.read_bytes() == archive_data
        archive.write_bytes(pack(manifest_data.replace(b"title\tReader", b"title\tViewer")))
        verify_archive(expected="ManifestMismatch")
        archive.write_bytes(archive_data[:-1] + bytes([archive_data[-1] ^ 1]))
        verify_archive(expected='Digest { path: "lib/reader" }')
        archive.write_bytes(archive_data[:-1])
        verify_archive(expected="TruncatedPayload")
        archive.write_bytes(archive_data + b"!")
        verify_archive(expected="TrailingBytes")
        archive.write_bytes(archive_data)
        alias = root / "symlink.bnpkg"
        alias.symlink_to(archive)
        verify_archive(file=alias, expected="local regular files")
        fifo = root / "fifo.bnpkg"
        os.mkfifo(fifo)
        verify_archive(file=fifo, expected="local regular files")
        too_large = root / "large.bnpkg"
        with too_large.open("xb") as data:
            data.truncate(16 * 1024 * 1024 + 1)
        verify_archive(file=too_large, expected="size limit")
        envelope.write_bytes(forged_envelope)
        manifest.unlink()
        activate("resume", expected="signature verification failed")
        offer(expected="signature verification failed")
        verify_archive(file=root / "missing.bnpkg", expected="signature verification failed")
        saved = subprocess.check_output([tool, "read", flock, store, repo.hex(), "stable"])
        assert saved == latest[0].read_bytes()
        assert list(store.iterdir()) == [record]
        after = record.stat()
        assert (before.st_ino, before.st_mtime_ns, before.st_ctime_ns) == (
            after.st_ino, after.st_mtime_ns, after.st_ctime_ns
        )
        assert record.read_bytes() == previous_bytes
        updates(current, expected="signature verification failed")
        envelope.write_bytes(original_envelope)
        manifest.write_bytes(manifest_data)
        activate("resume", signed_files=partial, index_path=partial_index)
        partial_checkpoint = record.read_bytes()
        partial_update = updates(current, signed_files=partial, index_path=partial_index)
        assert partial_update == "Catalogue sequence 4: update report\nunknown reader 1.0.0"
        assert record.read_bytes() == partial_checkpoint
        dependency_plan(signed_files=partial, index_path=partial_index,
                        releases=("stable", manifest), expected="complete signed catalogue coverage")
        verify_plan(archives=(), signed_files=partial, index_path=partial_index,
                    releases=("stable", manifest), expected="complete signed catalogue coverage")
        verify_plan(expected="not the current durable checkpoint")
        dependency_plan(expected="not the current durable checkpoint")
        assert record.read_bytes() == partial_checkpoint

        activate("resume", signed_files=plan_signed, index_path=plan_index, releases=plan_releases)
        plan_checkpoint = record.read_bytes()
        plans = [dependency_plan(), dependency_plan(plan_root, runtime), dependency_plan(old)]
        assert plans == [
            "Catalogue sequence 5: dependency plan\ninstall runtime 1.0.0 (stable)\ninstall reader 1.0.0 (stable)",
            "Catalogue sequence 5: dependency plan\nkeep runtime 1.0.0 (stable)\nkeep reader 1.0.0 (stable)",
            "Catalogue sequence 5: dependency plan\ninstall runtime 1.0.0 (stable)\nupgrade reader 1.0.0 (stable)",
        ], plans
        verified_plans = [
            verify_plan(),
            verify_plan(plan_root, runtime, archives=()),
            verify_plan(old, runtime, archives=(reader_tuple,)),
        ]
        assert verified_plans == [
            "Catalogue sequence 5: verified dependency plan (archives=2, payload_files=4)"
            "\ninstall runtime 1.0.0 (stable)\ninstall reader 1.0.0 (stable)",
            "Catalogue sequence 5: verified dependency plan (archives=0, payload_files=0)"
            "\nkeep runtime 1.0.0 (stable)\nkeep reader 1.0.0 (stable)",
            "Catalogue sequence 5: verified dependency plan (archives=1, payload_files=2)"
            "\nkeep runtime 1.0.0 (stable)\nupgrade reader 1.0.0 (stable)",
        ], verified_plans
        verify_plan(archives=(reader_tuple,), expected="missing archive for runtime")
        verify_plan(mode="export-plan-entry", archives=(reader_tuple,),
                    expected="missing archive for runtime")
        verify_plan(mode="export-plan-entry", expected="no new executable entry for its root release")
        plan_runtime_package.write_bytes(plan_runtime_bytes[:-1] + bytes([plan_runtime_bytes[-1] ^ 1]))
        verify_plan(mode="export-plan-entry", expected='Digest { path: "lib/runtime" }')
        plan_runtime_package.write_bytes(plan_runtime_bytes)
        verify_plan(plan_root, runtime, expected="outside the install and upgrade steps")
        verify_plan(archives=(reader_tuple, reader_tuple), expected="strictly increasing")
        verify_plan(archives=(("reader", "1.0.0", plan_runtime_package),
                              ("runtime", "1.0.0", plan_reader_package)),
                    expected="does not match its declared package and version")
        old_package = root / "older-reader.bnpkg"
        old_package.write_bytes(pack(old.read_bytes()))
        verify_plan(archives=(("reader", "0.5.0", old_package), runtime_tuple),
                    expected="archive version differs from the plan for reader")
        verify_plan(os_version="0.5.0", expected="MinimumOs")
        verify_plan(archives=(reader_tuple,) * 17, expected="up to 16 archive tuples")
        large = root / "large-plan-archive.bnpkg"
        with large.open("xb") as data:
            data.truncate(9 * 1024 * 1024)
        verify_plan(archives=(("reader", "1.0.0", large), ("runtime", "1.0.0", large)),
                    expected="plan archive 2: input exceeds its size limit")

        def oversized_file_inventory(original):
            files = b"".join(
                f"file\tlib/file-{i:02}\tdata\t1\t".encode()
                + hashlib.sha256(b"X").hexdigest().encode() + b"\n"
                for i in range(65)
            )
            return pack(original.split(b"file\t", 1)[0] + files, b"X" * 65)

        scratch_reader = root / "scratch-reader.bnpkg"
        scratch_runtime = root / "scratch-runtime.bnpkg"
        scratch_reader.write_bytes(oversized_file_inventory(plan_root_data))
        scratch_runtime.write_bytes(oversized_file_inventory(runtime_data))
        verify_plan(archives=(("reader", "1.0.0", scratch_reader),
                              ("runtime", "1.0.0", scratch_runtime)),
                    expected="128 payload files in total")
        plan_reader_package.write_bytes(pack(plan_root_data.replace(b"title\tReader", b"title\tChanged")))
        verify_plan(expected="ManifestMismatch")
        plan_reader_package.write_bytes(plan_reader_bytes[:-1] + bytes([plan_reader_bytes[-1] ^ 1]))
        verify_plan(expected='Digest { path: "lib/reader" }')
        plan_reader_package.write_bytes(plan_reader_bytes)
        assert plan_runtime_package.read_bytes() == plan_runtime_bytes
        dependency_plan(ahead, expected="Downgrade")
        dependency_plan(old, old, expected="InstalledOrder")
        dependency_plan(os_version="0.5.0", expected="MinimumOs")
        dependency_plan(package="missing", expected="Missing")
        consumer = write_installed(
            "consumer.manifest",
            runtime_data.replace(b"runtime", b"consumer").replace(
                b"file\tdoc/", b"dep\treader\t0.5.0\nfile\tdoc/", 1
            ),
        )
        dependency_plan(consumer, old, expected='Graph(Version { consumer: "consumer"')
        assert record.read_bytes() == plan_checkpoint
        assert list(store.iterdir()) == [record]

        missing_releases = ("stable", missing_root, "stable", runtime)
        activate("resume", signed_files=missing_signed, index_path=missing_index,
                 releases=missing_releases)
        dependency_plan(signed_files=missing_signed, index_path=missing_index,
                        releases=missing_releases, expected="Missing { catalog_parent: Some")
        assert record.read_bytes() == missing_signed[0].read_bytes()
    print(*answers, version_check, *update_rows, partial_update, *plans, *verified_plans, sep="\n")
    print("Signed catalogue activated; bootstrap/resume, scope, clock, tampering and rollback checks passed")


if __name__ == "__main__":
    main()
