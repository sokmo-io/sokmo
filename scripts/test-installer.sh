#!/usr/bin/env bash
# Exercise the installer's verification and extraction without root or a network.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sed '/^main "\$@"$/d' ops/install.sh > "$work/installer"
# shellcheck source=/dev/null
source "$work/installer"
: "${asset:?Installer must name the release archive}"

export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
# release_keyring comes from the sourced installer; the test redefines it further down.
# shellcheck disable=SC2218
release_keyring > "$work/pin.gpg"
gpg --batch --dearmor < ops/provision/sokmo-archive-keyring.asc | cmp - "$work/pin.gpg"

version=v0.1.0
mkdir -p "$work"/stage/{public,resources/views,ops/provision} "$work/dist"
touch "$work/stage/sokmo"
tar -czf "$work/dist/$asset" -C "$work/stage" .
(cd "$work/dist" && { echo "# Sokmo $version"; sha256sum "$asset"; } > SHA256SUMS)

curl() {
    cp "$work/dist/${6##*/}" "$5"
}

refuse() {
    local dir
    dir=$(mktemp -d "$work/check.XXXXXXXX")
    if (download_release "$dir") > "$dir/log" 2>&1; then
        echo "Installer accepted $1" >&2
        exit 1
    fi
    grep -Fq "$1" "$dir/log" || { cat "$dir/log" >&2; exit 1; }
    [[ ! -e $dir/release ]]
}

refuse 'Missing release signature'
echo invalid > "$work/dist/SHA256SUMS.sig"
refuse 'Invalid SHA256SUMS signature'

gpg --batch --pinentry-mode loopback --passphrase '' --quick-gen-key 'Installer Test <installer@example.invalid>' ed25519 sign 1d
gpg --batch --yes --detach-sign -o "$work/dist/SHA256SUMS.sig" "$work/dist/SHA256SUMS"
gpgconf --kill gpg-agent
refuse 'Invalid SHA256SUMS signature'

# Trust the disposable test key only for the remaining checks.
release_keyring() { gpg --batch --export; }
mkdir "$work/valid"
download_release "$work/valid"
[[ -f $work/valid/release/sokmo ]]
version=v0.1.1 refuse 'different release'
echo corrupt >> "$work/dist/$asset"
refuse 'Checksum mismatch'
echo changed >> "$work/dist/SHA256SUMS"
refuse 'Invalid SHA256SUMS signature'
