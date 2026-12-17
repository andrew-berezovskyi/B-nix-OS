#!/usr/bin/env bash
# Build and control one local preview without changing network configuration.
set -euo pipefail

action=${1:-run}
port=${2:-47835}
size=${3:-720p}
language=${4:-en}
if [[ ! "$port" =~ ^[1-9][0-9]{0,4}$ ]] || (( port > 65535 )); then
    printf 'Choose a port from 1 to 65535.\n' >&2
    exit 2
fi
case "$size" in 720p|1080p) ;; *) printf 'Choose 720p or 1080p.\n' >&2; exit 2 ;; esac
case "$language" in en|uk) ;; *) printf 'Choose en or uk.\n' >&2; exit 2 ;; esac

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
repo=$PWD
binary=$repo/target/release/xtask
state=$repo/target/bnix/desktop-live/$port

build() {
    if ! command -v cargo >/dev/null && [[ -f "$HOME/.cargo/env" ]]; then
        source "$HOME/.cargo/env"
    fi
    if ! command -v cargo >/dev/null; then
        printf 'Cargo is required in this Linux distribution. Install Rustup, then retry.\n' >&2
        exit 1
    fi
    CARGO_TARGET_DIR="$repo/target" cargo build --locked --release -p xtask
}

stop() {
    local pid executable
    if ! read -r pid < "$state/pid" || [[ ! "$pid" =~ ^[1-9][0-9]*$ ]] || [[ ! -r "/proc/$pid/cmdline" ]]; then
        printf 'No managed Desktop Preview is running on port %s.\n' "$port"
        return 0
    fi
    local -a args
    mapfile -d '' -t args < "/proc/$pid/cmdline"
    executable=$(readlink -- "/proc/$pid/exe") || return 0
    if [[ ${args[0]:-} != "$binary" || ${args[1]:-} != desktop-live || ${args[2]:-} != "$port" ||
        ( "$executable" != "$binary" && "$executable" != "$binary (deleted)" ) ]]; then
        printf 'The PID record does not identify this preview. No process was stopped.\n' >&2
        return 1
    fi
    kill -TERM "$pid"
}

case "$action" in
    prepare) build ;;
    run) build; exec "$binary" desktop-live "$port" "$size" "$language" ;;
    serve)
        mkdir -p -- "$state"
        exec 9>"$state/launch.lock"
        flock -n 9 || { printf 'A managed preview already owns this port.\n' >&2; exit 1; }
        exec >"$state/server.log" 2>&1
        printf '%s\n' "$$" > "$state/pid"
        exec "$binary" desktop-live "$port" "$size" "$language"
        ;;
    stop)
        if [[ -f "$state/pid" ]]; then stop; else printf 'No managed Desktop Preview is registered on port %s.\n' "$port"; fi
        ;;
    *) printf 'Usage: bash tools/desktop-preview.sh [run|prepare|serve|stop] [PORT] [720p|1080p] [en|uk]\n' >&2; exit 2 ;;
esac
