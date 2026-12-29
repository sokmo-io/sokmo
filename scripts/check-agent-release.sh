#!/usr/bin/env bash
# The releases on GitHub tell people what changed in the agent that apt.sokmo.io gives their servers.
# Every version there needs a release with notes. The newest one is marked "Latest" until the panel
# has a release; from then on the newest panel release has that mark. The changelog of the website
# has an entry for the newest version too.
set -euo pipefail
repo=${GITHUB_REPOSITORY:-sokmo-io/sokmo}
problems=0
problem() { echo "::error::$1"; problems=1; }

for arch in amd64 arm64; do
    index=$(curl -fsS "https://apt.sokmo.io/dists/stable/main/binary-$arch/Packages")
    versions=$(awk '/^Package: /{name=$2} /^Version: /{if (name == "sokmo-agent") print $2}' <<<"$index" | sort -V)
    [[ -n $versions ]] || { problem "apt.sokmo.io has no sokmo-agent for $arch."; continue; }
    if [[ -n ${published:-} && $published != "$versions" ]]; then
        problem "apt.sokmo.io does not have the same agent versions for amd64 and arm64."
    fi
    published=$versions
done
[[ -n ${published:-} ]] || exit 1
agent=$(tail -n 1 <<<"$published")

# Tag and whether it has notes, without drafts and prereleases.
releases=$(gh api --paginate "repos/$repo/releases?per_page=100" \
    --jq '.[] | select((.draft or .prerelease) | not) | "\(.tag_name) \((.body // "") != "")"')
while read -r version; do
    grep -qxF "agent-v$version true" <<<"$releases" ||
        problem "apt.sokmo.io has sokmo-agent $version, but GitHub has no release agent-v$version with notes."
done <<<"$published"

panel=$(sed -nE 's/^(v[0-9]+\.[0-9]+\.[0-9]+) .*/\1/p' <<<"$releases" | sort -V | tail -n 1)
expected=${panel:-agent-v$agent}
latest=$(gh api "repos/$repo/releases/latest" --jq .tag_name)
[[ $latest == "$expected" ]] ||
    problem "GitHub marks $latest as the latest release, but it is $expected. Run: gh release edit $expected --repo $repo --latest"

# The changelog of the website is written by hand, so a release can be forgotten there.
changelog=$(curl -fsS https://sokmo.io/changelog.xml)
grep -qF "<title>Agent $agent: " <<<"$changelog" ||
    problem "sokmo.io/changelog has no entry for sokmo-agent $agent. Add it to app/changelog.json in sokmo-io/website."
if [[ -n $panel ]] && ! grep -qF "<title>Panel ${panel#v}: " <<<"$changelog"; then
    problem "sokmo.io/changelog has no entry for the panel $panel. Add it to app/changelog.json in sokmo-io/website."
fi
# A release candidate is a prerelease, so it is not in the list above.
candidate=$(gh api --paginate "repos/$repo/releases?per_page=100" \
    --jq '.[] | select(.prerelease and (.draft | not)) | .tag_name | select(test("^v[0-9.]+-rc[.][0-9]+$"))' |
    sort -V | tail -n 1)
if [[ -n $candidate ]] && ! grep -qF "<title>Panel ${candidate#v}: " <<<"$changelog"; then
    problem "sokmo.io/changelog has no entry for the panel $candidate. Add it to app/changelog.json in sokmo-io/website."
fi

[[ $problems -eq 0 ]] || exit 1
echo "apt.sokmo.io, GitHub and sokmo.io/changelog agree: sokmo-agent $agent is the newest, and $latest has the Latest mark."
