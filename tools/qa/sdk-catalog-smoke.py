#!/usr/bin/env python3
"""Verify the SDK archive with an ephemeral signed catalogue for the guest smoke test."""

import argparse
import hashlib
import os
from pathlib import Path
import stat
import struct
import subprocess
import tempfile


PACKAGE = "org.bnix.sdk.hello"
VERSION = "0.1.0"
MAX_ARCHIVE_BYTES = 16 * 1024 * 1024
MAX_MANIFEST_BYTES = 64 * 1024


def checked(*command, env=None):
    result = subprocess.run(command, env=env, capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise RuntimeError(f"{Path(command[0]).name} failed: {result.stderr.strip()}")
    return result.stdout.strip()


def capture_regular(path, limit):
    descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(descriptor, "rb") as source:
        metadata = os.fstat(source.fileno())
        if not stat.S_ISREG(metadata.st_mode) or not 0 < metadata.st_size <= limit:
            raise ValueError(f"Unexpected SDK file type or size: {path}")
        data = source.read(limit + 1)
        if not data or len(data) > limit:
            raise ValueError(f"SDK file exceeds its capture limit: {path}")
        return data


def check_archive(report, output, providers, openssl, flock, root):
    original = capture_regular(report / "cli/manifest.tsv", MAX_MANIFEST_BYTES)
    raw = capture_regular(report / "hello-bnix.bnpkg", MAX_ARCHIVE_BYTES)
    manifest = root / "sdk.manifest"
    archive = root / "sdk.bnpkg"
    manifest.write_bytes(original)
    archive.write_bytes(raw)
    store = root / "checkpoint"
    store.mkdir(mode=0o700)
    index = root / "catalog.index"
    manifest_sha = hashlib.sha256(original).hexdigest()
    index.write_bytes(
        b"BNIX-CATALOG\t1\tstable\tcomplete\n"
        + f"release\t{PACKAGE}\t{VERSION}\tstable\t{len(original)}\t{manifest_sha}\n".encode()
    )
    repository = hashlib.sha256(b"B-nix OS disposable SDK catalogue").digest()
    key_id = hashlib.sha256(b"B-nix OS disposable SDK signing fixture").digest()
    private = root / "ephemeral.pem"
    public = root / "public.der"
    statement = root / "catalog.statement"
    signature = root / "catalog.signature"
    envelope = root / "catalog.envelope"
    statement.write_bytes(
        b"BNIXTRST\x01" + repository + bytes(1) + struct.pack("<QQQ", 1, 100, 130)
        + hashlib.sha256(index.read_bytes()).digest()
    )
    env = {"OPENSSL_CONF": "/dev/null"}
    checked(openssl, "genpkey", "-provider", "default", "-algorithm", "ED25519",
            "-out", private, env=env)
    checked(openssl, "pkey", "-provider", "default", "-in", private,
            "-pubout", "-outform", "DER", "-out", public, env=env)
    checked(openssl, "pkeyutl", "-provider", "default", "-sign", "-rawin",
            "-inkey", private, "-in", statement, "-out", signature, env=env)
    private.unlink()
    checked(providers / "catalog-envelope", "wrap", openssl, repository.hex(),
            "stable", key_id.hex(), public, statement, index, signature, envelope)

    checkpoint = providers / "catalog-checkpoint"
    common = [flock, store, openssl, repository.hex(), "stable", key_id.hex(), public,
              "105", "30", "30"]
    print(checked(checkpoint, "activate", *common, "bootstrap", statement, index, envelope,
                  "stable", manifest))
    plan = [*common, statement, index, envelope, PACKAGE,
            VERSION, "user", "2.0.0", "0", "1", PACKAGE, VERSION]
    expected = (
        "Catalogue sequence 1: verified dependency plan (archives=1, payload_files=1)\n"
        f"install {PACKAGE} {VERSION} (stable)"
    )
    actual = checked(checkpoint, "verify-plan", *plan, archive, "stable", manifest)
    if actual != expected:
        raise ValueError(f"Unexpected SDK dependency plan: {actual}")
    print(actual)

    export = [checkpoint, "export-plan-entry", *plan]
    exported = subprocess.run([*export, archive, "stable", manifest],
                              capture_output=True, timeout=30, check=True)
    elf = exported.stdout
    if elf != capture_regular(report / "cli/bin/hello-bnix", MAX_ARCHIVE_BYTES):
        raise ValueError("Verified plan executable differs from the SDK staging output")

    changed = root / "changed.bnpkg"
    changed.write_bytes(raw[:-1] + bytes([raw[-1] ^ 1]))
    negative = subprocess.run(
        [*export, changed, "stable", manifest], capture_output=True, timeout=30
    )
    if (negative.returncode == 0 or negative.stdout
            or b'Digest { path: "bin/hello-bnix" }' not in negative.stderr):
        raise ValueError(f"Tampered SDK archive did not fail on its payload digest: {negative.stderr!r}")
    print("Same-length archive payload mutation rejected without executable output.")

    keep = subprocess.run(
        [checkpoint, "export-plan-entry", *common, statement, index, envelope, PACKAGE,
         VERSION, "user", "2.0.0", "1", "0", manifest, "stable", manifest],
        capture_output=True, timeout=30,
    )
    if (keep.returncode == 0 or keep.stdout
            or b"no new executable entry for its root release" not in keep.stderr):
        raise ValueError(f"Keep-only plan did not refuse an executable export: {keep.stderr!r}")
    print("Keep-only plan has no archive executable to export.")

    with tempfile.TemporaryDirectory(prefix=".bnix-sdk-elf-", dir=output.parent) as staging:
        candidate = Path(staging) / "elf"
        with candidate.open("xb") as target:
            target.write(elf)
            target.flush()
            os.fsync(target.fileno())
        os.link(candidate, output)
    print(f"Extracted verified SDK ELF SHA-256 {hashlib.sha256(elf).hexdigest()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report_directory", type=Path)
    parser.add_argument("provider_directory", type=Path)
    parser.add_argument("output_elf", type=Path)
    parser.add_argument("--openssl", type=Path, required=True)
    parser.add_argument("--flock", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="bnix-sdk-signed-catalog-") as root:
        check_archive(args.report_directory, args.output_elf, args.provider_directory,
                      args.openssl, args.flock, Path(root))


if __name__ == "__main__":
    main()
