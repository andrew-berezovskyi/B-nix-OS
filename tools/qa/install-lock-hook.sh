#!/usr/bin/env bash
# Install the same check in this repository's common Git hook directory.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
if git config --get core.hooksPath >/dev/null; then
    printf 'Git has a custom core.hooksPath. Add bash tools/qa/check-lock.sh --pre-push to the repository hook.\n' >&2
    exit 1
fi
hook_directory="$(git rev-parse --path-format=absolute --git-common-dir)/hooks"
hook="$hook_directory/pre-push"

known_hook() {
    local revision
    if cmp -s tools/qa/check-lock.sh "$hook"; then
        return 0
    fi
    while read -r revision; do
        if cmp -s "$hook" <(git show "$revision:tools/qa/check-lock.sh"); then
            return 0
        fi
    done < <(git log --diff-filter=AM --format=%H -- tools/qa/check-lock.sh)
    return 1
}

if [[ -L "$hook" ]] || { [[ -e "$hook" ]] && ! known_hook; }; then
    printf 'Existing pre-push hook at %s. Call bash tools/qa/check-lock.sh --pre-push from that hook.\n' "$hook" >&2
    exit 1
fi
mkdir -p -- "$hook_directory"
cp -- tools/qa/check-lock.sh "$hook"
chmod +x -- "$hook"
