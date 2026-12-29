#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot:
#
#   - apt's own output for PHP, PostgreSQL, Ubuntu security, other and kernel packages is read right.
#     The output is kept in /root/sokmo-updates-output, for the fixtures of the unit tests;
#   - a source that is blocked, has a wrong key, is past its end date, is missing or has no lists is
#     never "up to date", and does not hide the other sources;
#   - a look waits for apt's own daily work, and apt's daily work waits for a look;
#   - the timer runs every 3 hours, at a minute that stays the same on one server;
#   - after OpenSSL is replaced, a PHP site uses the new one without losing a short request, and a Rust
#     site is named but goes on. A request that needs more than 10 seconds is cut off;
#   - `updates restart` restarts a service on old files, and neither PostgreSQL nor a Rust site;
#   - a failure of the agent never reaches apt.
#
# It breaks package sources for a moment and installs older copies of some packages, so run it only on
# a server you can throw away. Needs root, Ubuntu 24.04 or 26.04 set up by Sokmo as an app server (with
# Caddy or Nginx, the group sokmo-sites and "app" in /var/lib/sokmo/role.json) and no sites. With Nginx,
# test-authority.sh beside this script makes the certificates. It uses its own build of the agent, and
# puts the server's agent, its files and its PHP versions back at the end:
#
#   cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-agent
#
#   test-agent-updates.sh all <new agent>   every check, about 15 minutes
#   test-agent-updates.sh clean             put everything back, also after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
work=/var/tmp/sokmo-updatestest
output=/root/sokmo-updates-output
state=/var/lib/sokmo/updates.json
lists=/var/lib/apt/lists
php_source=/etc/apt/sources.list.d/sokmo-php.sources
php_key=/usr/share/keyrings/sokmo-php.asc
# Everything the new agent writes that an older one does not know, or writes in its own way.
files=("$state" /etc/apt/apt.conf.d/54sokmo-php /etc/apt/apt.conf.d/55sokmo-updates
    "$units/sokmo-updates.service" "$units/sokmo-updates.timer")
php=8.5
here=$(cd "$(dirname "$0")" && pwd)
web_user=caddy
web_field=''
web_key=/usr/share/keyrings/caddy-stable-archive-keyring.gpg
web_source=dl.cloudsmith.io
if grep -qs nginx /var/lib/sokmo/web_server.json; then
    web_user=nginx
    web_field=',"web_server":"nginx"'
    web_key=/usr/share/keyrings/nginx-archive-keyring.gpg
    web_source=nginx.org
fi
daily=(apt-daily.timer apt-daily-upgrade.timer)
failures=0
skipped=0
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }

check() { # <what> <command…>
    local what=$1
    shift
    if "$@" >/dev/null 2>&1; then
        echo "[ok]   $what"
    else
        echo "[FAIL] $what"
        failures=$((failures + 1))
    fi
}
same() { # <what> <found> <expected>
    check "$1" test "$2" = "$3"
    [[ $2 == "$3" ]] || printf '       found:    %s\n       expected: %s\n' "$2" "$3"
}
skip() {
    echo "[SKIP] $1"
    skipped=$((skipped + 1))
}
fails() { ! "$@"; }
has() { [[ $1 == *"$2"* ]]; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.5
    done
    return 1
}
# A package that was removed keeps its version there, as long as its settings stay.
installed() { dpkg-query -W -f '${db:Status-Status} ${Version}' "$1" 2>/dev/null | sed -n 's/^installed //p'; }

# The agent's answer

status() { "$agent" updates status </dev/null; }
look() { "$agent" updates look </dev/null; }
ask() { # <expression>: about the answer, which is `s`
    status | python3 -c 'import json, sys
s = json.load(sys.stdin)
def source(kind): return next((x for x in s["sources"] if x["kind"] == kind), {})
def waits(kind, program=None):
    found = (x for x in s["waiting"] or [] if x["kind"] == kind)
    return next((x for x in found if program is None or x.get("program") == program), {})
def old(kind): return [x for x in s["old_files"] if x["kind"] == kind]
print(eval(sys.argv[1]))' "$1"
}
says() { [[ $(ask "bool($1)") == True ]]; }
keep() { # <name>: standard input, for the fixtures
    tee "$output/$1" >/dev/null
}

# Jobs

