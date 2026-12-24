#!/usr/bin/env bash
# Exercise the installer's release choice, verification, extraction and services without root or a network.
# The installer calls the curl stubs, which ShellCheck cannot see.
# shellcheck disable=SC2317,SC2329
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sed -e "s|/etc/systemd/system|$work/units|g" -e "s|/etc/cron.d|$work/cron|g" -e "s|/etc/needrestart|$work/needrestart|g" \
    -e "s|/usr/local/lib|$work/lib|g" -e "s|/var/lib/sokmo-update|$work/update|g" ops/install.sh > "$work/installer"
# shellcheck source=/dev/null
source "$work/installer"
: "${asset:?Installer must name the release archive}"

mkdir -p "$work"/{units,cron,needrestart/conf.d,staging}
systemctl() { echo "$*" >> "$work/systemctl"; }
install_services
grep -Fxq 'daemon-reload' "$work/systemctl"
grep -Fxq 'enable sokmo-web.service sokmo-worker.service sokmo-maintenance.service sokmo-background.service' "$work/systemctl"
grep -Fxq 'restart sokmo-web.service' "$work/systemctl"
grep -Fxq -- '--no-block restart sokmo-worker.service sokmo-maintenance.service sokmo-background.service' "$work/systemctl"
check_worker() {
    local file="$work/units/sokmo-$1.service"
    grep -Fq "queue:work --queue=$2 --sleep=1" "$file"
    grep -Fxq 'KillSignal=SIGTERM' "$file"
    grep -Fxq 'KillMode=mixed' "$file"
    grep -Fxq "TimeoutStopSec=$3" "$file"
}
check_worker worker 'high --concurrency=2' 21900
check_worker maintenance 'maintenance --concurrency=4' 21900
check_worker background 'default,background --concurrency=8' 6900

# The updater: its files, and the units that systemd starts for the panel. Needs GNU mv, which macOS lacks.
if mv --version >/dev/null 2>&1; then
    install() {
        local args=()
        while (($# > 0)); do
            case $1 in -o | -g) shift 2 ;; *) args+=("$1"); shift ;; esac
        done
        command install "${args[@]}"
    }
    cp -R ops "$work/staging/ops"
    # shellcheck disable=SC2034 # install_updater reads them
    staging=$work/staging release=v0.1.0-000000000000
    install_updater
    unset -f install
    cmp ops/install.sh "$work/lib/sokmo-update/current/install.sh"
    cmp ops/update.sh "$work/lib/sokmo-update/current/update.sh"
    grep -Fxq 'enable sokmo-update.socket sokmo-update-boot.service' "$work/systemctl"
    grep -Fxq 'restart sokmo-update.socket' "$work/systemctl"
    for line in 'ListenStream=/run/sokmo-update.sock' 'SocketUser=root' 'SocketGroup=sokmo-panel' 'SocketMode=0660' 'Accept=yes' 'MaxConnections=1'; do
        grep -Fxq "$line" "$work/units/sokmo-update.socket"
    done
    updater=$work/lib/sokmo-update/current/update.sh
    grep -Fxq "ExecStart=/bin/bash $updater request" "$work/units/sokmo-update@.service"
    grep -Fxq "ExecStart=/bin/bash $updater run %i" "$work/units/sokmo-update-run@.service"
    grep -Fxq "ExecStopPost=/bin/bash $updater finish %i" "$work/units/sokmo-update-run@.service"
    grep -Fxq "ExecStart=/bin/bash $updater finish" "$work/units/sokmo-update-boot.service"
    if command -v perl >/dev/null; then perl -c "$work/needrestart/conf.d/51-sokmo-update.conf" 2>/dev/null; fi
    if command -v systemd-analyze >/dev/null; then
        systemd-analyze verify --recursive-errors=no "$work/units/sokmo-update.socket" "$work/units/sokmo-update-boot.service" \
            "$work/units/sokmo-update@.service:sokmo-update@1.service" \
            "$work/units/sokmo-update-run@.service:sokmo-update-run@v0.2.0.service"
    fi
fi

export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
# release_keyring comes from the sourced installer; the test redefines it further down.
# shellcheck disable=SC2218
release_keyring > "$work/pin.gpg"
gpg --batch --dearmor < ops/provision/sokmo-archive-keyring.asc | cmp - "$work/pin.gpg"

version=v0.1.0
mkdir -p "$work"/stage/{public,resources/views,ops/provision} "$work/dist"
touch "$work"/stage/{sokmo,ops/install.sh,ops/update.sh}
tar -czf "$work/dist/$asset" -C "$work/stage" .
(cd "$work/dist" && { echo "# Sokmo $version"; sha256sum "$asset"; } > SHA256SUMS)

curl() {
    local url=${!#}
    cp "$work/dist/${url##*/}" "${*: -2:1}"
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
[[ -f $work/valid/release/sokmo && -f $work/valid/ops/install.sh ]]
version=v0.1.1 refuse 'different release'
echo corrupt >> "$work/dist/$asset"
refuse 'Checksum mismatch'
echo changed >> "$work/dist/SHA256SUMS"
refuse 'Invalid SHA256SUMS signature'

# Which release is installed without --version. Each file in $work/api is one page of GitHub's answer.
curl() {
    local url=${!#}
    [[ $url == "https://api.github.com/repos/sokmo-io/sokmo/releases?per_page=100&page="* ]] || return 1
    cat "$work/api/${url##*=}" 2>/dev/null || printf '[]\n200'
}
release() {
    printf '{"tag_name": "%s", "name": "x", "draft": %s, "prerelease": %s, "body": "\\"tag_name\\": \\"v99.0.0\\", \\"draft\\": false"},' \
        "$1" "${2:-false}" "${3:-false}"
}
page() {
    local number=$1
    shift
    { printf '['; "$@"; printf '{}]\n200'; } > "$work/api/$number"
}
pages() { rm -rf "$work/api"; mkdir "$work/api"; }
picks() {
    local tag
    tag=$(latest_tag) || { echo "No tag chosen, expected $1" >&2; exit 1; }
    [[ $tag == "$1" ]] || { echo "Installer chose $tag, expected $1" >&2; exit 1; }
}
refuses() {
    if (latest_tag) > "$work/latest" 2>&1; then
        echo "Installer chose $(<"$work/latest"), expected: $1" >&2
        exit 1
    fi
    grep -Fq "$1" "$work/latest" || { cat "$work/latest" >&2; exit 1; }
}

pages
mixed() { release agent-v0.10.0; release v0.9.0; release v0.10.0; release agent-v0.9.0; release v0.2.0; }
page 1 mixed
picks v0.10.0

unfinished() { release v1.0.0-rc.1 false true; release v0.9.0 false true; release v0.8.0 true; release v0.3.0; }
page 1 unfinished
picks v0.3.0

agents() { local i; for i in $(seq 1 100); do release "agent-v0.$i.0"; done; }
pages
page 1 agents
page 2 agents
page 3 release v0.1.0
page 4 release v0.1.1
picks v0.1.1

pages
page 1 agents
refuses 'has no panel release yet'
pages
refuses 'has no panel release yet'

printf '{"message": "API rate limit exceeded for 203.0.113.7."}\n403' > "$work/api/1"
refuses 'only a few requests an hour'
printf '{"message": "Not Found"}\n404' > "$work/api/1"
refuses 'status 404'
page 1 agents
printf '{"message": "Server Error"}\n502' > "$work/api/2"
refuses 'status 502'
