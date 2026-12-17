#!/usr/bin/env python3
"""Verify first-run preference files across disposable Linux CLI processes."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("example", type=Path)
    parser.add_argument("--flock", type=Path, required=True)
    args = parser.parse_args()
    tool = args.example.resolve(strict=True)
    flock = args.flock.resolve(strict=True)

    with tempfile.TemporaryDirectory(prefix="bnix-first-run-fixture-") as scratch:
        store = Path(scratch) / "store"
        store.mkdir(mode=0o700)
        draft = store / "draft.bin"
        applied = store / "confirmed.bin"

        def command(*action, identity="42"):
            return [tool, flock, store, identity, *action]

        def run(*action, error=None, identity="42"):
            result = subprocess.run(
                command(*action, identity=identity), capture_output=True, text=True, timeout=10
            )
            if error is None:
                assert result.returncode == 0, result.stderr
                return result.stdout.strip()
            assert result.returncode != 0 and error in result.stderr, result.stderr
            assert not result.stdout, result.stdout

        run("draft", error="draft absent")
        run("confirmed", error="confirmation absent")
        simple = run("save", "absent", "ukrainian", "-")
        assert simple == run("draft")
        first = simple.split()[-1]
        run("confirm", first, error="MissingKeyboard")
        run("save", "absent", "english", "us", error="Conflict")
        assert not applied.exists()
        assert draft.read_bytes().hex() == first

        second = run("save", first, "ukrainian", "us").split()[-1]
        run("confirm", second, identity="1", error="WrongInstallation")
        run("confirm", first, error="MissingKeyboard")
        review = run("confirm", second)
        assert review == run("confirmed")
        assert review.startswith("confirmed revision 2 ")
        assert applied.read_bytes().hex() == second
        before = applied.stat()
        assert run("confirm", second) == review
        assert applied.stat().st_ino == before.st_ino
        assert applied.stat().st_mtime_ns == before.st_mtime_ns

        children = [
            subprocess.Popen(
                command("save", second, language, "ukrainian"),
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            for language in ("english", "ukrainian")
        ]
        reports = [child.communicate(timeout=10) for child in children]
        assert sorted(child.returncode for child in children) == [0, 1], reports
        winner = next(output.strip() for output, error in reports if not error)
        assert winner == run("draft")
        assert winner.startswith("draft revision 3 ")
        assert any("Conflict" in error for _, error in reports)
        assert run("confirmed") == review
        assert applied.read_bytes().hex() == second
        run("confirm", second, error="Stale")
        assert run("confirmed") == review

        winner_token = winner.split()[-1]
        impostor = bytearray.fromhex(winner_token)
        impostor[9] = 2 if impostor[9] == 1 else 1
        run("confirm", impostor.hex(), error="Stale")
        assert run("confirmed") == review
        result = run("confirm", winner_token)
        assert result == run("confirmed")
        assert result.startswith("confirmed revision 3 ")
        assert applied.read_bytes() == draft.read_bytes()
        assert set(store.iterdir()) == {draft, applied}

        # Malformed entries must fail rather than appear absent or be repaired.
        invalid = Path(scratch) / "non-regular"
        invalid.mkdir(mode=0o700)
        (invalid / "draft.bin").symlink_to(draft)
        for kind in ("symlink", "fifo"):
            output = subprocess.run(
                [tool, flock, invalid, "42", "save", "absent", "english", "us"],
                capture_output=True, text=True, timeout=10,
            )
            assert output.returncode != 0 and "regular file" in output.stderr, (kind, output)
            assert not output.stdout
            (invalid / "draft.bin").unlink()
            if kind == "symlink":
                os.mkfifo(invalid / "draft.bin")
        assert run("confirmed") == result

    print("First-run fixture: restored draft revision 1 in a separate process")
    print("First-run fixture: confirmed revision 2 and acknowledged identical retry")
    print("First-run fixture: exactly one competing save won revision 3")
    print("First-run fixture: stale and wrong exact bytes refused; reopened confirmation 3")


if __name__ == "__main__":
    main()
