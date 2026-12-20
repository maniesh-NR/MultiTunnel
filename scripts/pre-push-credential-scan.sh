#!/usr/bin/env bash
# MultiTunnel pre-push credential scan — thin wrapper around the Rust
# scanner (`mt-credential-scanner`), the SINGLE scanning implementation.
# All patterns, whitelists and redaction live there; this script only
# selects the scan mode and propagates the exit code. Matched credential
# material is never printed by either layer (E91 I04/I05).
#
# Modes:
#   pre-push hook (ref lines on stdin): scan each outgoing range
#     `<remote>..<local>` (new refs: every object reachable from local).
#   --range A..B      scan the exact outgoing object set of a rev-list range
#   --objects REV     scan every blob reachable from REV
#   --staged          scan staged blobs from the index (default)
#   <paths...>        scan working-tree paths
#   --verbose         verbose findings (still redacted)
#
# The scanner binary is resolved as: $MT_CREDENTIAL_SCANNER, then
# target/release, then target/debug, then `cargo run` from the repo root.
set -uo pipefail

ROOT="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"
BIN=""
if [[ -n "${MT_CREDENTIAL_SCANNER:-}" ]]; then
    BIN="$MT_CREDENTIAL_SCANNER"
elif [[ -x "$ROOT/target/release/mt-credential-scanner" ]]; then
    BIN="$ROOT/target/release/mt-credential-scanner"
elif [[ -x "$ROOT/target/debug/mt-credential-scanner" ]]; then
    BIN="$ROOT/target/debug/mt-credential-scanner"
fi

scan() {
    if [[ -n "$BIN" ]]; then
        "$BIN" "$@"
    else
        cargo run --quiet --locked --manifest-path "$ROOT/Cargo.toml" \
            -p mt-credential-scanner -- "$@"
    fi
}

VERBOSE=()
RANGE=""
OBJECTS=""
PATHS=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --verbose) VERBOSE=(--verbose); shift ;;
        --staged|--staged-only) shift ;;
        --range) RANGE="${2:?--range needs a value}"; shift 2 ;;
        --objects) OBJECTS="${2:?--objects needs a value}"; shift 2 ;;
        *) PATHS+=("$1"); shift ;;
    esac
done

# Pre-push stdin: "<local ref> <local sha> <remote ref> <remote sha>" lines.
# Only consulted when nothing else was selected and stdin is not a TTY.
if [[ -z "$RANGE" && -z "$OBJECTS" && ${#PATHS[@]} -eq 0 && ! -t 0 ]]; then
    STATUS=0
    SAW_RANGE=0
    ZERO="0000000000000000000000000000000000000000"
    while read -r _local_ref local_sha _remote_ref remote_sha _rest || [[ -n "${_local_ref:-}" ]]; do
        [[ -z "${local_sha:-}" ]] && continue
        SAW_RANGE=1
        if [[ "$remote_sha" == "$ZERO" ]]; then
            scan --git-objects "$local_sha" "${VERBOSE[@]}" || STATUS=1
        else
            scan --git-range "${remote_sha}..${local_sha}" "${VERBOSE[@]}" || STATUS=1
        fi
    done
    if [[ "$SAW_RANGE" -eq 1 ]]; then
        exit "$STATUS"
    fi
fi

if [[ -n "$RANGE" ]]; then
    scan --git-range "$RANGE" "${VERBOSE[@]}"
elif [[ -n "$OBJECTS" ]]; then
    scan --git-objects "$OBJECTS" "${VERBOSE[@]}"
elif [[ ${#PATHS[@]} -gt 0 ]]; then
    scan "${VERBOSE[@]}" "${PATHS[@]}"
else
    scan --staged "${VERBOSE[@]}"
fi
exit $?
