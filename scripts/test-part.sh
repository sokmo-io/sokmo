#!/usr/bin/env bash
# Runs one part of the Rust tests. CI runs the parts side by side; `cargo test --workspace` runs all of them.
#
#   scripts/test-part.sh first|second|rest
#
# "rest" takes every suite that the other two do not name, so a new folder in tests/ cannot be left out.
set -euo pipefail
cd "$(dirname "$0")/.."

# Chosen so that each part takes about as long. The log of each part says how long a suite took.
first=(accounts alerts backups)
second=(deploys history panel servers)

targets=()
case ${1:-} in
    first)
        targets=(--lib --bins)
        for suite in "${first[@]}"; do targets+=(--test "$suite"); done
        ;;
    second)
        for suite in "${second[@]}"; do targets+=(--test "$suite"); done
        ;;
    rest)
        for file in tests/*.rs tests/*/main.rs; do
            [[ -e $file ]] || continue
            suite=$(basename "${file%/main.rs}" .rs)
            [[ " ${first[*]} ${second[*]} " == *" $suite "* ]] || targets+=(--test "$suite")
        done
        ;;
    *)
        echo "Usage: scripts/test-part.sh first|second|rest" >&2
        exit 2
        ;;
esac

if ((${#targets[@]} > 0)); then
    cargo test --locked -p sokmo "${targets[@]}"
fi
if [[ $1 == rest ]]; then
    cargo test --locked -p sokmo --doc
    cargo test --locked --workspace --exclude sokmo
fi
