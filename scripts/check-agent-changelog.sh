#!/usr/bin/env bash
# Every sokmo-agent version needs its own CHANGELOG.md entry before it is tagged and published:
# servers install it as root, so operators must be able to read what changed.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/sokmo-agent/Cargo.toml | head -n 1)
[[ -n $version ]] || { echo "Could not read the sokmo-agent version." >&2; exit 1; }
if ! grep -Eq "^### ${version//./\\.} " CHANGELOG.md; then
    echo "::error file=CHANGELOG.md::No '### $version — <date>' entry under '## sokmo-agent' for sokmo-agent $version." >&2
    exit 1
fi
echo "CHANGELOG.md has an entry for sokmo-agent $version."
