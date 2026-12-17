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

            def signed(sequence):
                statement = root / f"{sequence}.statement"
                signature = root / f"{sequence}.signature"
                envelope = root / f"{sequence}.envelope"
                statement.write_bytes(
                    b"BNIXTRST\x01" + repo + bytes(1)
                    + struct.pack("<QQQ", sequence, 100, 130)
                    + hashlib.sha256(index_data).digest()
                )
                run_openssl("pkeyutl", "-provider", "default", "-sign", "-rawin",
                            "-inkey", private, "-in", statement, "-out", signature)
                common = [openssl, repo.hex(), "stable", key_id.hex(), public, statement, index]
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
            private.unlink()
        finally:
            os.umask(previous_umask)

        def activate(mode, signed_files=latest, now=105, pinned_repo=repo, expected=None):
            statement, envelope = signed_files
            result = subprocess.run(
                [tool, "activate", flock, store, openssl, pinned_repo.hex(), "stable",
                 key_id.hex(), public, str(now), "30", "30", mode, statement,
                 index, envelope, "stable", manifest],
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
        verify_archive(file=too_large, expected="16 MiB")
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
    print(*answers, version_check, sep="\n")
    print("Signed catalogue activated; bootstrap/resume, scope, clock, tampering and rollback checks passed")


if __name__ == "__main__":
    main()
