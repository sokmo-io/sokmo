#!/usr/bin/env bash
# Run the publish steps against a release in a folder. Only the test key signs these files.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d "$PWD/.pXXXXXX")
export GNUPGHOME="$work/k" TMPDIR="$work" PATH="$work:$PATH"
trap 'rm -rf "$work"' EXIT
mkdir -m 700 "$GNUPGHOME"
mkdir -p "$work"/{source/{scripts,ops},dist,public}
cp scripts/{publish-release-files,security-releases}.sh "$work/source/scripts/"
cp ops/sokmo-release-key.asc "$work/source/ops/"
cd "$work"
echo 'v1.2.3 since v1.2.2: Anyone could read the log of a deploy.' >source/scripts/security-releases.txt
# A sandbox without local sockets cannot start the signing agent. CI uses real signatures.
if [[ ${1:-} == --fake-gpgv ]]; then
    gpg --batch --dearmor <source/ops/sokmo-release-key.asc >pin.gpg
    cat >gpgv <<'VERIFY'
#!/usr/bin/env bash
set -euo pipefail
[[ $1 == --keyring ]]
cmp -s "$2" "$TMPDIR/pin.gpg"
[[ $(head -n 1 "$3") =~ ^(public|dist)$ ]]
tail -n +2 "$3" | cmp -s - "$4"
VERIFY
    chmod +x gpgv
    sign() { { echo "$1"; cat "$1/SHA256SUMS"; } >"$1/SHA256SUMS.sig"; }
else
    trap 'gpgconf --kill gpg-agent || true; rm -rf "$work"' EXIT
    gpg --batch --quiet --pinentry-mode loopback --passphrase '' --quick-gen-key 'Test <test@example.com>' ed25519 sign 1d
    gpg --batch --armor --export >source/ops/sokmo-release-key.asc
    sign() {
        # Give the signatures different bytes even when made in the same second.
        gpg --batch --yes --sig-notation "run@example.com=$1" --detach-sign -o "$1/SHA256SUMS.sig" "$1/SHA256SUMS"
    }
fi

export GITHUB_REPOSITORY=example/sokmo TAG=v1.2.3
cat >gh <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
    "api --paginate")
        [[ $* == *"--slurp"* && $* == *"repos/$GITHUB_REPOSITORY/releases?per_page=100"* ]]
        case $STATE in
            missing) echo '[[]]' ;;
            offline) echo 'network failed' >&2; exit 1 ;;
            limit) echo '[[]]'; echo 'rate limit' >&2; exit 1 ;;
            incomplete) echo '[[{"tag_name":"v1.2.3","draft":true}]]'; exit 1 ;;
            twice) echo '[[{"tag_name":"v1.2.3","draft":true}],[{"tag_name":"v1.2.3","draft":false,"assets":[]}]]' ;;
            malformed) echo '[[{"tag_name":"v1.2.3","draft":"true"}]]' ;;
            *)
                # The matching release is on the second page.
                (cd public && printf '%s\n' *) | jq -Rn --arg tag "$TAG" --arg state "$STATE" '
                    [[{tag_name:"other",draft:false}], [{tag_name:$tag,draft:($state=="draft"),
                      assets:[inputs | select(. != "*") | {name:.}]}]]'
                ;;
        esac ;;
    "release list") echo agent-v9.0.0; echo v1.2.2 ;;
    "release download")
        [[ $3 == "$TAG" ]]
        shift 3
        while (($#)); do
            case $1 in
                --repo) [[ $2 == "$GITHUB_REPOSITORY" ]] ;;
                --dir) dir=$2 ;;
                --pattern) files+=("$2") ;;
                *) exit 1 ;;
            esac
            shift 2
        done
        for file in "${files[@]}"; do
            if [[ -f public/$file ]]; then cp "public/$file" "$dir/"; fi
        done
        [[ $STATE != interrupted ]] ;;
    *)
        echo "$*" >>writes
        # The network can also go away here.
        [[ ${BROKEN:-} != "$2" ]] ;;
esac
FAKE
chmod +x gh

