#!/usr/bin/env bash
# Exercise the installer's release choice, verification, extraction and services without root or a network.
# The installer calls the curl stubs, which ShellCheck cannot see.
# shellcheck disable=SC2317,SC2329
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sed -e "s|/etc/systemd/system|$work/units|g" -e "s|/etc/cron.d|$work/cron|g" -e "s|/etc/needrestart|$work/needrestart|g" \
    -e "s|/usr/local/lib|$work/lib|g" -e "s|/var/lib/sokmo-update|$work/update|g" \
    -e "s|/usr/local/sbin|$work/sbin|g" -e "s|/home/sokmo-panel|$work/home|g" ops/install.sh > "$work/installer"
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
    cmp ops/restore.sh "$work/lib/sokmo-update/current/restore.sh"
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

# The command for a lost password gives the panel exactly the words it got, as the panel's user.
if mv --version >/dev/null 2>&1; then
    mkdir -p "$work"/{sbin,bin,home/panel/current}
    install_rescue
    rescue_command=$work/sbin/sokmo-rescue
    [[ $(stat -c %a "$rescue_command") == 755 && $(head -n 1 "$rescue_command") == '#!/bin/bash' ]]
    # shellcheck disable=SC2016 # for the scripts that this writes
    printf '#!/bin/bash\necho "as $2" >"%s"; shift 3; exec "$@"\n' "$work/rescue.user" >"$work/bin/runuser"
    # shellcheck disable=SC2016
    printf '#!/bin/bash\nprintf "<%%s>" "$@" >"%s"\n' "$work/rescue.words" >"$work/home/panel/current/sokmo"
    chmod 755 "$work/bin/runuser" "$work/home/panel/current/sokmo"
    # As root, whoever runs this test.
    # shellcheck disable=SC2016
    sed 's/\[\[ $EUID == 0 \]\]/true/' "$rescue_command" >"$work/rescue"
    asked() {
        local expected=$1
        shift
        PATH="$work/bin:$PATH" bash "$work/rescue" "$@"
        [[ $(<"$work/rescue.user") == 'as sokmo-panel' && $(<"$work/rescue.words") == "$expected" ]] ||
            { echo "sokmo-rescue $* asked for $(<"$work/rescue.words")" >&2; exit 1; }
    }
    asked '<sokmo:rescue>'
    asked '<sokmo:rescue><alex@example.com>' alex@example.com
    asked '<sokmo:rescue><--second-factor><alex@example.com>' alex@example.com --second-factor
    asked '<sokmo:rescue><--second-factor><alex@example.com>' --second-factor alex@example.com
    # shellcheck disable=SC2016
    asked '<sokmo:rescue><$(id); "x" *@example.com>' '$(id); "x" *@example.com'
    : >"$work/rescue.words"
    for words in --second-factor --force 'alex@example.com sam@example.com' 'alex@example.com --env=x'; do
        status=0
        # shellcheck disable=SC2086 # several words
        PATH="$work/bin:$PATH" bash "$work/rescue" $words 2>/dev/null || status=$?
        [[ $status == 2 && ! -s $work/rescue.words ]] || { echo "sokmo-rescue took: $words" >&2; exit 1; }
    done
    if ((EUID != 0)); then
        status=0
        said=$(bash "$rescue_command" alex@example.com 2>&1) || status=$?
        [[ $status == 1 && $said == 'Run this command as root: sudo sokmo-rescue' ]]
    fi
    rm "$work/home/panel/current/sokmo"
    status=0
    said=$(PATH="$work/bin:$PATH" bash "$work/rescue" 2>&1) || status=$?
    [[ $status == 1 && $said == *'Run the installer again.' ]]
    echo "ok: the command for a lost password"
fi

export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
# release_keyring comes from the sourced installer; the test redefines it further down.
# shellcheck disable=SC2218
release_keyring > "$work/pin.gpg"
gpg --batch --dearmor < ops/provision/sokmo-archive-keyring.asc | cmp - "$work/pin.gpg"

version=v0.1.0
mkdir -p "$work"/stage/{public,resources/views,ops/provision} "$work/dist"
touch "$work"/stage/{sokmo,ops/install.sh,ops/update.sh,ops/restore.sh}
tar -czf "$work/dist/$asset" -C "$work/stage" .
(cd "$work/dist" && { echo "# Sokmo $version"; sha256sum "$asset"; echo "# Security $version since v0.0.1: $asset had a hole."; } > SHA256SUMS)

