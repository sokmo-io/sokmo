#!/usr/bin/env bash
# Which lists of security fixes security-releases.sh takes, and what it prints for a release.
set -euo pipefail
cd "$(dirname "$0")/.."
list=$(mktemp)
trap 'rm -f "$list"' EXIT

marks() { bash scripts/security-releases.sh marks "$1" "$list" 2>/dev/null; }
notes() { bash scripts/security-releases.sh notes "$1" "$list" 2>/dev/null; }
refuses() {
    local why=$1 tag=$2 said
    printf '%s\n' "$3" >"$list"
    if said=$(bash scripts/security-releases.sh marks "$tag" "$list" 2>&1); then
        echo "Took: $3" >&2
        exit 1
    fi
    [[ $said == *"$why"* && $said != *'# Security'* ]] || { echo "Expected '$why', got: $said" >&2; exit 1; }
}

hole='Anyone with a link could read the log of a deploy.'
printf '# A comment\n\nv0.1.1 since v0.1.0: %s\nv0.10.0 since v0.9.0: %s' "$hole" "$hole" >"$list"
[[ $(marks v0.10.0) == "# Security v0.1.1 since v0.1.0: $hole
# Security v0.10.0 since v0.9.0: $hole" ]]
[[ $(marks v0.10.0-rc.1) == "$(marks v0.10.0)" ]]
[[ $(notes v0.10.0) == "## Security fixes

- $hole This is in every version from v0.9.0 on, until this one." ]]
# Only the release that closes a problem names it.
[[ -z $(notes v0.10.1) && -z $(notes v0.10.0-rc.1) ]]
bash scripts/security-releases.sh check "$list"
echo '# Nothing yet' >"$list"
[[ -z $(marks v0.1.0) ]]

refuses 'is not complete' v0.1.1 'v0.1.1'
refuses 'is not complete' v0.1.1 "v0.1.1: $hole"
refuses 'is not complete' v0.1.1 "v0.1.1 since : $hole"
refuses 'is not complete' v0.1.1 "v0.1.1 since 0.1.0: $hole"
refuses 'is not complete' v0.1.1 "v0.1.1-rc.1 since v0.1.0: $hole"
refuses 'needs 20 to 200 letters' v0.1.1 'v0.1.1 since v0.1.0: '
refuses 'needs 20 to 200 letters' v0.1.1 'v0.1.1 since v0.1.0: A problem.'
refuses 'needs 20 to 200 letters' v0.1.1 "v0.1.1 since v0.1.0: A$(printf '%0200d' 0)."
refuses 'one sentence' v0.1.1 "v0.1.1 since v0.1.0: $hole Update now."
refuses 'one sentence' v0.1.1 "v0.1.1 since v0.1.0: ${hole%.}"
refuses 'plain letters' v0.1.1 "v0.1.1 since v0.1.0: Anyone could read a log"$'\t'"of a deploy."
refuses 'cannot close' v0.1.1 "v0.1.1 since v0.1.1: $hole"
refuses 'cannot close' v0.10.0 "v0.9.0 since v0.10.0: $hole"
refuses 'comes after v0.1.1' v0.1.1 "v0.2.0 since v0.1.0: $hole"
refuses 'not the tag' agent-v0.1.1 "v0.1.1 since v0.1.0: $hole"

# The list in the repository.
bash scripts/security-releases.sh check
echo "ok: the marks for security fixes"