field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
job() { # <install|remove> <version>: prints how it ended
    local time random id answer
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    id="${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
    printf '{"id":"%s","work":{"kind":"%s_php","version":"%s"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' \
        "$id" "$1" "$2" | "$agent" job start >/dev/null
    while answer=$("$agent" job status "$id" </dev/null) && [[ $(field state <<<"$answer") == running ]]; do sleep 2; done
    field state <<<"$answer"
}

# Older packages: the same files with a lower version. No source keeps its old releases for long.

candidate_from() { # <package> <text in the source>: installed, newest, and its newest is from there
    local policy version
    policy=$(apt-cache policy "$1")
    version=$(sed -n 's/^  Candidate: //p' <<<"$policy")
    [[ -n $version && $(installed "$1") == "$version" ]] || return 1
    # The lines below the candidate, up to the next version.
    policy=$(awk -v v="$version" '$1 == "***" { $1 = ""; $0 = $0 } $1 == v && NF == 2 { on = 1; next }
        on && NF == 2 && $2 ~ /^-?[0-9]+$/ { exit } on' <<<"$policy")
    has "$policy" "$2"
}
first_from() { # <text in the source> <package…>
    local text=$1 package
    shift
    for package in "$@"; do
        if candidate_from "$package" "$text"; then
            echo "$package"
            return
        fi
    done
}
older() { # <package>
    local folder=$work/older/$1
    rm -rf "$folder"
    mkdir -p "$folder"
    chown _apt "$folder"
    (cd "$folder" && apt-get download "$1" >/dev/null 2>&1 && dpkg-deb -R ./*.deb files)
    # Just below the newest, so that packages that need "at least" a version stay content.
    sed -i 's/^Version: .*/&~sokmotest/' "$folder/files/DEBIAN/control"
    dpkg-deb --build "$folder/files" "$folder/older.deb" >/dev/null
    echo "$1" >>"$work/older.list"
    dpkg --force-downgrade -i "$folder/older.deb" >/dev/null 2>&1
    # apt plans nothing while a dependency is broken.
    apt-get check >/dev/null 2>&1
}
newest_again() {
    local packages
    [[ -e $work/older.list ]] || return 0
    mapfile -t packages <"$work/older.list"
    # Together: one of them can need another in its newest version.
    apt-get install -yq --allow-downgrades "${packages[@]}" >/dev/null 2>&1 </dev/null ||
        echo "Could not renew ${packages[*]}." >&2
    rm -f "$work/older.list"
}

# The server's own agent and files

use_new_agent() { # <build>
    local file
    mkdir -p "$work/before"
    for file in "${files[@]}"; do
        if [[ -e $file ]]; then cp -a "$file" "$work/before/"; fi
    done
    for version in 8.3 8.4 8.5 8.6; do
        if [[ -n $(installed "php$version-cli") ]]; then echo "$version"; fi
    done >"$work/before/php"
    cp -a "$agent" "$work/before/agent.part"
    mv "$work/before/agent.part" "$work/before/agent"
    install -m 755 "$1" "$agent.new"
    mv -f "$agent.new" "$agent"
}
put_back() {
    local file version
    [[ -e $work/before/agent ]] || return 0
    # The new agent knows how to remove what it installed.
    # The one chosen for the terminal can only go last.
    for version in 8.3 8.4 8.5 8.6 8.3 8.4 8.5; do
        if [[ -n $(installed "php$version-cli") ]] && ! grep -qx "$version" "$work/before/php"; then
            echo "PHP $version is removed again: $(job remove "$version")"
        fi
    done
    systemctl disable --now sokmo-updates.timer >/dev/null 2>&1 || true
    systemctl stop sokmo-updates.service 2>/dev/null || true
    for file in "${files[@]}"; do
        if [[ -e $work/before/${file##*/} ]]; then
            cp -a "$work/before/${file##*/}" "$file"
        # Without a version of its own before, it goes with the PHP source.
        elif [[ $file != */54sokmo-php || ! -e $php_source ]]; then
            rm -f "$file"
        fi
    done
    systemctl daemon-reload
    install -m 755 "$work/before/agent" "$agent.new"
    mv -f "$agent.new" "$agent"
    "$agent" configure </dev/null || echo "The old agent could not configure the server." >&2
    if [[ -e $units/sokmo-updates.timer ]]; then systemctl enable --now sokmo-updates.timer; fi
}

# Two sites: 1 is acme on PHP, 2 is blog in Rust

spec() { # <site>
    local name=acme kind=",\"runtime\":\"php\",\"php\":\"$php\""
    if [[ $1 == 2 ]]; then name=blog kind=''; fi
    printf '{"id":%s,"user":"%s","database":"%s_db","owner":"owner-%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":true,"port":810%s,"binary_name":"app","workers":1,"queues":[]%s%s}' \
        "$1" "$name" "$name" "$1" "$name" "$name" "$1" "$kind" "$web_field"
}
as() { # <user> <command…>
    local user=$1
    shift
    (cd / && umask 027 && exec runuser -u "$user" -- env HOME="/home/$user" "$@" </dev/null)
}
make_sites() {
    local release
    if [[ $web_user == nginx ]]; then "$here/test-authority.sh" start {acme,www.acme,blog,www.blog}.internal; fi
    spec 1 | "$agent" site apply
    spec 2 | "$agent" site apply
    release=/home/acme/acme/releases/one
    as acme mkdir -p "$release/public"
    # Long enough that every update finds open requests.
    # One long sleep would end at once when PHP is told to reload.
    # shellcheck disable=SC2016
    as acme sh -c 'echo "<?php if (isset(\$_GET[\"seconds\"])) { touch(\"/home/acme/began.\" . (int) \$_GET[\"seconds\"]); for (\$end = microtime(true) + (int) \$_GET[\"seconds\"]; microtime(true) < \$end;) { usleep(50000); } } usleep(400000); echo \"fine\";" >"$1/public/index.php"' sh "$release"
    as acme setfacl -m "u:$web_user:x" -- "$release"
    as acme setfacl -R -m "u:$web_user:rX,d:u:$web_user:rx" -- "$release/public"
    as acme ln -sfn "$release" /home/acme/acme/current
    release=/home/blog/blog/releases/one
    as blog mkdir -p "$release"
    # A program that loads OpenSSL, as most Rust apps with system TLS do.
    # shellcheck disable=SC2016
    as blog sh -c 'printf "#!/usr/bin/python3\nimport signal, ssl\nsignal.pause()\n" >"$1/app"; chmod 750 "$1/app"' sh "$release"
    as blog ln -sfn "$release" /home/blog/blog/current
    systemctl start acme-web.socket
    "$agent" unit 1 start web </dev/null
    "$agent" unit 2 start web </dev/null
}
drop_sites() {
    local id
    for id in 2 1; do
        if [[ -e /var/lib/sokmo/sites/$id.json || -e /var/lib/sokmo/sites/$id.creating ]]; then
            "$agent" site remove "$id" </dev/null >/dev/null 2>&1 || echo "Could not remove site $id." >&2
        fi
    done
    if [[ -e /var/lib/sokmo-test-authority ]]; then "$here/test-authority.sh" stop; fi
}
get() { curl -sk -m 30 --resolve acme.internal:443:127.0.0.1 https://acme.internal/; }
long() { # <seconds>: keeps the answer, then its status and how long it took
    curl -sk -m 40 -o "$work/long.$1" -w '%{http_code} %{time_total}' \
        --resolve acme.internal:443:127.0.0.1 "https://acme.internal/?seconds=$1" >"$work/long.$1.end"
}
serves() { [[ $(get) == fine ]]; }
main_pid() { systemctl show -p MainPID --value "$1"; }
since() { systemctl show -p ExecMainStartTimestampMonotonic --value "$1"; }
old_ssl() { # <unit>: its main process runs a deleted OpenSSL
    grep -qE '/libssl\.so.* \(deleted\)$' "/proc/$(main_pid "$1")/maps"
}
load() { # four visitors, each with one request after the other
    local n
    rm -f "$work"/load.*
    touch "$work/go"
    for n in 1 2 3 4; do
        (while [[ -e $work/go ]]; do
            if serves; then echo ok; else echo lost; fi >>"$work/load.$n"
        done) &
    done
}
load_ends() { # sets $lost and $requests
    rm -f "$work/go"
    wait
    lost=$(cat "$work"/load.* | grep -c lost || true)
    requests=$(cat "$work"/load.* | wc -l)
}

daily_ended() {
    ! systemctl show -p ActiveState --value apt-daily.service apt-daily-upgrade.service | grep -qE '^(de)?activating'
}

clean() {
    rm -f "$work/go"
    if [[ -e $work/lists ]]; then
        rm -rf "$lists"
        mv "$work/lists" "$lists"
    fi
    if [[ -e $work/php.sources ]]; then mv "$work/php.sources" "$php_source"; fi
    if [[ -e $work/php.key ]]; then mv "$work/php.key" "$php_key"; fi
    if [[ -e $work/web.key ]]; then mv "$work/web.key" "$web_key"; fi
    sed -i '/# sokmo-updatestest$/d' /etc/hosts
    ip route del unreachable 192.0.2.1 2>/dev/null || true
    rm -f /etc/apt/sources.list.d/updatestest.sources
    if mountpoint -q "$agent"; then umount "$agent"; fi
    systemctl stop updatestest.service 2>/dev/null || true
    rm -f "$units/updatestest.service"
    systemctl daemon-reload
    newest_again
    drop_sites
    put_back
    systemctl start "${daily[@]}" || true
    rm -rf "$work"
}

ended_key() { # prints a key that ended in 2024
    mkdir -m 700 "$work/gnupg"
    gpg --homedir "$work/gnupg" --batch --quiet --faked-system-time 20240101T000000 --passphrase '' \
        --quick-gen-key ended rsa3072 sign 30d 2>/dev/null
    gpg --homedir "$work/gnupg" --batch --quiet --export ended
    gpgconf --homedir "$work/gnupg" --kill all
    rm -rf "$work/gnupg"
}

# With a new key the agent looks by itself. That look and an apt command of this script would meet.
no_look() {
    ! systemctl show -p ActiveState -p Job sokmo-updates.service | grep -qE '^(ActiveState=activating|Job=[1-9])'
}

update_again() { # apt's own end counts, so a lock or a lost network is no good answer
    wait_for 300 no_look || return 1
    apt-get -q update 2>&1 | keep update-key-again.txt
}

expired_source() { # a small source of our own, signed, that ended yesterday
    local root=$work/repo release
    mkdir -p "$root/dists/test/main/binary-amd64"
    : >"$root/dists/test/main/binary-amd64/Packages"
    mkdir -m 700 "$work/gnupg"
    gpg --homedir "$work/gnupg" --batch --quiet --passphrase '' --quick-gen-key updatestest rsa3072 sign never 2>/dev/null
    gpg --homedir "$work/gnupg" --batch --armor --export updatestest >"$work/repo.asc"
    release=$root/dists/test/Release
    cat >"$release" <<EOF
Origin: Example
Suite: test
Codename: test
Architectures: amd64
Components: main
Date: $(date -Ru -d '3 days ago')
Valid-Until: $(date -Ru -d yesterday)
SHA256:
 $(sha256sum "$root/dists/test/main/binary-amd64/Packages" | cut -d' ' -f1) 0 main/binary-amd64/Packages
EOF
    gpg --homedir "$work/gnupg" --batch --quiet --clearsign -o "$root/dists/test/InRelease" "$release"
    gpgconf --homedir "$work/gnupg" --kill all
    chmod -R a+rX "$root" "$work/repo.asc"
    cat >/etc/apt/sources.list.d/updatestest.sources <<EOF
Types: deb
URIs: file:$root
Suites: test
Components: main
Architectures: amd64
Signed-By: $work/repo.asc
EOF
}

all() {
    local new=${1:-} before answer package held start next lost requests
    [[ -x $new ]] || { echo "Name the new agent: $0 all <new agent>" >&2; exit 1; }
    new=$(realpath "$new")
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    if [[ -e $work ]]; then
        echo "An earlier run was cut off. Run '$0 clean' first." >&2
        exit 1
    fi
    exec </dev/null
    trap clean EXIT
    mkdir -p "$work" "$output"
    # Ubuntu's own daily work can start at any minute, and holds the locks of apt.
    systemctl stop "${daily[@]}"
    wait_for 900 daily_ended || { echo "Ubuntu's daily updates do not end. Try again later." >&2; exit 1; }
    # Apt's helpers and the sites' users read in it.
    chmod 755 "$work"
    use_new_agent "$new"
    echo "The agent to test: $("$agent" version | tail -1)"

    echo "== After an update of the agent"
    rm -f "$state"
    check "configure ends well" "$agent" configure
    check "the timer waits" systemctl is-active sokmo-updates.timer
    check "also after a restart of the server" systemctl is-enabled sokmo-updates.timer
    next=$(systemctl show -p NextElapseUSecRealtime --value sokmo-updates.timer)
    echo "       the next look: $next"
    # Up to 3 hours to the next round, and then the server's own delay. After that, every 3 hours.
    check "the next look is within 6 hours" test $(($(date -d "$next" +%s) - $(date +%s))) -le 21600
    systemctl restart sokmo-updates.timer
    same "a restart of the timer keeps its minute" \
        "$(systemctl show -p NextElapseUSecRealtime --value sokmo-updates.timer)" "$next"
    check "apt has the hook" grep -q 'updates refresh' <(apt-config dump DPkg::Post-Invoke)
    check "and says when dpkg begins" grep -q sokmo-dpkg-began <(apt-config dump DPkg::Pre-Invoke)
    check "the first look starts by itself" wait_for 300 test -s "$state"
    before=$(stat -c '%Y %i' "$state")
    check "configure again ends well" "$agent" configure
    sleep 3
    same "and starts no second look" "$(stat -c '%Y %i' "$state")" "$before"

    echo "== Everything is fine"
    if [[ -z $(installed "php$php-cli") ]]; then same "PHP $php is installed" "$(job install "$php")" succeeded; fi
    check "a look ends well" look
    status | keep status-fine.json
    status | sed 's/^/       /'
    check "every source was read" says 'all(x["read_at"] and not x["problem"] for x in s["sources"])'
    check "Ubuntu is known" says 'source("ubuntu")'
    check "PHP is known" says 'source("php")["name"] == "packages.sury.org"'
    check "apt could say what waits" says 's["waiting"] is not None'
    apt-get -q -s -o Debug::NoLocking=true --with-new-pkgs --ignore-hold upgrade | keep upgrade-fine.txt
    for package in /etc/apt/sources.list /etc/apt/sources.list.d/*; do
        [[ -f $package ]] || continue
        apt-get -q -o "Dir::Etc::sourcelist=$package" -o Dir::Etc::sourceparts=- --print-uris update 2>&1 |
            keep "print-uris-${package##*/}.txt"
    done

    echo "== What waits, by its origin"
    older "php$php-redis"
    older "php$php-mbstring"
    check "PHP waits" says "waits('php', '$php')[\"packages\"] >= 2"
    check "with its release" says "waits('php', '$php')[\"release\"].startswith('$php.')"
    package=$(first_from apt.postgresql.org libpq5 postgresql-client-common)
    if [[ -n $package ]]; then
        older "$package"
        check "PostgreSQL waits ($package)" says 'waits("postgresql")["packages"] >= 1'
    else
        skip "PostgreSQL waits: no package from its source is installed"
    fi
    package=$(first_from -security/ curl openssl rsync less vim-tiny tcpdump xxd wget)
    if [[ -n $package ]]; then
        older "$package"
        check "Ubuntu security waits ($package)" says 'waits("ubuntu_security")["packages"] >= 1'
    else
        skip "Ubuntu security waits: no small package has its newest version there"
    fi
    package=$(first_from -security/ linux-virtual linux-generic linux-image-virtual linux-image-generic)
    if [[ -n $package ]]; then
        older "$package"
        check "a kernel waits ($package)" says 'waits("kernel")["packages"] >= 1'
    else
        skip "a kernel waits: no kernel package has its newest version in the security archive"
    fi
    package=$(first_from "$(sed -n 's/^VERSION_CODENAME=//p' /etc/os-release)/main" bc nano tree htop less file time)
    if [[ -n $package ]]; then
        older "$package"
        check "another package waits ($package)" says 'waits("other")["packages"] >= 1'
    else
        skip "another package waits: none of the small ones is from the main archive"
    fi
    status | keep status-waiting.json
    status | sed 's/^/       /'
    apt-get -q -s -o Debug::NoLocking=true --with-new-pkgs --ignore-hold upgrade | keep upgrade-waiting.txt
    grep '^Inst' "$output/upgrade-waiting.txt" | sed 's/^/       /' || true
    apt-mark hold "php$php-redis" >/dev/null
    check "a held package has a row of its own" says "[(x['packages'], x['by_hand']) for x in s['waiting'] if x.get('held') == 'php$php-redis'] == [(1, True)]"
    check "the others wait as before" says "any(x['kind'] == 'php' and x.get('program') == '$php' and not x.get('held') for x in s['waiting'])"
    apt-mark unhold "php$php-redis" >/dev/null
    newest_again
    check "PHP does not wait after its update, without a new look" says "not waits('php')"

    echo "== Sources that cannot be read"
    before=$(ask 'source("php")["read_at"]')
    ip route add unreachable 192.0.2.1
    echo '192.0.2.1 packages.sury.org # sokmo-updatestest' >>/etc/hosts
    start=$(date +%s)
    check "a look with a blocked source ends well" look
    same "PHP cannot be reached" "$(ask 'source("php")["problem"]')" unreachable
    same "its last good look stays" "$(ask 'source("php")["read_at"]')" "$before"
    check "Ubuntu was read all the same" says "source('ubuntu')['read_at'] >= $start"
    sed -i '/# sokmo-updatestest$/d' /etc/hosts
    ip route del unreachable 192.0.2.1

    cp -a "$php_key" "$work/php.key"
    mkdir -m 700 "$work/gnupg"
    gpg --homedir "$work/gnupg" --batch --quiet --passphrase '' --quick-gen-key wrong rsa3072 sign never 2>/dev/null
    gpg --homedir "$work/gnupg" --batch --armor --export wrong >"$php_key"
    gpgconf --homedir "$work/gnupg" --kill all
    rm -rf "$work/gnupg"
    apt-get -q update 2>&1 | keep update-wrong-key.txt || true
    check "a look with a wrong key ends well" look
    same "the signature is the problem" "$(ask 'source("php")["problem"]')" signature
    mv "$work/php.key" "$php_key"

    # The agent brings the key of the web server. gpg of Ubuntu 24.04 can fail with a key that ended.
    cp -a "$web_key" "$work/web.key"
    ended_key >"$work/ended.key"
    cat "$work/ended.key" >"$web_key"
    apt-get -q update 2>&1 | keep update-ended-key.txt || true
    check "apt does not trust a key that ended" grep -qE "^(W|E):.*$web_source" "$output/update-ended-key.txt"
    check "configure ends well" "$agent" configure
    check "and brings the current key" fails cmp "$web_key" "$work/ended.key"
    check "an update of the lists ends well" update_again
    check "it read the source" grep -qE "^(Hit|Get):[0-9]+ https?://$web_source/" "$output/update-key-again.txt"
    check "and apt trusts it again" fails grep -qE "^(W|E):.*$web_source" "$output/update-key-again.txt"
    mv "$work/web.key" "$web_key"

    mv "$php_source" "$work/php.sources"
    check "a look without the PHP source ends well" look
    same "the source is missing" "$(ask 'source("php")["problem"]')" missing
    mv "$work/php.sources" "$php_source"

    expired_source
    apt-get -q update 2>&1 | keep update-expired.txt || true
    check "a look with an expired source ends well" look
    same "it is expired" "$(ask 'next(x["problem"] for x in s["sources"] if "sokmo-updatestest" in x["name"])')" expired
    rm -f /etc/apt/sources.list.d/updatestest.sources

    check "a look repairs all of it" look
    check "every source is read again" says 'all(x["read_at"] and not x["problem"] for x in s["sources"])'
    cp -a "$lists" "$work/lists"
    find "$lists" -maxdepth 1 -type f ! -name lock -delete
    check "without lists, no source counts as read" says 'not any(x["read_at"] for x in s["sources"])'
    rm -rf "$lists"
    mv "$work/lists" "$lists"

    echo "== Beside apt's own daily work"
    flock /var/lib/apt/daily_lock sleep 20 &
    sleep 1
    start=$SECONDS
    check "a look during the daily work ends well" look
    check "after it waited" test $((SECONDS - start)) -ge 15
    check "and it was read" says 'not source("ubuntu")["problem"]'
    look &
    held=no
    for ((start = 0; start < 100; start++)); do
        if ! flock -n /var/lib/apt/daily_lock true; then
            held=yes
            break
        fi
        sleep 0.1
    done
    wait
    same "the daily work waits for a look too" "$held" yes
    check "unattended-upgrades still runs" unattended-upgrade --dry-run

    echo "== OpenSSL is replaced under running sites"
    make_sites
    check "the PHP site answers" wait_for 30 serves
    check "the Rust site runs" wait_for 10 systemctl is-active blog-web.service
    printf '[Service]\nExecStart=/usr/bin/python3 -c "import signal, ssl; signal.pause()"\n' >"$units/updatestest.service"
    systemctl daemon-reload
    systemctl start updatestest.service
    sleep 1
    check "nothing of this uses old files" says 'not old("php_site") and not old("site")'
    package=$(dpkg-query -S "$(grep -oE '/usr/lib/[^ ]*/libssl\.so[^ ]*' "/proc/$(main_pid blog-web.service)/maps" | head -1)" | cut -d: -f1)
    [[ -n $package ]] || { echo "The Rust site does not use OpenSSL, so the next checks prove nothing." >&2; exit 1; }
    before="$(since blog-web.service) $(since updatestest.service)"
    load
    sleep 2
    # The agent waits for this lock before the reload, so both long requests are open when it comes.
    exec 9>>/run/sokmo-php.lock
    flock 9
    check "$package is installed again" apt-get install -yq --reinstall "$package"
    check "the Rust site still uses the old one" old_ssl blog-web.service
    check "the PHP site too, until the reload" old_ssl acme-web.service
    long 8 9>&- &
    long 20 9>&- &
    check "PHP has both long requests" wait_for 5 test -e /home/acme/began.8 -a -e /home/acme/began.20
    exec 9>&-
    check "the PHP site gets the new one by itself" wait_for 60 fails old_ssl acme-web.service
    sleep 3
    load_ends
    same "no request of $requests was lost" "$lost" 0
    check "and there were enough to notice one" test "$requests" -gt 40
    same "a request of 8 seconds finished" "$(<"$work/long.8")" fine
    # PHP ends it after 10 seconds, until a second PHP runs beside the old one (#173).
    same "one of 20 seconds was cut off" "$(cut -d' ' -f1 "$work/long.20.end")" 502
    took=$(cut -d' ' -f2 "$work/long.20.end" | cut -d. -f1)
    check "after the 10 seconds that it had ($took s)" test "$took" -ge 10 -a "$took" -lt 18
    check "the agent does not name the PHP site any more" wait_for 30 says 'not old("php_site")'
    same "it names the Rust site" "$(ask 'old("site")[0]["site"]')" 2
    check "and the service" says 'any(x["unit"] == "updatestest.service" for x in old("service"))'
    same "both were left alone" "$(since blog-web.service) $(since updatestest.service)" "$before"
    status | keep status-old-files.json
    status | sed 's/^/       /'

    echo "== updates restart"
    before=$(since blog-web.service)
    start=$(systemctl list-units --no-legend --plain 'postgresql@*.service' | awk '{print $1}' | head -1)
    held=$([[ -z $start ]] || since "$start")
    answer=$("$agent" updates restart) || true
    keep restart.json <<<"$answer"
    check "it answers with the new state" grep -q '"old_files"' <<<"$answer"
    check "the service uses the new files" fails old_ssl updatestest.service
    check "no service is left on old files" wait_for 30 says 'not old("service")'
    same "the Rust site was not restarted" "$(since blog-web.service)" "$before"
    check "and is still named" says 'old("site")'
    if [[ -n $start ]]; then
        same "PostgreSQL was not restarted" "$(since "$start")" "$held"
        if says 'old("postgresql")'; then
            check "a person can restart it" "$agent" postgres restart
            check "then it uses the new files" says 'not old("postgresql")'
        else
            skip "a restart of PostgreSQL on old files: it does not use OpenSSL here"
        fi
    else
        skip "PostgreSQL is left alone: it does not run here"
    fi
    check "a restart of the Rust site renews it" "$agent" unit 2 restart web
    check "and it is not named any more" says 'not old("site")'

    echo "== An agent that fails"
    mount --bind /bin/false "$agent"
    check "apt works" apt-get install -yq --reinstall "php$php-mbstring"
    umount "$agent"

    echo
    echo "$failures failed, $skipped skipped. Apt's real output is in $output."
    ((failures == 0))
}

case ${1:-} in
all) all "${2:-}" ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
