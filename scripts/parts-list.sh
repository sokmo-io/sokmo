#!/usr/bin/env bash
# Writes the list of parts (an SBOM in CycloneDX 1.5) of a release: every crate and npm package
# in it, with version and licence.
#
#   bash scripts/parts-list.sh panel sokmo-linux-x86_64.cdx.json
#   bash scripts/parts-list.sh agent sokmo-agent.cdx.json
#
# Needs cargo, npm, jq and cargo-cyclonedx 0.5.10:
#   cargo install --locked --version =0.5.10 cargo-cyclonedx
set -euo pipefail
export LC_ALL=C

fail() { echo "parts-list: $1" >&2; exit 1; }

what=${1:-} out=${2:-}
[[ -n $out ]] || fail "usage: parts-list.sh panel|agent <file>"
[[ $out == /* ]] || out=$PWD/$out
mkdir -p "$(dirname "$out")"
cd "$(dirname "$0")/.."

case $what in
    panel) package=sokmo folder=. targets=(x86_64-unknown-linux-gnu) ;;
    agent) package=sokmo-agent folder=crates/sokmo-agent targets=(x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu) ;;
    *) fail "usage: parts-list.sh panel|agent <file>" ;;
esac

work=$(mktemp -d)
name=sokmo-parts-$$
trap 'rm -f "$name.json" crates/*/"$name.json"; rm -r "$work"' EXIT

# cargo-cyclonedx writes a file beside every Cargo.toml of the workspace.
for target in "${targets[@]}"; do
    cargo cyclonedx --quiet --format json --spec-version 1.5 --target "$target" --override-filename "$name"
    mv "$folder/$name.json" "$work/rust-$target.json"
    cargo tree --locked --package "$package" --target "$target" --edges normal,build --prefix none \
        --format '{p}' >>"$work/tree"
done
awk '{ sub(/^v/, "", $2); print $1 " " $2 }' "$work/tree" | sort -u >"$work/built"

# The panel's pages: npm lists what package-lock.json has. It wants a name and a version for the project.
echo '{"components": [], "dependencies": []}' >"$work/npm.json"
if [[ $what == panel ]]; then
    mkdir "$work/npm"
    cp package-lock.json "$work/npm/"
    jq '. + {name: "sokmo-pages", version: "0.0.0"}' package.json >"$work/npm/package.json"
    # Optional packages are builds of the same tools for other systems.
    (cd "$work/npm" && npm sbom --package-lock-only --omit=dev --omit=optional \
        --sbom-format=cyclonedx --sbom-type=application) >"$work/npm.json"
fi

# cargo-cyclonedx also names crates behind features that are off, so only what cargo builds stays.
# The crates of this repository lose the folder of the machine that made the list.
jq --slurp --rawfile built "$work/built" --slurpfile npm "$work/npm.json" --arg root "$PWD" '
    . as $lists | $npm[0] as $npm
    | ($built | split("\n") | INDEX(.)) as $built
    | $lists[0].metadata.component."bom-ref" as $main
    | ([$lists[].components[]] | unique_by(."bom-ref") | map(select($built["\(.name) \(.version)"]))) as $crates
    | ($crates + $npm.components) as $parts
    | ([$main, $parts[]."bom-ref"] | INDEX(.)) as $known
    | ([$npm.dependencies[] | if .ref == $npm.metadata.component."bom-ref" then .ref = $main else . end]) as $pages
    | $lists[0]
    | .components = $parts
    | .dependencies = ([$lists[].dependencies[], $pages[]] | group_by(.ref) | map(select($known[.[0].ref])
        | {ref: .[0].ref, dependsOn: ([.[].dependsOn[]?] | unique | map(select($known[.])))}))
    | walk(if type == "string" then split($root) | join("") else . end)
' "$work"/rust-*.json >"$out"

# A crate that is built and not listed would make the list wrong without anybody noticing.
missing=$(jq -r '.metadata.component, .components[] | "\(.name) \(.version)"' "$out" | sort -u | comm -13 - "$work/built")
[[ -z $missing ]] || fail "not in the list: $missing"
unlicensed=$(jq -r '.metadata.component, .components[] | select(.licenses == null) | .name' "$out" | paste -sd ' ' -)
[[ -z $unlicensed ]] || echo "parts-list: these parts name no licence, look them up: $unlicensed" >&2
echo "$(jq '.components | length' "$out") parts in $out"