fail() { echo "Failed ($TAG, $STATE): $1" >&2; cat writes output >&2; exit 1; }
publish() {
    export STATE=$1
    : >writes
    status=0
    bash source/scripts/publish-release-files.sh "$kind" >output 2>&1 || status=$?
}
unchanged() {
    publish public
    [[ ! -s writes && $status == 0 ]] || fail 'expected no change'
    grep -q 'unchanged' output || fail 'expected no change'
}
refuses() {
    publish "$1"
    [[ ! -s writes && $status != 0 ]] || fail 'expected failure without a write'
    if [[ $# == 2 ]]; then
        grep -Fq "$2" output || fail "expected a reason naming $2"
        grep -q 'new version' output || fail "expected a reason naming $2"
    fi
}
checksums() {
    (cd "$1" && { echo "# $product $TAG"; sha256sum "$first" "$second"; } >SHA256SUMS)
    sign "$1"
}

for kind in panel agent; do
    if [[ $kind == panel ]]; then
        product=Sokmo first=sokmo-linux-x86_64.tar.gz second=sokmo-linux-x86_64.cdx.json
        list=$second
        printf 'original\0bytes' >"dist/$first"
    else
        TAG=agent-v1.2.3 product=sokmo-agent first=sokmo-agent.cdx.json second=sokmo-agent-licences.txt
        list=$first
        echo licences >"dist/$second"
    fi
    echo '{"serialNumber":"one","metadata":{"timestamp":"today"},"components":[{"name":"part"}]}' >"dist/$list"
    checksums dist
    files=("$first" "$second" SHA256SUMS SHA256SUMS.sig)
    echo unrelated >public/extra
    cp dist/* public/
    sign public
    if cmp -s public/SHA256SUMS.sig dist/SHA256SUMS.sig; then
        echo 'Expected distinct signatures' >&2
        exit 1
    fi
    unchanged
    refuses interrupted
    refuses offline
    refuses limit
    for file in "${files[@]}"; do
        echo changed >"public/$file"
        refuses public "$file"
        rm "public/$file"
        if [[ $kind == panel ]]; then
            refuses public "$file"
        else
            refuses public
            grep -q 'only some of its four files' output || fail 'expected what to do after half an upload'
        fi
        cp "dist/$file" "public/$file"
    done
    if [[ $kind == panel ]]; then
        echo 'another program' >"public/$first"
        checksums public
        refuses public "$first"
        cp dist/* public/
    fi
    # A fresh parts report can have its own time and serial number. It must still be signed.
    sed 's/today/yesterday/;s/"one"/"two"/' "dist/$list" >"public/$list"
    refuses public SHA256SUMS
    checksums public
    unchanged
    echo '# Security changed' >>public/SHA256SUMS
    sign public
    refuses public SHA256SUMS
    sed 's/"part"/"another"/' "dist/$list" >"public/$list"
    checksums public
    refuses public "$list"

    publish draft
    [[ $status == 0 ]] || fail 'draft'
    grep -q "^release upload $TAG .*--clobber" writes || fail 'draft upload'
    for file in "${files[@]}"; do
        grep -Fq "dist/$file" writes || fail "draft missing $file"
        rm "public/$file"
    done
    if [[ $kind == agent ]]; then
        [[ $(wc -l <writes) -eq 1 ]] || fail 'edited the agent release'
        refuses missing
        publish public
        [[ $status == 0 && $(wc -l <writes) -eq 1 ]] || fail 'first list on the public agent release'
        grep -q "^release upload $TAG " writes || fail 'expected upload'
        if grep -q -- '--clobber' writes; then fail 'clobbered a public file'; fi
        for file in "${files[@]}"; do grep -Fq "dist/$file" writes || fail "missing $file"; done
    else
        grep -q "^release edit $TAG .*--draft=false --latest=true" writes || fail 'publish draft'
        BROKEN=upload publish draft
        [[ $status != 0 ]] || fail 'expected failure'
        if grep -q '^release edit' writes; then fail 'published half an upload'; fi
        BROKEN=create publish missing
        [[ $status != 0 ]] || fail 'expected failure'
        if grep -q '^release edit' writes; then fail 'published a release that was not made'; fi
        refuses twice
        refuses malformed
        refuses incomplete
        refuses public "$first"
        publish missing
        [[ $status == 0 ]] || fail 'new release'
        grep -q "^release create $TAG .*--verify-tag --draft .*--generate-notes" writes || fail 'create'
        grep -q 'Anyone could read' writes || fail 'security notes'
        grep -q "^release edit $TAG .*--draft=false --latest=true" writes || fail 'publish new release'
        if grep -q -- '--prerelease' writes; then fail 'stable release'; fi
        for file in "${files[@]}"; do grep -Fq "dist/$file" writes || fail "missing $file"; done
        TAG=v1.2.3-rc.1
        publish missing
        [[ $status == 0 ]] || fail 'prerelease'
        grep -q -- '--prerelease' writes || fail 'prerelease flag'
        grep -q -- '--latest=false' writes || fail 'latest flag'
        TAG=v1.2.1
        echo '# No fixes yet' >source/scripts/security-releases.txt
        publish draft
        [[ $status == 0 ]] || fail 'older patch'
        grep -q -- '--latest=false' writes || fail 'older patch marked latest'
    fi
    rm dist/*
done
echo 'ok: publishing a release again leaves public files alone'
