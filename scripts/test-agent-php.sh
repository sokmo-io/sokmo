#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot: that the agent installs, updates and removes
# PHP versions beside each other, survives a cut-off install and leaves apt usable. It kills dpkg
# in the middle of its work, so run it only on a server you can throw away. Needs root, Ubuntu
# 24.04 or 26.04 without PHP and without sites, and the sokmo-agent to test at
# /usr/sbin/sokmo-agent.
#
#   test-agent-php.sh all                 every check, about 15 minutes
#   test-agent-php.sh request <version>   print a new install request, to start one over SSH
#   test-agent-php.sh clean               remove what the checks made; PHP itself stays
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
key=/usr/share/keyrings/sokmo-php.asc
source=/etc/apt/sources.list.d/sokmo-php.sources
files=("$key" "$source" /etc/apt/preferences.d/sokmo-php /etc/apt/apt.conf.d/54sokmo-php)
work=/var/tmp/sokmo-phptest
failures=0
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
    echo "This server has sites. Use one you can throw away." >&2
    exit 1
fi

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

new_id() {
    local time random
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    echo "${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
}
request() { # <id> <install|remove> <version>
    printf '{"id":"%s","work":{"kind":"%s_php","version":"%s"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}\n' \
        "$1" "$2" "$3"
}
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
unit() { echo "sokmo-job-$1.service"; }
main_pid() { systemctl show -p MainPID --value "$1"; }
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
is() { [[ $1 == "$2" ]]; }
fails() { ! "$@"; }
installed() { [[ $(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null) == installed ]]; }
usable() { [[ -z $(dpkg --audit) ]] && apt-get check; }
no_files() {
    local file
    for file in "${files[@]}"; do [[ ! -e $file ]] || return 1; done
}
snapshot() {
    stat -c '%n %i %Y %s' "${files[@]}" /var/log/dpkg.log
    dpkg-query -W
}

ended() { # <id> <seconds>: waits, then prints the last answer
    local answer='' end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        answer=$("$agent" job status "$1")
        [[ $(field state <<<"$answer") == running ]] || break
        sleep 1
    done
    echo "$answer"
}
begin() { # <install|remove> <version>: sets $id
    id=$(new_id)
    request "$id" "$1" "$2" | "$agent" job start >/dev/null
}
job() { # <install|remove> <version>: runs it and prints the last answer
    local id
    begin "$@"
    ended "$id" 900
}
dpkg_works() { # <seconds>: waits until dpkg unpacks something
    local end=$((SECONDS + $1))
    while ((SECONDS < end)); do
        if pgrep -f 'dpkg.*--unpack' >/dev/null; then return 0; fi
        sleep 0.05
    done
    return 1
}
hold() { # <file> <seconds>: takes the lock as apt does
    python3 -c 'import fcntl, sys, time
file = open(sys.argv[1], "w")
fcntl.lockf(file, fcntl.LOCK_EX)
time.sleep(int(sys.argv[2]))' "$1" "$2" </dev/null >/dev/null 2>&1 &
}

old_php() { # the processes that still use replaced files
    grep -lsE '(/usr/s?bin/php|/usr/lib/php/).* \(deleted\)$' /proc/[0-9]*/maps || true
}
refreshed() { # waits for the hook, which works after apt is done
    local end=$((SECONDS + 60))
    while ((SECONDS < end)); do
        if [[ -z $(old_php) ]]; then return 0; fi
        sleep 1
    done
    return 1
}
fake_site() { # <name> <version>
    cat >"$work/$1.conf" <<EOF
[global]
daemonize = no
[$1]
user = www-data
group = www-data
listen = $work/$1.sock
pm = static
pm.max_children = 2
EOF
    cat >"$units/$1-web.service" <<EOF
[Service]
Type=notify
ExecStart=/usr/sbin/php-fpm$2 --nodaemonize --fpm-config $work/$1.conf
ExecReload=/bin/kill -USR2 \$MAINPID
Slice=sokmo-sites.slice
EOF
    cat >"$units/$1-worker@.service" <<EOF
[Service]
ExecStart=/usr/bin/php$2 -r "while (true) sleep(1);"
Slice=sokmo-sites.slice
EOF
    systemctl daemon-reload
    systemctl start "$1-web.service" "$1-worker@1.service"
}
drop_site() { # <name>
    systemctl stop "$1-web.service" "$1-worker@1.service" 2>/dev/null || true
    rm -f "$units/$1-web.service" "$units/$1-worker@.service"
    systemctl daemon-reload
}
clean() {
    local program
    for program in /usr/bin/gpg "$agent" /usr/bin/systemd-run; do
        if mountpoint -q "$program"; then umount "$program"; fi
    done
    rm -f /etc/apt/sources.list.d/phptest.list
    drop_site phptest
    drop_site phpold
    if installed phptest-needs; then dpkg --purge phptest-needs >/dev/null; fi
    rm -rf "$work"
}