# A file that is not there is what GitHub answers with 404. ANSWER and EXIT are another end. As the real one, it
# only prints the status when it is asked to.
curl() {
    local url=${!#} status=200 code=0
    if [[ -n ${EXIT:-} ]]; then
        status=$ANSWER code=$EXIT
    elif ! cp "$work/dist/${url##*/}" "${*: -2:1}" 2>/dev/null; then
        status=404 code=22
    fi
    [[ " $* " != *' -w %{http_code} '* ]] || printf '%s' "$status"
    return "$code"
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

refuse "GitHub has no https://github.com/sokmo-io/sokmo/releases/download/v0.1.0/SHA256SUMS.sig."
ANSWER=503 EXIT=22 refuse 'GitHub answered with status 503'
# A download that stalls has the status of its beginning.
for ANSWER in 000 200; do EXIT=28 refuse 'Check the network and DNS of this server'; done
ANSWER=200 EXIT=23 refuse 'Check the free space of its disk'
# A full disk can take the log too, and the person at the terminal still has to see why. A closed descriptor fails
# as such a log does.
(
    log=$work/full.log ANSWER=200 EXIT=23
    printf '[err] Download fai' >"$log"
    trap reason EXIT
    download_file "$work" "$asset" 2>&-
) >"$work/said" || true
grep -Fq 'Check the free space of its disk' "$work/said" || { cat "$work/said" >&2; exit 1; }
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

# The questions, on a pseudo terminal. The installer needs bash 5, which macOS lacks.
if ((BASH_VERSINFO[0] < 5)) || ! command -v python3 >/dev/null; then
    echo "Skipped the questions: they need bash 5 and python3."
    exit 0
fi
export ASK=$work/ask TERM=xterm-256color
unset NO_COLOR
mkdir -p "$ASK/dns"
sed -e "s|/var/lib/sokmo-installer|$ASK/state|g" -e "s|/home/sokmo-panel|$ASK/home|g" -e "s|/proc/meminfo|$ASK/meminfo|g" \
    ops/install.sh > "$ASK/install.sh"
cat > "$ASK/run.sh" <<'RUN'
source "$ASK/install.sh"
check_server() { os_name='Ubuntu 26.04 LTS'; }
latest_tag() { [[ ! -f $ASK/no-release ]] || fail 3 "sokmo-io/sokmo has no panel release yet."; printf v1.0.0; }
df() { printf 'Filesystem 1048576-blocks Used Available\n/dev/vda1 40000 1000 %s\n' "$(cat "$ASK/disk")"; }
hostname() { cat "$ASK/addresses"; }
timeout() { shift 2; "$@"; }
# A file `<domain>.<type>` has what a lookup says that fails.
resolvectl() {
    local type=${*: -2:1}
    if [[ -f $ASK/dns/${!#}.${type#--type=} ]]; then cat "$ASK/dns/${!#}.${type#--type=}" >&2; return 1; fi
    grep " IN ${type#--type=} " "$ASK/dns/${!#}" 2>/dev/null || { echo "${!#}: resolve call failed: Name '${!#}' not found" >&2; return 1; }
}
systemctl() { [[ ${!#} == systemd-resolved.service || " $(cat "$ASK/running") " == *" ${!#%.service} "* ]]; }
ss() { if grep -q apache2 "$ASK/running"; then echo 'LISTEN 0 511 *:80 *:* users:(("apache2",pid=7,fd=4),("apache2",pid=8,fd=4))'; fi; }
read_args "$@"
[[ -n $domain ]] || find_domain
check_args
echo "RESULT $domain,$email,$web_server,$version"
RUN
record() { printf '%s IN %s %s    -- link: eth0\n' "$1" "$2" "$3" >> "$ASK/dns/$1"; }
empty_server() {
    rm -rf "${ASK:?}"/{state,home,dns}
    mkdir "$ASK/dns"
    echo 'MemTotal:        2010000 kB' > "$ASK/meminfo"
    echo 38912 > "$ASK/disk"
    echo '203.0.113.10 10.0.0.5 2001:db8::10 ' > "$ASK/addresses"
    : > "$ASK/running"
    record panel.example.com A 203.0.113.10
    record panel.example.com AAAA 2001:db8::10
    record old.example.com A 198.51.100.7
}
# asks <exit code> <text and answer>… [-- <options>]: what the terminal shows is in $ASK/screen.
asks() {
    local expected=$1 status=0 typed=()
    shift
    while (($# > 0)) && [[ $1 != -- ]]; do typed+=("$1"); shift; done
    [[ ${1:-} != -- ]] || shift
    python3 scripts/on-a-terminal.py ${typed[@]+"${typed[@]}"} -- bash "$ASK/run.sh" "$@" > "$ASK/screen" 2>&1 || status=$?
    [[ $status == "$expected" ]] || { cat "$ASK/screen" >&2; echo "Exit code $status, expected $expected" >&2; exit 1; }
}
shows() {
    local text
    for text in "$@"; do
        grep -Fq -- "$text" "$ASK/screen" || { cat "$ASK/screen" >&2; echo "The terminal does not show: $text" >&2; exit 1; }
    done
}
hides() { if grep -Fq -- "$1" "$ASK/screen"; then cat "$ASK/screen" >&2; echo "The terminal shows: $1" >&2; exit 1; fi; }
unchanged() { [[ ! -e $ASK/state && ! -e $ASK/home ]] || { echo "Something changed before the questions were over" >&2; exit 1; }; }
domain=('Domain of the panel' 'panel.example.com\r')
rest=("Email for Let's Encrypt" 'you@example.com\r' 'Web server ' '\r' 'now? [Y/n]' '\r')

empty_server
asks 0 "${domain[@]}" "${rest[@]}"
shows '✓ Ubuntu 26.04 LTS, x86-64' '✓ 2 GB memory, 38 GB of disk free' '✓ No web server runs here yet' \
    '✓ Points to this server (203.0.113.10)' '› Nginx' 'Install Sokmo 1.0.0 now?' 'RESULT panel.example.com,you@example.com,nginx,v1.0.0'
unchanged

asks 0 'Domain of the panel' 'https://panel.example.com/\r' 'Type a domain' '\r' 'Type a domain' ' Panel.Example.com \r' \
    "Email for Let's Encrypt" 'you@example\r' 'Type an address' '\r' 'Web server ' 'apache\r' 'Type nginx or caddy' 'Caddy\r' 'now?' 'yes\r'
shows 'RESULT panel.example.com,,caddy,v1.0.0'

asks 0 'Domain of the panel' 'old.example.com\r' 'another domain' '\r' 'another domain' 'c\r' 'Domain of the panel' 'new.example.com\r' \
    'no DNS record for it yet' '' 'another domain' 's\r' "${rest[@]}"
shows '! Points to 198.51.100.7, and this server is 203.0.113.10' 'record with 203.0.113.10.' 'RESULT new.example.com,'
[[ $(grep -c 'Points to 198.51.100.7' "$ASK/screen") == 2 ]]

record half.example.com A 203.0.113.10
record half.example.com AAAA 2001:db8::7
asks 0 'Domain of the panel' 'half.example.com\r' 'another domain' 's\r' "${rest[@]}"
shows 'and also to 2001:db8::7'

# Behind NAT the server cannot know, and behind a proxy nobody can.
echo '10.0.0.5 ' > "$ASK/addresses"
asks 0 'Domain of the panel' 'old.example.com\r' "${rest[@]}"
shows '✓ Points to 198.51.100.7' 'knows only its private address'
hides 'look again'
empty_server
record proxied.example.com A 104.21.7.7
asks 0 'Domain of the panel' 'proxied.example.com\r' "${rest[@]}"
shows '✓ Goes through Cloudflare (104.21.7.7)' 'there: 203.0.113.10.'
hides 'look again'
# One of its addresses may not hide another server, and its networks end somewhere.
record proxied.example.com A 198.51.100.7
record near.example.com A 173.245.100.7
for name in proxied:198.51.100.7 near:173.245.100.7; do
    asks 0 'Domain of the panel' "${name%:*}.example.com\r" 'another domain' 's\r' "${rest[@]}"
    shows "! Points to ${name#*:}, and this server is 203.0.113.10"
done
# shellcheck disable=SC1091,SC2154
(
    source "$ASK/install.sh"
    networks=$(sed -n '/^impl Default for CloudflareNetworks/,/^}/p' crates/sokmo-engine/src/arrival.rs | grep -oE '[0-9a-f.:]+/[0-9]+')
    [[ $(grep -v : <<<"$networks") == "$(printf '%s\n' "${cloudflare[@]}")" ]]
    for network in $networks; do is_cloudflare "${network%/*}"; done
    for address in 104.15.255.255 104.28.0.0 172.72.0.0 198.41.127.255 2a06:98c8::1 2606:4701::1; do
        if is_cloudflare "$address"; then exit 1; fi
    done
) || { echo "The networks of Cloudflare differ from crates/sokmo-engine/src/arrival.rs" >&2; exit 1; }

# No answer is neither "no record" nor "points here".
echo 'panel.example.com: resolve call failed: Query timed out' > "$ASK/dns/panel.example.com.AAAA"
asks 0 "${domain[@]}" 'another domain' 's\r' "${rest[@]}"
shows '! The DNS did not answer'
hides 'Points to this server'
hides 'no DNS record'
empty_server

for question in 'Domain of the panel' "Email for Let's Encrypt" 'Web server ' 'now? [Y/n]'; do
    typed=()
    for ((i = 0; i < 8; i += 2)); do
        all=("${domain[@]}" "${rest[@]}")
        [[ ${all[i]} != "$question" ]] || break
        typed+=("${all[@]:i:2}")
    done
    asks 130 "${typed[@]}" "$question" '\x03'
    shows 'Nothing has changed on this server.'
    unchanged
done
asks 130 "${domain[@]}" "${rest[@]:0:4}" 'now? [Y/n]' 'n\r'
shows 'Nothing has changed on this server.'
asks 130 'Domain of the panel' '\x04'

# A web server that is somebody's own, and little room.
echo nginx > "$ASK/running"
asks 130 'configuration of Nginx?' '\r'
asks 0 'configuration of Nginx?' 'y\r' "${domain[@]}" "${rest[@]:0:2}" 'now?' '\r'
shows 'RESULT panel.example.com,you@example.com,nginx,'
echo apache2 > "$ASK/running"
asks 2
shows 'already: apache2' 'Nothing has changed on this server.'
empty_server
echo 3000 > "$ASK/disk"
asks 130 'only 3000 MB of disk free' '' 'this disk?' '\r'
echo 1500 > "$ASK/disk"
asks 2
shows 'at least 2 GB of free disk'
empty_server
echo 'MemTotal:        500000 kB' > "$ASK/meminfo"
asks 2
shows 'at least 1 GB of memory'
unchanged

# What the options say is not asked.
empty_server
asks 0 "${domain[@]}" 'now?' '\r' -- --email me@example.com --web-server caddy --version v0.9.0
shows 'Install Sokmo 0.9.0 now?' 'RESULT panel.example.com,me@example.com,caddy,v0.9.0'
hides "Let's Encrypt"
asks 0 -- --domain panel.example.com
[[ $(<"$ASK/screen") == 'RESULT panel.example.com,,,latest' ]]
asks 2 -- --domain ''
[[ $(<"$ASK/screen") == '[err] --domain needs a value.' ]]
touch "$ASK/no-release"
asks 3
[[ $(<"$ASK/screen") == '[err] sokmo-io/sokmo has no panel release yet.' ]]
rm "$ASK/no-release"
unchanged

# A first install that stopped offers the same answers. A panel that is here is not asked at all.
mkdir "$ASK/state"
printf 'domain=panel.example.com\nemail=you@example.com\nweb_server=caddy\n' > "$ASK/state/settings.asked"
asks 0 'Enter for panel.example.com' '\r' 'Enter for you@example.com' '\r' 'Enter for Caddy, or type nginx' '\r' 'now?' '\r'
shows 'optional, Enter for you@example.com' 'RESULT panel.example.com,you@example.com,caddy,'
printf 'domain=panel.example.com\nemail=you@example.com\nversion=v0.9.0\n' > "$ASK/state/settings"
asks 0
[[ $(<"$ASK/screen") == 'RESULT panel.example.com,you@example.com,,latest' ]]
rm "$ASK/state/settings.asked"
printf 'domain=\nemail=you@example.com\nversion=v0.9.0\n' > "$ASK/state/settings"
asks 0 "${domain[@]}" "${rest[@]}"
shows 'RESULT panel.example.com,'
empty_server

# Without colours, on the console of a provider, and in 80 columns.
asks 0 "${domain[@]}" "${rest[@]}"
shows '▀██████████▀' 'Panel 1.0.0  Install on this server'
hides 'Sokmo 1.0.0  Install'
TERM=linux asks 0 "${domain[@]}" "${rest[@]}"
shows 'Sokmo 1.0.0  Install the panel on this server' '+ Points to this server' '> Nginx'
python3 scripts/on-a-terminal.py --size 24x60 "${domain[@]}" "${rest[@]}" -- bash "$ASK/run.sh" > "$ASK/screen"
shows 'Sokmo 1.0.0  Install the panel on this server'
for name in xterm-256color:'[38;5;43m' xterm:'[36m'; do
    TERM=${name%%:*} python3 scripts/on-a-terminal.py --raw "$ASK/raw" "${domain[@]}" "${rest[@]}" -- bash "$ASK/run.sh" > "$ASK/screen"
    grep -Fq $'\e'"${name#*:}▀██████████▀" "$ASK/raw" || { echo "The mark has another colour with TERM=${name%%:*}" >&2; exit 1; }
done
NO_COLOR=1 python3 scripts/on-a-terminal.py --raw "$ASK/raw" "${domain[@]}" "${rest[@]}" -- bash "$ASK/run.sh" > "$ASK/screen"
if grep -q $'\e' "$ASK/raw"; then echo "NO_COLOR still has escape codes" >&2; exit 1; fi
if awk 'length > 80 { found = 1 } END { exit !found }' "$ASK/screen"; then echo "A line has more than 80 columns" >&2; exit 1; fi

status=0
python3 scripts/on-a-terminal.py --none -- bash "$ASK/run.sh" > "$ASK/screen" 2>&1 || status=$?
[[ $status == 2 && $(<"$ASK/screen") == '[err] --domain is required (for example --domain panel.example.com).' ]]
unchanged
echo "ok: the questions"
