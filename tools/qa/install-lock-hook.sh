#!/usr/bin/env bash
# Install the same check in this repository's common Git hook directory.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
hook_directory=$(git rev-parse --git-path hooks)
hook="$hook_directory/pre-push"
if [[ -L "$hook" ]] || { [[ -e "$hook" ]] && ! cmp -s tools/qa/check-lock.sh "$hook"; }; then
    printf 'Existing pre-push hook at %s. Call bash tools/qa/check-lock.sh --pre-push from that hook.\n' "$hook" >&2
    exit 1
fi
mkdir -p -- "$hook_directory"
cp -- tools/qa/check-lock.sh "$hook"
chmod +x -- "$hook"
