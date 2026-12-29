"""Identify retained native nested-create bytes independently of guest verdicts.

The runner pins the initial and published SHA-256 values in
xtask/src/vm/production.rs. CI archive 18161839287 supplied the staged sample.
It matches the initial image with only LBAs 79..83 from the published image.
An exact match says nothing about when the device acknowledged the operation.
"""

import hashlib

SIZE = 4096 * 512
STATES = {
    "0c3590bf36eca9c3ba84cc1931c89d6718fab31e13d95d1a9615e018c80a8995": "exact-initial",
    "c18ca86e9a322d940738252710cea100abb4123aa6dd43951b206c1191de5c80": "exact-published",
    "6a377e65a00293ab4e1da64544775106114296b457e5979bebec0a3d4faa2c15": "exact-staged-with-generation-12-slots",
}


def verify(file):
    """Read one caller-validated binary stream. Leave it open at EOF."""
    file.seek(0)
    digest = hashlib.sha256()
    size = 0
    for chunk in iter(lambda: file.read(128 * 1024), b""):
        digest.update(chunk)
        size += len(chunk)
    sha = digest.hexdigest()
    state = STATES.get(sha, "unknown") if size == SIZE else "unknown"
    return {"sha256": sha, "size_bytes": size, "nested_create_bytes": state}
