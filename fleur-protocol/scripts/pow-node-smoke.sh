#!/usr/bin/env sh
set -eu

journal="$(mktemp)"
trap 'rm -f "$journal"' EXIT
cargo run --quiet --release --bin fleur-pow-node -- --help
if cargo run --quiet --release --bin fleur-pow-node -- invalid-command; then
    echo "invalid command unexpectedly succeeded" >&2
    exit 1
fi

export FLEUR_POW_GENESIS_HASH="0000000000000000000000000000000000000000000000000000000000000000"
# Maximum target is deliberately used only for a fast, non-security CI smoke test.
export FLEUR_POW_INITIAL_TARGET="ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
export FLEUR_POW_GENESIS_TIMESTAMP="1700000000"
export FLEUR_POW_JOURNAL="$journal"
export FLEUR_MINER_ADDRESS="flr_ci_smoke_miner"
export FLEUR_POW_MAX_ATTEMPTS="1"

cargo run --quiet --release --bin fleur-pow-node -- status
cargo run --quiet --release --bin fleur-pow-node -- mine
status="$(cargo run --quiet --release --bin fleur-pow-node -- status)"
printf '%s\n' "$status"
printf '%s\n' "$status" | grep -q 'height: 1'
printf '%s\n' "$status" | grep -q 'supply invariant: true'