runs() { # <version>
    local modules name
    has "$("php$1" -v)" "PHP $1." || return 1
    has "$("php-fpm$1" -v)" "PHP $1." || return 1
    modules=$("php$1" -m)
    for name in bcmath curl gd intl mbstring pdo_mysql pdo_pgsql pdo_sqlite redis xml zip 'Zend OPcache'; do
        grep -qx "$name" <<<"$modules" || return 1
    done
    # GD also needs a library from Ubuntu.
    "php$1" -r 'exit(imagepng(imagecreatetruecolor(2, 2), "/dev/null") ? 0 : 1);'
}
own_fpm_off() { # <version>
    is "$(systemctl is-enabled "php$1-fpm" 2>/dev/null || true)" masked || return 1
    fails systemctl is-active --quiet "php$1-fpm" || return 1
    is "$(journalctl -u "php$1-fpm" -o cat --no-pager | grep -c '^Started' || true)" 0
}

all() {
    local id other answer before pid worker old codename
    codename=$(sed -n 's/^VERSION_CODENAME=//p' /etc/os-release)
    if compgen -G '/usr/bin/php8.*' >/dev/null; then
        echo "This server already has PHP. Use a new one." >&2
        exit 1
    fi
    if command -v cloud-init >/dev/null; then cloud-init status --wait >/dev/null 2>&1 || true; fi
    # The agent reads its input to the end, which never comes from a terminal.
    exec </dev/null
    trap clean EXIT
    mkdir -p "$work"

    echo "== A wrong key"
    cat >"$work/gpg" <<'EOF'
#!/bin/sh
cat >/dev/null
echo 'pub:-:3072:1:B188E2B695BD4743:1:2::-:::scESC::::::23::0:'
echo 'fpr:::::::::0000000000000000000000000000000000000000:'
EOF
    chmod 755 "$work/gpg"
    mount --bind "$work/gpg" /usr/bin/gpg
    answer=$(job install 8.4)
    umount /usr/bin/gpg
    check "it is refused" is "$(field problem <<<"$answer")" wrong_key
    check "nothing is written" no_files
    check "nothing is masked" test ! -L "$units/php8.4-fpm.service"

    echo "== Another source for PHP that clashes"
    printf 'deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] https://packages.sury.org/php/ %s main\n' \
        "$codename" >/etc/apt/sources.list.d/phptest.list
    answer=$(job install 8.4)
    rm -f /etc/apt/sources.list.d/phptest.list
    check "the install says so" is "$(field problem <<<"$answer")" package_source
    check "and takes its files away again" no_files
    check "apt works" usable

    echo "== 8.4, started by a caller that is gone"
    id=$(new_id)
    request "$id" install 8.4 |
        systemd-run --quiet --wait --pipe --collect --unit=phptest-caller "$agent" job start >/dev/null
    check "the caller is gone" fails systemctl is-active --quiet phptest-caller.service
    pid=$(main_pid "$(unit "$id")")
    check "the job goes on in its own unit" grep -q "/system.slice/$(unit "$id")" "/proc/$pid/cgroup"
    answer=$(systemctl show "$(unit "$id")")
    for other in RuntimeMaxUSec=30min MemoryMax=1073741824 LimitFSIZE=1073741824 TasksMax=512 KillMode=mixed \
        TimeoutStopUSec=10min ProtectSystem=no Nice=10; do
        check "limit $other" grep -qx "$other" <<<"$answer"
    done
    other=$(new_id)
    check "a second install is told to wait" \
        is "$(request "$other" install 8.5 | "$agent" job start | field answer)" busy
    answer=$(ended "$id" 900)
    echo "       $answer"
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "8.4 runs" runs 8.4
    check "its own FPM never started" own_fpm_off 8.4

    echo "== 8.5, while other programs hold the locks of apt"
    hold /var/lib/apt/lists/lock 20
    hold /var/lib/dpkg/lock-frontend 45
    sleep 1
    before=$SECONDS
    begin install 8.5
    sleep 10
    check "it waits" is "$("$agent" job status "$id" | field step)" installing
    answer=$(ended "$id" 900)
    echo "       $answer"
    check "and then succeeds" is "$(field state <<<"$answer")" succeeded
    check "after the locks were free" test $((SECONDS - before)) -gt 40
    check "8.5 runs" runs 8.5
    check "8.4 still runs" runs 8.4
    check "the FPM of 8.5 never started" own_fpm_off 8.5

    echo "== What came from where"
    answer=$(dpkg-query -W -f '${Package} ${Version}\n' | grep debsury | grep -vE '^(php8\.[45]-|php-common |libpcre2-)' || true)
    check "only PHP and libpcre2 are from its source" is "$answer" ""
    for other in apache2 nginx libgd3; do
        check "$other would still come from Ubuntu" \
            lacks "$(apt-cache policy "$other" | sed -n 's/.*Candidate: //p')" debsury
    done
    answer=$("$agent" php status | tr -d '\n')
    echo "       $answer"
    check "the status has both versions" grep -qE '"version":"8\.4".*"version":"8\.5"' <<<"$answer"
    check "neither is in use" lacks "$answer" '"in_use":true'

    echo "== The same install again"
    before=$(snapshot)
    answer=$(job install 8.4)
    check "it succeeds" is "$(field state <<<"$answer")" succeeded
    check "and changed nothing" is "$(snapshot)" "$before"

    echo "== A source signed by someone else"
    mkdir -m 700 "$work/gnupg"
    gpg --homedir "$work/gnupg" --batch --quiet --passphrase '' --quick-gen-key phptest rsa3072 sign never 2>/dev/null
    gpg --homedir "$work/gnupg" --batch --armor --export phptest >"$key"
    gpgconf --homedir "$work/gnupg" --kill all
    check "apt refuses it" fails apt-get -q update -o "Dir::Etc::sourcelist=$source" -o Dir::Etc::sourceparts=- \
        -o APT::Get::List-Cleanup=0 -o APT::Update::Error-Mode=any
    answer=$(job install 8.4)
    check "an install puts the right key back" is "$(field state <<<"$answer")" succeeded
    check "and apt reads the source again" apt-get -q update -o APT::Update::Error-Mode=any

    echo "== 8.3, killed while dpkg works"
    begin install 8.3
    check "dpkg started" dpkg_works 300
    systemctl kill --signal=KILL "$(unit "$id")"
    answer=$(ended "$id" 300)
    echo "       $answer"
    check "it says it was cut off" is "$(field problem <<<"$answer")" interrupted
    check "apt works" usable
    answer=$(job install 8.3)
    check "a second try succeeds" is "$(field state <<<"$answer")" succeeded
    check "8.3 runs" runs 8.3
    check "its own FPM never started" own_fpm_off 8.3

    echo "== 8.6, stopped before and while dpkg works"
    begin install 8.6
    sleep 2
    answer=$("$agent" job stop "$id")
    check "an early stop ends it" is "$(field state <<<"$answer")" stopped
    check "apt works" usable
    begin install 8.6
    check "dpkg started" dpkg_works 300
    answer=$("$agent" job stop "$id")
    echo "       $answer"
    check "a late stop lets it finish" is "$(field state <<<"$answer")" succeeded
    check "apt works" usable
    check "8.6 runs" runs 8.6

    echo "== An update under running sites"
    fake_site phptest 8.5
    fake_site phpold 8.4
    # The agent starts everything again that is younger than ten seconds.
    sleep 12
    worker=$(main_pid phptest-worker@1.service)
    old=$(main_pid phpold-worker@1.service)
    check "the reinstall works" apt-get install -yq --reinstall php8.5-cli php8.5-fpm
    check "the hook refreshed them by itself" refreshed
    check "the site still runs" systemctl is-active phptest-web.service
    check "its worker is a new process" fails is "$(main_pid phptest-worker@1.service)" "$worker"
    check "the site on 8.4 was left alone" is "$(main_pid phpold-worker@1.service)" "$old"
    worker=$(main_pid phptest-worker@1.service)
    check "one extension is reinstalled" apt-get install -yq --reinstall php8.5-mbstring
    check "that is enough for a refresh" refreshed
    check "and a new worker" fails is "$(main_pid phptest-worker@1.service)" "$worker"
    for other in "$agent" /usr/bin/systemd-run; do
        mount --bind /bin/false "$other"
        check "apt works when $other fails" apt-get install -yq --reinstall php8.5-bcmath
        umount "$other"
    done

    echo "== Automatic updates"
    # unattended-upgrade always reads the real dpkg list, so one package has to be old for real.
    mkdir -p "$work/old"
    (cd "$work/old" && apt-get download php8.5-redis >/dev/null 2>&1 && dpkg-deb -R php8.5-redis_*.deb files)
    sed -i 's/^Version: .*/Version: 1.0-1/' "$work/old/files/DEBIAN/control"
    dpkg-deb --build "$work/old/files" "$work/old/old.deb" >/dev/null
    dpkg -i "$work/old/old.deb" >/dev/null 2>&1
    check "an old extension is installed" is "$(dpkg-query -W -f '${Version}' php8.5-redis)" 1.0-1
    answer=$(unattended-upgrade --dry-run --debug 2>&1 || true)
    check "the origin is allowed" has "$answer" "origin=deb.sury.org,codename=$codename"
    # Ubuntu 26.04 has a package of the same name.
    check "and its version is taken" grep -qE "^Checking: php8\.5-redis.*origin:'deb\.sury\.org'" <<<"$answer"
    check "and the update is picked" grep -qE 'Packages that (will|may) be upgraded:.* php8\.5-redis( |$)' <<<"$answer"
    apt-get install -y --only-upgrade php8.5-redis >/dev/null 2>&1
    check "apt brings it back" fails is "$(dpkg-query -W -f '${Version}' php8.5-redis)" 1.0-1

    echo "== Removal"
    check "a version with a running site stays" is "$(job remove 8.5 | field problem)" php_in_use
    systemctl stop phpold-web.service phpold-worker@1.service
    check "one with a stopped site stays" is "$(job remove 8.4 | field problem)" php_in_use
    php8.3 -r 'sleep(600);' </dev/null >/dev/null 2>&1 &
    pid=$!
    sleep 1
    check "one with a running process stays" is "$(job remove 8.3 | field problem)" php_in_use
    kill "$pid"
    wait "$pid" 2>/dev/null || true
    mkdir -p "$work/needs/DEBIAN"
    cat >"$work/needs/DEBIAN/control" <<'EOF'
Package: phptest-needs
Version: 1
Architecture: all
Maintainer: test <test@example.com>
Depends: php8.3-cli
Description: test
EOF
    dpkg-deb --build "$work/needs" "$work/needs.deb" >/dev/null
    dpkg -i "$work/needs.deb" >/dev/null
    check "one that another package needs stays" is "$(job remove 8.3 | field problem)" other_packages
    check "nothing was removed" runs 8.3
    dpkg --purge phptest-needs >/dev/null
    answer=$(job remove 8.3)
    echo "       $answer"
    check "an unused one goes" is "$(field state <<<"$answer")" succeeded
    check "its command line is gone" test ! -e /usr/bin/php8.3
    check "its FPM is gone" test ! -e /usr/sbin/php-fpm8.3
    check "its mask is gone" test ! -L "$units/php8.3-fpm.service"
    check "removing it again is fine" is "$(job remove 8.3 | field state)" succeeded
    check "the running site did not notice" systemctl is-active phptest-web.service
    for other in 8.4 8.5 8.6; do check "$other still runs" runs "$other"; done

    echo "== Afterwards"
    answer=$(request "$(new_id)" install 8.2)
    check "an unknown version is refused" fails "$agent" job start <<<"$answer"
    check "nothing installs without a job" fails "$agent" php install 8.4
    check "the journal has none of apt's words" \
        lacks "$(journalctl -u 'sokmo-job-*' -o cat --no-pager)" Unpacking
    check "apt works" usable
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all) all ;;
request)
    [[ ${2:-} =~ ^8\.[3-6]$ ]] || { echo "Choose 8.3, 8.4, 8.5 or 8.6." >&2; exit 1; }
    request "$(new_id)" install "$2"
    ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
