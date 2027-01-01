#!/usr/bin/env bash
# Exercise the installer's release choice, verification, extraction and services without root or a network.
# The installer calls the curl stubs, which ShellCheck cannot see.
# shellcheck disable=SC2317,SC2329
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
sed -e "s|/etc/systemd/system|$work/units|g" -e "s|/etc/cron.d|$work/cron|g" -e "s|/etc/needrestart|$work/needrestart|g" \
    -e "s|/var/lib/sokmo-local-server|$work/local-server|g" -e "s|/usr/local/lib|$work/lib|g" -e "s|/var/lib/sokmo-update|$work/update|g" \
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

# Only ordering: a panel on its own must not start optional services.
check_order() {
    local file=$1
    shift
    diff -u <(printf '%s\n' "$@" | sort) <(awk '
        /^\[/ { unit = $0 == "[Unit]" }
        unit && /^(After|Before|Wants|Requires|BindsTo|PartOf)=/ {
            sub(/=/, " ")
            for (i = 2; i <= NF; i++) print $1 "=" $i
        }
    ' "$file" | sort) || { echo "Wrong order in $file" >&2; exit 1; }
}
panel=(sokmo-{web,worker,maintenance,background}.service)
for unit in "${panel[@]}"; do
    check_order "$work/units/$unit" Wants=network-online.target After=network-online.target \
        After={postgresql,mysql,mariadb,ssh,caddy,nginx}.service After=ssh.socket After=php8.{3,4,5,6}-fpm.service
done
grep -Fxq 'TimeoutStopSec=30' "$work/units/sokmo-web.service"

# The next reload finds sites added after the panel, including every instance of the worker template.
install_site_order
generator=$work/units-generators/sokmo-panel
mkdir "$work/alone" "$work/generated"
sed 's/^Slice=.*/Slice=system.slice/' ops/templates/site-web.service >"$work/units/other-web.service"
"$generator" "$work/alone"
[[ -z $(find "$work/alone" -mindepth 1) ]]
cp ops/templates/site-web.service "$work/units/app-web.service"
cp ops/templates/site-php-web.service "$work/units/shop-web.service"
cp ops/templates/site-worker.service "$work/units/shop-worker@.service"
cp ops/templates/site-scheduler.service "$work/units/shop-scheduler.service"
cp ops/templates/site-hold.service "$work/units/app-hold.service"
cp crates/sokmo-engine/src/redis/site-redis.service "$work/units/shop-redis.service"
"$generator" "$work/generated"
for unit in {app-web,shop-web,shop-worker@,shop-scheduler,app-hold,shop-redis}.service; do
    check_order "$work/generated/$unit.d/50-sokmo-panel.conf" "${panel[@]/#/Before=}"
done
echo "ok: panel services stop before SSH, web servers, databases and sites"

# The page for a panel that is away stands inside the web server's own file.
[[ $(away_page) == '<!doctype html>'*'Sokmo is not answering yet'*'</html>' && $(away_page) != *[\`\'\$\{\}]* ]]
grep -Fq "return 200 '$(away_page)';" <(domain=panel.example.com port=8000 nginx_site)
grep -Fq "respond \`$(away_page)\` {err.status_code}" <(domain=panel.example.com port=8000 caddy_site)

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
    # The installer runs the release's copy to publish local setup availability.
    cp "$work/installer" "$work/staging/ops/install.sh"
    # shellcheck disable=SC2034 # install_updater reads them
    staging=$work/staging release=v0.1.0-000000000000
    (export -f install && web_server=nginx install_updater)
    unset -f install
    cmp "$work/installer" "$work/lib/sokmo-update/current/install.sh"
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
    check_order "$work/units/sokmo-update-boot.service" "${panel[@]/#/After=}" After={postgresql,caddy,nginx}.service
    if command -v perl >/dev/null; then perl -c "$work/needrestart/conf.d/51-sokmo-update.conf" 2>/dev/null; fi
    if command -v systemd-analyze >/dev/null; then
        mkdir -p "$work/home/panel/current"
        cp /bin/true "$work/home/panel/current/sokmo"
        systemd-analyze verify --recursive-errors=no "$work/units"/sokmo-{web,worker,maintenance,background}.service \
            "$work/units/sokmo-update.socket" "$work/units/sokmo-update-boot.service" \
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
gpg --batch --dearmor < ops/sokmo-release-key.asc | cmp - "$work/pin.gpg"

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

# The installer looks for a PostgreSQL with the lines of step 5. ops/sync-ubuntu-check.sh copies them.
foreign_check() { sed -n '/^# BEGIN FOREIGN CHECK$/,/^# END FOREIGN CHECK$/p' "$1"; }
[[ $(foreign_check ops/install.sh) == *$'\n'*'# END FOREIGN CHECK' ]]
diff <(foreign_check ops/provision/05-postgresql.sh) <(foreign_check ops/install.sh) ||
    { echo "Run ops/sync-ubuntu-check.sh" >&2; exit 1; }

# The questions, on a pseudo terminal. The installer needs bash 5, which macOS lacks.
if ((BASH_VERSINFO[0] < 5)) || ! command -v python3 >/dev/null; then
    echo "Skipped the questions: they need bash 5 and python3."
    exit 0
fi
export ASK=$work/ask TERM=xterm-256color
unset NO_COLOR
mkdir -p "$ASK/dns"
sed -e "s|/var/lib/sokmo-installer|$ASK/state|g" -e "s|/home/sokmo-panel|$ASK/home|g" -e "s|/proc/meminfo|$ASK/meminfo|g" \
    -e "s|/etc/|$ASK/etc/|g" ops/install.sh > "$ASK/install.sh"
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
systemctl() {
    if [[ ${!#} == systemd-resolved.service ]]; then [[ ! -f $ASK/no-resolver ]]; return; fi
    [[ " $(cat "$ASK/running") " == *" ${!#%.service} "* ]]
}
# Without that resolver. Only `-s hosts:dns` leaves /etc/hosts out, and nothing says why there is no address.
getent() {
    local found
    found=$(sed -nE 's/.* IN A+ ([^ ]+) .*/\1/p' "$ASK/dns/${!#}" 2>/dev/null || true)
    [[ $* == '-s hosts:dns ahosts '* ]] || found+=$'\n'$(cat "$ASK/hosts" 2>/dev/null || true)
    awk 'NF { print $1, "STREAM"; print $1, "DGRAM"; found = 1 } END { exit found ? 0 : 2 }' <<<"$found"
}
# As the real one, it can end with 0 when it could not ask.
ss() {
    if [[ $* == *5432* ]]; then
        [[ ! -f $ASK/ss-error ]] || cat "$ASK/ss-error" >&2
        cat "$ASK/on-5432"
        return "$(cat "$ASK/ss-status" 2>/dev/null || echo 0)"
    fi
    if grep -q apache2 "$ASK/running"; then echo 'LISTEN 0 511 *:80 *:* users:(("apache2",pid=7,fd=4),("apache2",pid=8,fd=4))'; fi
}
# As the real one, it ends with 1 when it knows none of them, and with 2 when it cannot read its list.
dpkg-query() {
    if [[ -f $ASK/packages-error ]]; then cat "$ASK/packages-error" >&2; return 2; fi
    [[ -s $ASK/packages ]] || return 1
    cat "$ASK/packages"
}
# What step 5 says, which has the same lines.
if [[ -n ${STEP_FIVE:-} ]]; then
    in_the_way=$(postgresql_in_the_way)
    echo "STEP FIVE ${in_the_way:-goes on}"
    exit 0
fi
# The end of an install, with the link in $END.
if [[ -n ${END:-} ]]; then
    exec 3<>/dev/tty
    look 3
    log=/dev/null domain=panel.example.com version=v1.0.0 started=$SECONDS web_server=${SERVES:-nginx}
    show_ready "$END"
    exit 0
fi
# The whole installer, up to its lock. That is the first thing after the check that it needs from the server.
if [[ -n ${WHOLE:-} ]]; then
    flock() { echo "WENT ON"; exit 0; }
    main "$@"
fi
read_args "$@"
[[ -n $domain ]] || find_domain
check_args
echo "RESULT $domain,$email,$web_server,$version"
RUN
record() { printf '%s IN %s %s    -- link: eth0\n' "$1" "$2" "$3" >> "$ASK/dns/$1"; }
empty_server() {
    rm -rf "${ASK:?}"/{state,home,dns,etc,hosts,no-resolver,ss-error,ss-status,packages-error}
    mkdir "$ASK/dns"
    : > "$ASK/packages"
    : > "$ASK/on-5432"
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
# What the terminal shows as one line, for sentences that the installer breaks.
flat() { tr -s ' \n' ' ' < "$ASK/screen" > "$ASK/words" && mv "$ASK/words" "$ASK/screen"; }
hides() { if grep -Fq -- "$1" "$ASK/screen"; then cat "$ASK/screen" >&2; echo "The terminal shows: $1" >&2; exit 1; fi; }
unchanged() { [[ ! -e $ASK/state && ! -e $ASK/home ]] || { echo "Something changed before the questions were over" >&2; exit 1; }; }
domain=('Domain of the panel' 'panel.example.com\r')
rest=("Email for Let's Encrypt" 'you@sokmo.io\r' 'Web server ' '\r' 'now? [Y/n]' '\r')

empty_server
asks 0 "${domain[@]}" "${rest[@]}"
shows '✓ Ubuntu 26.04 LTS, x86-64' '✓ 2 GB memory, 38 GB of disk free' '✓ No web server runs here yet' \
    '✓ Points to this server (203.0.113.10)' '› Nginx' 'Install Sokmo 1.0.0 now?' 'RESULT panel.example.com,you@sokmo.io,nginx,v1.0.0'
unchanged

asks 0 'Domain of the panel' 'https://panel.example.com/\r' 'Type a domain' '\r' 'Type a domain' ' Panel.Example.com \r' \
    "Email for Let's Encrypt" 'you@domain\r' 'Type an address' '\r' 'Web server ' 'apache\r' 'Type nginx or caddy' 'Caddy\r' 'now?' 'yes\r'
shows 'RESULT panel.example.com,,caddy,v1.0.0'

asks 0 'Domain of the panel' 'old.example.com\r' 'another domain' '\r' 'another domain' 'c\r' 'Domain of the panel' 'new.example.com\r' \
    'no DNS record for it yet' '' 'another domain' 's\r' "${rest[@]}"
shows '! Points to 198.51.100.7, and this server is 203.0.113.10' 'record with 203.0.113.10.' 'RESULT new.example.com,'
[[ $(grep -c 'Points to 198.51.100.7' "$ASK/screen") == 2 ]]

record half.example.com A 203.0.113.10
record half.example.com AAAA 2001:db8::7
asks 0 'Domain of the panel' 'half.example.com\r' 'another domain' 's\r' "${rest[@]}"
flat
shows 'and also to 2001:db8::7' 'Compare it'
record six.example.com AAAA 2001:db8::7
asks 0 'Domain of the panel' 'six.example.com\r' 'another domain' 's\r' "${rest[@]}"
flat
shows '! Points to 2001:db8::7, and this server is 2001:db8::10'

# Behind NAT the server cannot know, and behind a proxy nobody can.
echo '10.0.0.5 ' > "$ASK/addresses"
asks 0 'Domain of the panel' 'old.example.com\r' "${rest[@]}"
flat
shows '✓ Points to 198.51.100.7' 'does not know a public IPv4 address of its own'
hides 'look again'
# An IPv6 address of its own says nothing about its IPv4 address.
echo '10.0.0.5 2001:db8::10 ' > "$ASK/addresses"
asks 0 "${domain[@]}" "${rest[@]}"
flat
shows '✓ Points to this server (2001:db8::10)' 'also points to 203.0.113.10' 'does not know a public IPv4 address of its own'
hides 'look again'
asks 0 'Domain of the panel' 'old.example.com\r' "${rest[@]}"
flat
shows '✓ Points to 198.51.100.7' 'does not know a public IPv4 address of its own'
hides 'look again'
empty_server
record proxied.example.com A 104.21.7.7
asks 0 'Domain of the panel' 'proxied.example.com\r' "${rest[@]}"
shows '✓ Goes through Cloudflare (104.21.7.7)' 'there: 203.0.113.10.'
hides 'look again'
# The mode there, in an order that also helps when "Flexible" is set already. Nobody else reads about it.
cloudflare_order='set the record to "DNS only", wait until the panel opens, choose "Full (strict)" under SSL/TLS, Overview, Configure, and only then turn the proxy on. With "Flexible" the panel goes in circles and does not open.'
flat
shows "$cloudflare_order"
asks 0 "${domain[@]}" "${rest[@]}"
hides 'Flexible'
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
flat
shows '! This domain could not be checked in the DNS'
hides 'Points to this server'
hides 'no DNS record'
empty_server
# Without the resolver of systemd: only the DNS counts, not a line in /etc/hosts, and no answer has no reason.
touch "$ASK/no-resolver"
asks 0 "${domain[@]}" "${rest[@]}"
shows '✓ Points to this server (2001:db8::10)'
rm "$ASK/dns/panel.example.com"
for line in '' 203.0.113.10; do
    echo "$line" > "$ASK/hosts"
    asks 0 "${domain[@]}" 'another domain' 's\r' "${rest[@]}"
    flat
    shows '! This domain could not be checked in the DNS'
    hides 'Points to this server'
    hides 'no DNS record'
done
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
shows 'RESULT panel.example.com,you@sokmo.io,nginx,'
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

# A PostgreSQL that is somebody's own, before any question: also before the ones about the disk and the web server.
cluster() { mkdir -p "$ASK/etc/postgresql/$1/main"; touch "$ASK/etc/postgresql/$1/main"/{postgresql,pg_ident}.conf; }
sokmo_source() { mkdir -p "$ASK/etc/apt/sources.list.d"; echo '# Managed by Sokmo.' > "$ASK/etc/apt/sources.list.d/pgdg.sources"; }
refused_with() {
    echo 3000 > "$ASK/disk"
    echo nginx > "$ASK/running"
    asks 2
    flat
    shows '✓ Ubuntu 26.04 LTS' "$@" 'Stopped. Nothing has changed on this server.'
    hides '[Y/n]'
    hides '[y/N]'
    hides 'Domain of the panel'
    unchanged
    for name in nginx caddy; do
        WHOLE=1 asks 2 -- --domain panel.example.com --web-server "$name"
        # An error is one line, which only the terminal breaks.
        tr -d '\n' < "$ASK/screen" > "$ASK/words"
        mv "$ASK/words" "$ASK/screen"
        shows '[err] ' "$@" 'Nothing was changed on this server.'
        hides 'WENT ON'
        unchanged
    done
}
goes_on() {
    asks 0 "${domain[@]}" "${rest[@]}"
    updates --domain panel.example.com
}
# Also step 5 lets it pass, so an update does not end in the middle.
updates() {
    WHOLE=1 asks 0 -- "$@"
    shows 'WENT ON'
    STEP_FIVE=1 asks 0
    shows 'STEP FIVE goes on'
}
empty_server
goes_on
for version in 16 18; do
    empty_server
    cluster "$version"
    refused_with 'PostgreSQL is on this server already' 'Use another server.'
    # Its package without a cluster, also when apt was stopped in the middle.
    for state in installed unpacked half-configured; do
        empty_server
        printf 'installed postgresql-common\n%s postgresql-%s\n' "$state" "$version" > "$ASK/packages"
        refused_with 'PostgreSQL is on this server already'
    done
done
empty_server
echo 'LISTEN 0 4096 0.0.0.0:5432 0.0.0.0:* users:(("docker-proxy",pid=7,fd=4))' > "$ASK/on-5432"
refused_with 'docker-proxy has port 5432'
# A question that failed is not an empty server. `ss` can say so and end with 0.
empty_server
echo "dpkg-query: error: failed to open package info file '/var/lib/dpkg/status'" > "$ASK/packages-error"
refused_with 'could not read the list of installed packages' 'sudo dpkg --audit'
for status in 0 1; do
    empty_server
    echo 'Cannot open netlink socket: Address family not supported by protocol' > "$ASK/ss-error"
    echo "$status" > "$ASK/ss-status"
    refused_with 'could not see whether a program has port 5432' 'sudo ss -ltnp'
done
# Settings without a usable domain are no panel, as for the question.
for saved in '' 'domain=' 'domain=panel'; do
    empty_server
    cluster 16
    mkdir "$ASK/state"
    printf '%s\nemail=\nversion=v0.9.0\n' "$saved" > "$ASK/state/settings"
    asks 2
    shows 'PostgreSQL is on this server already'
    hides 'Domain of the panel'
    WHOLE=1 asks 2 -- --domain panel.example.com
    shows 'PostgreSQL is on this server already'
    hides 'WENT ON'
done
# Only the programs that connect to one, and a server that was removed with its cluster.
empty_server
printf '%s\n' 'installed postgresql-client' 'installed postgresql-client-16' 'installed postgresql-client-common' \
    'installed postgresql-common' 'config-files postgresql-16' 'not-installed postgresql-18' > "$ASK/packages"
goes_on
# Sokmo's own, after a run that was cut off: in the middle of the packages, with a cluster, and without the source.
empty_server
sokmo_source
echo 'unpacked postgresql-18' > "$ASK/packages"
goes_on
cluster 18
echo 'installed postgresql-18' > "$ASK/packages"
echo 'LISTEN 0 200 127.0.0.1:5432 0.0.0.0:* users:(("postgres",pid=7,fd=6))' > "$ASK/on-5432"
goes_on
rm "$ASK/etc/apt/sources.list.d/pgdg.sources"
echo 'sokmo postgres postgres' > "$ASK/etc/postgresql/18/main/pg_ident.conf"
goes_on
# A panel that is here, after somebody took the package source away. Step 5 had written both signs.
mkdir -p "$ASK/state" "$ASK/home/panel/releases/one"
printf 'domain=panel.example.com\nemail=\nversion=v0.9.0\n' > "$ASK/state/settings"
updates
rm "$ASK/state/settings"
ln -s releases/one "$ASK/home/panel/current"
updates --domain panel.example.com
mkdir "$ASK/home/panel/shared"
echo 'APP_URL=https://panel.example.com' > "$ASK/home/panel/shared/.env"
asks 0 'Enter for panel.example.com' '\r' "${rest[@]:0:2}" 'now?' '\r'

# What the options say is not asked.
empty_server
asks 0 "${domain[@]}" 'now?' '\r' -- --email me@sokmo.io --web-server caddy --version v0.9.0
shows 'Install Sokmo 0.9.0 now?' 'RESULT panel.example.com,me@sokmo.io,caddy,v0.9.0'
hides "Let's Encrypt"
for address in me@example.com me@mail.Example.org me@panel.test me@localhost.localhost; do
    asks 2 -- --domain panel.example.com --email "$address"
    shows "Let's Encrypt refuses $address, because"
done
asks 0 -- --domain panel.example.com --email me@example.community
# An update goes on without the address that an older installer took.
mkdir -p "$ASK/verified"/{release,ops} && : > "$ASK/verified/checksum"
asks 0 -- --verified "$ASK/verified" --version v1.0.0 --domain panel.example.com --email me@example.com
shows 'RESULT panel.example.com,,'
asks 0 "${domain[@]}" "Email for Let's Encrypt" 'me@example.com\r' 'refuses an example address' '\r' "${rest[@]:2}"
shows 'RESULT panel.example.com,,nginx,'
asks 0 "${domain[@]}" 'Web server ' '\r' 'now?' '\r' -- --email ''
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
printf 'domain=panel.example.com\nemail=you@sokmo.io\nweb_server=caddy\n' > "$ASK/state/settings.asked"
asks 0 'Enter for panel.example.com' '\r' 'Enter for you@sokmo.io' '\r' 'Enter for Caddy, or type nginx' '\r' 'now?' '\r'
shows 'optional, Enter for you@sokmo.io' 'RESULT panel.example.com,you@sokmo.io,caddy,'
printf 'domain=panel.example.com\nemail=you@sokmo.io\nversion=v0.9.0\n' > "$ASK/state/settings"
asks 0
[[ $(<"$ASK/screen") == 'RESULT panel.example.com,you@sokmo.io,,latest' ]]
rm "$ASK/state/settings.asked"
printf 'domain=\nemail=you@sokmo.io\nversion=v0.9.0\n' > "$ASK/state/settings"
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

# The end: one line for the panel and one for its address, for each answer of the DNS.
# The token is as long as a real one (src/models/owner_setup.rs).
link='https://panel.example.com/login#setup=0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKL'
grep -Fq 'laravel::str::random(48)' src/models/owner_setup.rs
# fits <size>: what the installer wrote itself, before the terminal breaks it. Only the link may be longer.
fits() {
    sed -E $'s/\e\\[[0-9;?]*[A-Za-z]//g; s/\r//g' "$ASK/raw" | grep -vF "$link" |
        awk -v most="${1#*x}" 'length > most { print; found = 1 } END { exit found || !NR }' ||
        { echo "A line has more than ${1#*x} columns" >&2; exit 1; }
}
ends() {
    local size=$1
    shift
    END=$link python3 scripts/on-a-terminal.py --size "$size" --raw "$ASK/raw" -- bash "$ASK/run.sh" > "$ASK/screen" 2>&1
    fits "$size"
    # The link is longer than some terminals, which break it.
    [[ $(tr -d '\n' < "$ASK/screen") == *"$link"* ]] || { echo "The link is not whole" >&2; exit 1; }
    flat
    shows '✓ Sokmo 1.0.0 is ready' 'sudo cat /root/sokmo-setup-link' 'sudo journalctl -u sokmo-certificates' "$@"
    # The words of the question for the domain do not come again.
    hides 'Points to'
    hides 'There is no DNS record'
}
soon='The page opens when its certificate is there, usually within a minute.'
unsure='If the page does not open, look first where panel.example.com leads.'
for size in 24x80 24x60; do
    empty_server
    ends "$size" '✓ panel.example.com leads to this server' "$soon"
    hides '!'
    hides 'Flexible'
    rm "$ASK/dns/panel.example.com"
    ends "$size" '! panel.example.com does not lead here yet.' 'this server is 203.0.113.10.' \
        'The page usually opens a minute after panel.example.com leads here.'
    hides "$soon"
    record panel.example.com A 198.51.100.7
    ends "$size" '! panel.example.com does not lead here yet.'
    record panel.example.com A 203.0.113.10
    ends "$size" '! panel.example.com leads to this server, and also to 198.51.100.7, which this server does not have.' \
        'Compare it with the addresses at your provider. If it is another server, correct that record.' "$unsure"
    # The other family works through an address that this server does not know, so nobody may take its record away.
    echo '10.0.0.5 2001:db8::10 ' > "$ASK/addresses"
    rm "$ASK/dns/panel.example.com"
    record panel.example.com A 203.0.113.10
    record panel.example.com AAAA 2001:db8::10
    ends "$size" '! panel.example.com leads to this server, and also to 203.0.113.10. Sokmo could not check that one' \
        'does not know a public IPv4 address of its own. Compare it with the one at your provider.' "$unsure"
    hides 'another'
    hides 'emove'
    hides 'orrect'
    rm "$ASK/dns/panel.example.com"
    record panel.example.com A 203.0.113.10
    ends "$size" '! Sokmo could not check whether panel.example.com leads here. It leads to 203.0.113.10' \
        'does not know a public IPv4 address of its own. Compare it with the one at your provider.' "$unsure"
    empty_server
    rm "$ASK/dns/panel.example.com"
    record panel.example.com A 104.16.0.1
    ends "$size" '! Sokmo could not check whether panel.example.com leads here' 'through Cloudflare' 'must lead to 203.0.113.10.' "$cloudflare_order" "$unsure"
    echo 'panel.example.com: resolve call failed: Query timed out' > "$ASK/dns/panel.example.com.A"
    ends "$size" '! Sokmo could not check in the DNS whether panel.example.com leads here.' 'must lead to 203.0.113.10.' "$unsure"
    # Without the resolver of systemd, a line in /etc/hosts is no answer of the DNS.
    empty_server
    rm "$ASK/dns/panel.example.com"
    touch "$ASK/no-resolver"
    for line in '' 203.0.113.10; do
        echo "$line" > "$ASK/hosts"
        ends "$size" '! Sokmo could not check in the DNS whether panel.example.com leads here.' "$unsure"
    done
    empty_server
    echo '10.0.0.5 ' > "$ASK/addresses"
    ends "$size" '! Sokmo could not check whether' 'It leads to 203.0.113.10, and this server does not know a public IPv4 address of its own.' "$unsure"
    rm "$ASK/dns/panel.example.com"
    ends "$size" '! panel.example.com does not lead here yet. Correct its DNS first. If'

    # What the two web servers are, before the answer.
    empty_server
    python3 scripts/on-a-terminal.py --size "$size" --raw "$ASK/raw" "${domain[@]}" "${rest[@]}" -- bash "$ASK/run.sh" > "$ASK/screen"
    fits "$size"
    flat
    shows 'Caddy gets its certificate without a second program.' 'only for the panel, not' 'you cannot change it later.'
done
empty_server
# Caddy gets the certificate itself, so its own log says why there is none.
SERVES=caddy END=$link python3 scripts/on-a-terminal.py -- bash "$ASK/run.sh" > "$ASK/screen"
shows 'sudo journalctl -u caddy'
hides 'sokmo-certificates'

status=0
python3 scripts/on-a-terminal.py --none -- bash "$ASK/run.sh" > "$ASK/screen" 2>&1 || status=$?
[[ $status == 2 && $(<"$ASK/screen") == '[err] --domain is required (for example --domain panel.example.com).' ]]
unchanged
echo "ok: the questions"
