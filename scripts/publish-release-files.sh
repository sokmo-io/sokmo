#!/usr/bin/env bash
# Publish the four signed release files from dist/. Agent releases are made by hand.
set -euo pipefail

fail() { echo "::error::$1" >&2; exit 1; }
differs() { fail "$TAG is public already, and its $1 is missing or differs from this build. Nothing was changed. To publish other files, make a new version."; }

kind=${1:-}
repo=${GITHUB_REPOSITORY:?}
scripts=$(dirname "$0")
case $kind in
    panel)
        security=$(bash "$scripts/security-releases.sh" notes "$TAG")
        payload=sokmo-linux-x86_64.tar.gz
        list=sokmo-linux-x86_64.cdx.json
        files=("$payload" "$list") ;;
    agent)
        payload=sokmo-agent-licences.txt
        list=sokmo-agent.cdx.json
        files=("$list" "$payload") ;;
    *) fail "Usage: $0 panel|agent" ;;
esac
files+=(SHA256SUMS SHA256SUMS.sig)
paths=("${files[@]/#/dist/}")

# Only a complete, successful listing (including drafts) can establish absence.
# For a partial set of public files, report the first missing name.
state=$(gh api --paginate --slurp "repos/$repo/releases?per_page=100" |
    jq -er --arg tag "$TAG" --args '
        if type != "array" or length == 0 or any(.[]; type != "array") or
           any(.[][]; (.tag_name | type) != "string") then error("Invalid release list") end
        | [.[][] | select(.tag_name == $tag)]
        | if length > 1 then error("Ambiguous tag") end
        | .[0]
        | if . == null then "missing"
          elif .draft == true then "draft"
          elif .draft == false and (.assets | type) == "array" then
              (.assets | map(.name)) as $names
              | if any($names[]; type != "string") then error("Invalid asset name") end
              | ($ARGS.positional - $names)
              | if . == $ARGS.positional then "empty" else .[0] // "complete" end
          else error("Unknown release state") end
    ' "${files[@]}") || fail "Could not read the releases of $repo. The line above says why. Nothing was changed."

compare_public() {
    local file built published
    local -a patterns=()
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    for file in "${files[@]}"; do
        patterns+=(--pattern "$file")
    done
    gh release download "$TAG" --repo "$repo" --dir "$work" "${patterns[@]}" ||
        fail "Could not download $TAG. Check the connection and retry."
    for file in "${files[@]}"; do
        [[ -f $work/$file ]] || differs "$file"
    done
    cmp -s "dist/$payload" "$work/$payload" || differs "$payload"

    # A fresh report can have a new serial number and creation time. Substitute
    # its exact checksum line so the tag and security marks still have to match.
    if ! cmp -s "dist/$list" "$work/$list"; then
        jq -es 'length == 2 and (map(del(.serialNumber, .metadata.timestamp)) | .[0] == .[1])' \
            "dist/$list" "$work/$list" >/dev/null || differs "$list"
    fi
    built=$(cd dist && sha256sum "$list")
    published=$(cd "$work" && sha256sum "$list")
    sed "s/^${built//./\\.}\$/$published/" dist/SHA256SUMS | cmp -s - "$work/SHA256SUMS" || differs SHA256SUMS

    # A detached signature includes the time it was made.
    gpg --batch --dearmor <"$scripts/../ops/sokmo-release-key.asc" >"$work/release.gpg"
    gpgv --keyring "$work/release.gpg" "$work/SHA256SUMS.sig" "$work/SHA256SUMS" || differs SHA256SUMS.sig
    echo "$TAG matches. Public files are unchanged."
}

case $state in
    missing)
        [[ $kind == panel ]] || fail "No release for $TAG. Publish the agent release first."
        flags=(--verify-tag --draft --title "Sokmo $TAG" --generate-notes --notes "$security")
        if [[ $TAG == *-* ]]; then flags+=(--prerelease); fi
        gh release create "$TAG" "${paths[@]}" --repo "$repo" "${flags[@]}" ;;
    draft) gh release upload "$TAG" "${paths[@]}" --repo "$repo" --clobber ;;
    empty)
        [[ $kind == agent ]] || differs "${files[0]}"
        gh release upload "$TAG" "${paths[@]}" --repo "$repo" ;;
    complete) compare_public; exit 0 ;;
    *)
        # Without a list nobody can check, but the agent itself comes from apt and works.
        [[ $kind == panel ]] || fail "$TAG has only some of its four files. If an upload stopped halfway, delete those files from the release and run this job again."
        differs "$state" ;;
esac
[[ $kind == panel ]] || exit 0

# "Latest" is the highest stable panel version.
newest=$({ echo "$TAG"; gh release list --repo "$repo" --limit 1000 \
    --exclude-drafts --exclude-pre-releases --json tagName --jq '.[].tagName'; } |
    sed -nE '/^v[0-9]+\.[0-9]+\.[0-9]+$/p' | sort -V | tail -n 1)
latest=false
if [[ $TAG == "$newest" ]]; then latest=true; fi
gh release edit "$TAG" --repo "$repo" --draft=false --latest="$latest"
