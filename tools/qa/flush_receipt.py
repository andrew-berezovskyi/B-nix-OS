"""Validate completed VirtIO FLUSH requests independently of timeout reports."""

import re


def completion_end(row, *, failed, previous_end=0):
    """Require one status-bearing completion and return its final guest TSC."""
    expected = "status=Some(1) result=RequestError" if failed else "status=Some(0) result=Complete"
    match = re.fullmatch(
        r"BNIX_VIRTIO_FLUSH_TIMING begin_tsc=([0-9]{1,20}) end_tsc=Some\(([0-9]{1,20})\) "
        r"polls=([0-9]{1,10}) used_start=([0-9]{1,5}) used_last=Some\(([0-9]{1,5})\) "
        + re.escape(expected) +
        r" deadline_tsc=Some\(([0-9]{1,20})\) timeout=None deadline_resampled=([01])", row)
    if match is None:
        raise ValueError("FLUSH lacks the expected completion status")
    start, end, polls, used, last, deadline, resampled = map(int, match.groups())
    # A late completion can win without resampling. The reverse is impossible.
    if not (previous_end <= start <= end < 2**64 and start < deadline < 2**64
            and (not resampled or deadline <= end) and 0 < polls <= 1 << 24
            and used < 65536 and last == (used + 1) % 65536):
        raise ValueError("invalid FLUSH clock or completion cursor")
    return end
