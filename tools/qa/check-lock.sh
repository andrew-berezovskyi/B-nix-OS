#!/usr/bin/env bash
# Verify Cargo's resolution of a working tree or the exact refs being pushed.
set -euo pipefail

verify_tree() {
    # Legacy and presentation branches can have no Rust workspace.
    if [[ ! -f Cargo.toml ]]; then
        return
    fi
    if [[ ! -f rust-toolchain.toml ]]; then
        printf 'A Rust workspace requires a tracked rust-toolchain.toml file.\n' >&2
        return 1
    fi
    if ! command -v cargo >/dev/null && [[ -f "$HOME/.cargo/env" ]]; then
        source "$HOME/.cargo/env"
    fi
    local manifest workspace
    for manifest in Cargo.toml sdk/rust-cli/Cargo.toml sdk/ui-components/Cargo.toml; do
        if [[ ! -f "$manifest" ]]; then
            continue
        fi
        workspace=$(dirname -- "$manifest")
        if [[ ! -f "$workspace/Cargo.lock" ]]; then
            printf 'A locked build requires %s/Cargo.lock.\n' "$workspace" >&2
            return 1
        fi
        cargo metadata --manifest-path "$manifest" --locked --offline --format-version 1 >/dev/null || return
    done
}

verify_snapshot() (
    set -euo pipefail
    snapshot=$(mktemp -d)
    trap 'rm -r -- "$snapshot"' EXIT
    tar -xf - -C "$snapshot"
    cd "$snapshot"
    verify_tree
)

verify_ref() {
    local commit
    commit=$(git rev-parse --verify "$1^{commit}")
    printf 'Checking Cargo.lock for %s\n' "$commit" >&2
    case "$(uname -s)" in
        MINGW*|MSYS*|CYGWIN*)
            git archive "$commit" | MSYS2_ARG_CONV_EXCL='*' wsl.exe --exec bash -c "$(declare -f verify_tree verify_snapshot); verify_snapshot"
            ;;
        *) git archive "$commit" | verify_snapshot ;;
    esac
}

if [[ "${0##*/}" == pre-push || "${1:-}" == --pre-push ]]; then
    declare -A checked=()
    while read -r local_ref local_oid _remote_ref _remote_oid; do
        if [[ "$local_ref" == '(delete)' || ${checked[$local_oid]+set} ]]; then
            continue
        fi
        # Non-commit tags cannot contain a Cargo workspace.
        if ! git rev-parse --verify "$local_oid^{commit}" >/dev/null 2>&1; then
            continue
        fi
        verify_ref "$local_oid" </dev/null
        checked[$local_oid]=1
    done
elif [[ $# == 2 && "$1" == --ref ]]; then
    verify_ref "$2"
elif [[ $# == 0 ]]; then
    verify_tree
else
    printf 'Usage: %s [--ref COMMIT | --pre-push]\n' "${0##*/}" >&2
    exit 2
fi
