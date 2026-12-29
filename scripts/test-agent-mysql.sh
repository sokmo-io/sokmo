#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot: that the agent installs MySQL or MariaDB without
# ever opening it to the internet, refuses what it must not touch, survives a cut-off install, keeps the
# settings, updates and memory in order, keeps the databases of sites apart, and makes backups that can
# be read back. It kills dpkg and the program in the middle of their work, fills the disk for a moment and
# removes the program with its data, so run it only on a server you can throw away. Needs root, Ubuntu
# 24.04 or 26.04 on x86 with at least 2 GB, without MySQL, MariaDB and sites, and the sokmo-agent to test
# at /usr/sbin/sokmo-agent.
#
#   test-agent-mysql.sh all <version>      every check, about 10 minutes; the program stays. 9.7 and 8.4
#                                          are MySQL, 12.3 and 11.8 are MariaDB
#   test-agent-mysql.sh after-reboot       run it once after a restart of the server, before the ones below
#   test-agent-mysql.sh sites              databases for sites, once the program is there: on a database
#                                          server for sites elsewhere, on another one for its own
#   test-agent-mysql.sh backups            backups and tests of them, once it is there: about 15 minutes.
#                                          Needs 12 GB of free disk, and: apt-get install age python3-cryptography
#   test-agent-mysql.sh clean              remove what the checks made, and the program with its data
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
state=/var/lib/sokmo/database.json
unfinished=/var/lib/sokmo/database-unfinished
started=/var/lib/sokmo/database-started
work=/var/tmp/sokmo-mysqltest
ports=$work/ports
elsewhere=sokmo-mysqltest
failures=0
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
    echo "This server has sites. Use one you can throw away." >&2
    exit 1
fi

if [[ $(cat /var/lib/sokmo/role.json 2>/dev/null) == '"app"' ]]; then
    echo "This server is for apps only. Sokmo installs no database there." >&2
    exit 1
fi

choose() { # <mysql|mariadb>: what differs between the two
    program=$1 service=$1.service client=$1
    if [[ $1 == mysql ]]; then
        name=MySQL other_program=mariadb other_version=12.3
        server=/usr/sbin/mysqld maker=mysqld\ --initialize dump=mysqldump package=mysql-community-server
        updated=(mysql-community-server)
        packages=('mysql-community-*' mysql-client mysql-common) ours='^mysql-' version_of='^[^ ]* (8\.4|9\.7)\.'
        listen=/etc/mysql/conf.d/sokmo-listen.cnf settings=/etc/mysql/mysql.conf.d/sokmo.cnf
        place=repo.mysql.com processor=arm64 fingerprint_end=B7B3B788A8D3785C
        # Where the server may write a file, and somebody else may not.
        outfile=/var/lib/mysql-files
        # Over TCP without a certificate to check, with one, and without TLS.
        plain=(--get-server-public-key) checked=(--ssl-mode=VERIFY_IDENTITY) bare=(--ssl-mode=DISABLED)
        all_databases='information_schema performance_schema shop_1 '
        recursion=cte_max_recursion_depth tablespaces=innodb_tablespaces
        # The accounts with everything about them, and whether one is locked.
        users="mysql.user" about="account_locked, plugin, IFNULL(authentication_string, '')" locked="account_locked = 'Y'"
        first_accounts="mysql.infoschema@localhost caching_sha2_password, mysql.session@localhost caching_sha2_password, mysql.sys@localhost caching_sha2_password, root@localhost auth_socket"
    else
        name=MariaDB other_program=mysql other_version=9.7
        server=/usr/sbin/mariadbd maker=mariadb-install-db dump=mariadb-dump package=mariadb-server
        # Each of them refuses an older one of the others.
        updated=(mariadb-common mariadb-client-core mariadb-client mariadb-server-core mariadb-server)
        packages=('mariadb-*' libmariadb3 galera-4 mysql-common) ours='^(mariadb-|libmariadb3 |galera-4 |mysql-common )' version_of='maria~ubu|^galera-4 '
        listen=/etc/mysql/mariadb.conf.d/90-sokmo-listen.cnf settings=/etc/mysql/mariadb.conf.d/90-sokmo.cnf
        place=deb.mariadb.org processor=riscv64 fingerprint_end=F1656F24C74CD1D8
        outfile=/var/lib/mysql
        plain=(--skip-ssl-verify-server-cert) checked=(--ssl-verify-server-cert) bare=(--skip-ssl)
        all_databases='information_schema shop_1 '
        recursion=max_recursive_iterations tablespaces=innodb_sys_tablespaces
        users="mysql.global_priv" about=priv locked="JSON_VALUE(priv, '$.account_locked')"
        first_accounts="mariadb.sys@localhost mysql_native_password, root@localhost unix_socket"
    fi
    # `login` also runs in a shell of its own.
    export client
    export plain_options="${plain[*]}"
    key=/usr/share/keyrings/sokmo-$1.asc
    source=/etc/apt/sources.list.d/sokmo-$1.sources
    drop_in=/etc/systemd/system/$service.d/50-sokmo.conf
    files=("$key" "$source" "/etc/apt/preferences.d/sokmo-$1" "/etc/apt/apt.conf.d/54sokmo-$1" "$drop_in"
        "$listen" "$settings" "$state" "$unfinished" "$started")
}
choose_the_one_here() {
    if [[ -e $state ]]; then
        choose "$(field kind <"$state")"
    elif [[ -e /usr/sbin/mariadbd || -e /usr/share/keyrings/sokmo-mariadb.asc ]]; then
        choose mariadb
    else
        choose mysql
    fi
}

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
request() { # <id> <version> [program]
    printf '{"id":"%s","work":{"kind":"install_database","program":"%s","version":"%s"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}\n' \
        "$1" "${3:-$program}" "$2"
}
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
unit() { echo "sokmo-job-$1.service"; }
main_pid() { systemctl show -p MainPID --value "$service"; }
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
is() { [[ $1 == "$2" ]]; }
fails() { ! "$@"; }
usable() { [[ -z $(dpkg --audit) ]] && apt-get check; }
runs() { systemctl is-active --quiet "$service"; }
sql() { timeout 20 "$client" --no-defaults --protocol=socket --user=root --batch --skip-column-names -e "$1"; }
as_nobody() { runuser -u nobody -- timeout 10 "$client" --no-defaults --user=root "$@" -e 'SELECT 1'; }
no_files() {
    local file
    for file in "${files[@]}"; do [[ ! -e $file ]] || return 1; done
}

ended() { # <id> <seconds>: waits, then prints the last answer
    local answer='' end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        answer=$("$agent" job status "$1" | tr -d '\n')
        [[ $(field state <<<"$answer") == running ]] || break
        sleep 1
    done
    echo "$answer"
}
begin() { # <version>: sets $id
    id=$(new_id)
    request "$id" "$1" | "$agent" job start >/dev/null
}
job() { # <version>: runs it and prints the last answer
    local id
    begin "$1"
    ended "$id" 900
}
seen() { # <seconds> <pattern>: waits for a process
    local end=$((SECONDS + $1))
    while ((SECONDS < end)); do
        if pgrep -f "$2" >/dev/null; then return 0; fi
        sleep 0.02
    done
    return 1
}

watch_ports() { # until the file is gone: every address on one of the two ports
    : >"$ports"
    while [[ -e $ports ]]; do
        ss -Hltn 'sport = :3306 or sport = :33060' | awk '{print $4}' >>"$ports.seen"
        echo >>"$ports.times"
        sleep 0.05
    done
}
instead() { # <file> <text>: covers a file until `real`
    printf '%s' "$2" >"$work/cover${1//\//-}"
    chmod 755 "$work/cover${1//\//-}"
    mount --bind "$work/cover${1//\//-}" "$1"
}
real() { umount "$1"; }
memory() { # <MiB>: what the agent believes the server has
    if mountpoint -q /proc/meminfo; then umount /proc/meminfo; fi
    instead /proc/meminfo "$(sed "s/^MemTotal:.*/MemTotal: $(($1 * 1024)) kB/" /proc/meminfo)"$'\n'
}
kill_mysql() { systemctl kill --signal=KILL "$service" 2>/dev/null || true; } # fails like `cut_off`
cut_off() { # <id>: systemd also fails when a process of the job ends at the same moment
    systemctl kill --signal=KILL "$(unit "$1")" 2>/dev/null || true
}
take_away() { # MySQL, its data and what Sokmo wrote for it
    local end=$((SECONDS + 300))
    # A job that was cut off repairs the packages first.
    while [[ -n $(systemctl list-units --no-legend --state=active,activating,deactivating 'sokmo-job-*') ]] &&
        ((SECONDS < end)); do sleep 1; done
    systemctl stop "$service" 2>/dev/null || true
    apt-get purge -y "${packages[@]}" >/dev/null 2>&1 || true
    if [[ -e $server ]]; then
        echo "$name is still there. Look at: apt-get purge ${packages[*]}" >&2
        exit 1
    fi
    rm -rf /var/lib/mysql /var/lib/mysql-files /var/lib/mysql-keyring
    # The package of MariaDB makes the last one, and leaves it.
    rm -f "${files[@]}" /etc/systemd/system/mariadb.service.d/migrated-from-my.cnf-settings.conf
    systemctl daemon-reload
    # A purge leaves it, and an old one would look like a new one.
    rm -f /var/log/mysql/error.log
}
uncover() {
    local program
    for program in /usr/bin/gpg /usr/bin/dpkg /usr/bin/df /proc/meminfo; do
        if mountpoint -q "$program"; then umount "$program"; fi
    done
}
clean() {
    rm -f "$ports" /etc/apt/sources.list.d/mysqltest.list
    ip netns delete "$elsewhere" 2>/dev/null || true
    if [[ -n ${stopped:-} ]]; then kill -CONT "$stopped" 2>/dev/null || true; fi
    uncover
    sleep 0.2
    rm -rf "$work"
}

refused() { # <what> <problem>
    check "$1: $2" is "$(job "$version" | field problem)" "$2"
    check "and nothing is written" no_files
}

set_up() { # what a finished MySQL is like
    local value answer
    check "it runs" runs
    check "nothing waits for the end of the installation" test ! -e "$unfinished" -a ! -e "$started"
    check "it is $version" has "$(sql 'SELECT VERSION()')" "$version."
    check "its accounts" is "$(sql "SELECT GROUP_CONCAT(user, '@', host, ' ', plugin ORDER BY user SEPARATOR ', ') FROM mysql.user")" \
        "$first_accounts"
    check "another login is not root over the socket" fails as_nobody --protocol=socket
    check "nor over TCP" fails as_nobody --host=127.0.0.1
    check "no test database" is "$(sql "SHOW DATABASES LIKE 'test'")" ""
    check "MD5() and SHA1() work" sql "SELECT MD5('a'), SHA1('a')"
    value=$(sql 'SELECT @@sql_mode, @@character_set_server, @@time_zone')
    check "strict mode" has "$value" STRICT_TRANS_TABLES
    check "utf8mb4 and the server's time zone" has "$value" $'\tutf8mb4\tSYSTEM'
    check "it listens on 127.0.0.1:3306 only" \
        is "$(ss -Hltn 'sport = :3306 or sport = :33060' | awk '{print $4}')" 127.0.0.1:3306
    check "it has one socket" is "$(find /run/mysqld -type s | sort | tr '\n' ' ')" "/run/mysqld/mysqld.sock "
    check "the kernel ends other programs first" is "$(</proc/"$(main_pid)"/oom_score_adj)" -900
    check "it starts with the server" systemctl is-enabled "$service"
    answer=$("$agent" log "$program" 50 json)
    check "its log is in the journal" has "$answer" 'ready for connections'
    check "and not in a file" test ! -s /var/log/mysql/error.log
    check "apt works" usable
}

all() {
    local version=$1 other=8.4 id answer before pid codename new old control small stopped='' began=$EPOCHSECONDS
    case $version in
    8.4) other=9.7 ;;
    12.3) other=11.8 ;;
    11.8) other=12.3 ;;
    esac
    codename=$(sed -n 's/^VERSION_CODENAME=//p' /etc/os-release)
    if [[ -e /usr/sbin/mysqld || -e /usr/sbin/mariadbd || -e $state ]]; then
        echo "This server already has $name. Use a new one, or: $0 clean" >&2
        exit 1
    fi
    if command -v cloud-init >/dev/null; then cloud-init status --wait >/dev/null 2>&1 || true; fi
    # The agent reads its input to the end, which never comes from a terminal.
    exec </dev/null
    trap clean EXIT
    rm -rf "$work"
    mkdir -p "$work"

    echo "== What is refused"
    check "a version of the other program" fails "$agent" job start < <(request "$(new_id)" "$other_version")
    check "a version that Sokmo does not know" fails "$agent" job start < <(request "$(new_id)" 8.0)
    install -d /var/lib/mysql/shop
    refused "data of another $name" foreign_database
    check "the data is still there" test -d /var/lib/mysql/shop
    rm -r /var/lib/mysql
    python3 -c 'import socket, time
taken = socket.create_server(("127.0.0.1", 3306))
time.sleep(600)' &
    pid=$!
    sleep 1
    refused "something else on port 3306" foreign_database
    kill "$pid"
    wait "$pid" 2>/dev/null || true
    echo "{\"kind\":\"$other_program\",\"version\":\"$other_version\"}" >"$state"
    chmod 600 "$state"
    check "the other program" is "$(job "$version" | field problem)" other_database_program
    echo "{\"kind\":\"$program\",\"version\":\"$other\"}" >"$state"
    check "the other version" is "$(job "$version" | field problem)" other_database_version
    rm "$state"
    instead /usr/bin/dpkg $'#!/bin/sh\necho '"$processor"$'\n'
    refused "another processor" no_packages_for_processor
    real /usr/bin/dpkg
    memory 700
    refused "too little memory" server_too_small
    real /proc/meminfo
    instead /usr/bin/df $'#!/bin/sh\necho Avail\necho 1000000000\n'
    refused "too little disk" disk_space
    real /usr/bin/df
    instead /usr/bin/gpg $'#!/bin/sh\ncat >/dev/null\necho pub:-:4096:1:'"$fingerprint_end"$':1:2::-:\necho fpr:::::::::0000000000000000000000000000000000000000:\n'
    refused "a wrong key" wrong_key
    real /usr/bin/gpg
    answer="https://repo.mysql.com/apt/ubuntu/ $codename mysql-tools"
    [[ $program == mysql ]] || answer="https://deb.mariadb.org/$version/ubuntu/ $codename main"
    echo "deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] $answer" >/etc/apt/sources.list.d/mysqltest.list
    refused "another source that clashes" package_source
    rm /etc/apt/sources.list.d/mysqltest.list
    check "apt works" usable

    echo "== A new installation, with a look at the ports 20 times a second"
    rm -f "$ports".*
    watch_ports &
    before=$SECONDS
    answer=$(job "$version")
    echo "       $answer" | cut -c1-600
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    echo "       $((SECONDS - before)) s"
    set_up
    rm "$ports"
    wait %% 2>/dev/null || true
    echo "       $(wc -l <"$ports.times") looks: $(sort "$ports.seen" | uniq -c | tr '\n' ' ')"
    check "never another address, and never port 33060" is "$(sort -u "$ports.seen")" 127.0.0.1:3306
    answer=$(dpkg-query -W -f '${Package} ${Version}\n' | grep -E 'ubu(ntu)?(24|26)\.?04$' | grep -E "$version_of" | grep -vE "$ours" || true)
    check "only packages of $name are from its source" is "$answer" ""
    check "the source has no other version" has "$(apt-cache policy "$package" | sed -n 's/.*Candidate: //p')" "$version."

    echo "== The same installation again"
    sql "CREATE DATABASE shop; CREATE TABLE shop.orders (id INT PRIMARY KEY, name VARCHAR(20)); INSERT INTO shop.orders VALUES (1, 'Zoë 🎁')"
    before=$(stat -c '%n %i %Y %s' "${files[@]}" /var/log/dpkg.log 2>/dev/null || true)
    pid=$(main_pid)
    check "it succeeds" is "$(job "$version" | field state)" succeeded
    check "and changed nothing" is "$(stat -c '%n %i %Y %s' "${files[@]}" /var/log/dpkg.log 2>/dev/null || true)" "$before"
    check "$name ran on" is "$(main_pid)" "$pid"
    check "the other version is refused" is "$(job "$other" | field problem)" other_database_version

    echo "== What the agent says about it"
    answer=$("$agent" database status | tr -d '\n')
    echo "       $answer"
    check "$name runs" grep -qE "\"kind\":\"$program\",\"version\":\"$version\.[0-9]+\",\"running\":true,\"memory_bytes\":[0-9]+" <<<"$answer"
    if command -v pg_lsclusters >/dev/null; then
        check "PostgreSQL runs" grep -qE '"kind":"postgresql","version":"[0-9.]+","running":true,"memory_bytes":[0-9]+' <<<"$answer"
    fi
    check "it finds a database by its name" is "$(printf '{"kind":"%s","name":"shop"}' "$program" | "$agent" database exists)" true
    check "and says when there is none" is "$(printf '{"kind":"%s","name":"shop_gone"}' "$program" | "$agent" database exists)" false
    stopped=$(main_pid)
    kill -STOP "$stopped"
    before=$SECONDS
    answer=$("$agent" database status | tr -d '\n')
    kill -CONT "$stopped"
    stopped=''
    check "a $name that hangs is shown without numbers" grep -qE '"kind":"'"$program"'".*"connections":null' <<<"$answer"
    check "after $((SECONDS - before)) s" test $((SECONDS - before)) -lt 25
    systemctl stop "$service"
    answer=$("$agent" database status | tr -d '\n')
    check "one that is down is shown as down" grep -qE '"kind":"'"$program"'",[^}]*"running":false' <<<"$answer"
    systemctl start "$service"

    echo "== A new agent"
    pid=$(main_pid)
    "$agent" configure >/dev/null
    check "$name has no error in its settings" lacks "$("$agent" tuning status)" "$name"
    check "nothing restarts" is "$(main_pid)" "$pid"
    printf '[mysqld]\nbind_address = 0.0.0.0\n' >"$listen"
    echo '# by hand' >>"$settings"
    "$agent" configure >/dev/null
    check "files changed by hand are put back" fails grep -qE '0\.0\.0\.0|by hand' "$listen" "$settings"
    printf '[mysqld]\nbind_address = 203.0.113.9\n' >"$listen"
    timeout 20 systemctl restart "$service" 2>/dev/null || true
    if [[ $program == mysql ]]; then
        check "$name does not start with a wrong address" fails runs
        "$agent" configure >/dev/null
    else
        # It takes an address that the server does not have, and nobody reaches it there.
        check "$name starts with a wrong address" runs
        "$agent" configure >/dev/null
        check "a new agent repairs the address, and a person restarts it" "$agent" database restart "$program"
    fi
    check "it runs with the right address" is "$(ss -Hltn 'sport = :3306' | awk '{print $4}')" 127.0.0.1:3306
    pid=$(main_pid)
    memory 1963
    "$agent" configure >/dev/null
    # A server without sites has more to give.
    small=$'128\t100'
    [[ $(</var/lib/sokmo/role.json) == '"database"' ]] && small=$'512\t150'
    check "a smaller server gets a smaller cache at once" is "$(sql 'SELECT @@innodb_buffer_pool_size DIV 1048576, @@max_connections')" "$small"
    check "still without a restart" is "$(main_pid)" "$pid"
    # MariaDB takes its cache for temporary tables only at a start, and a smaller server can have a smaller one.
    if [[ $program == mariadb ]] && ! grep -qx "aria_pagecache_buffer_size = $(sql 'SELECT @@aria_pagecache_buffer_size')" "$settings"; then
        check "the cache for temporary tables waits for one" has "$("$agent" version)" database_restart_pending=true
        check "a person can do it" "$agent" database restart "$program"
        pid=$(main_pid)
    fi
    check "no restart waits" has "$("$agent" version)" database_restart_pending=false
    check "a restart is refused then" fails "$agent" database restart "$program"
    memory 7937
    "$agent" configure >/dev/null
    check "what needs a restart only says so" has "$("$agent" version)" database_restart_pending=true
    check "because an app has data here" is "$(main_pid)" "$pid"
    check "a person can restart it" "$agent" database restart "$program"
    check "then nothing waits" has "$("$agent" version)" database_restart_pending=false
    check "the data is there" is "$(sql 'SELECT name FROM shop.orders')" 'Zoë 🎁'
    real /proc/meminfo
    "$agent" configure >/dev/null
    "$agent" database restart "$program" >/dev/null 2>&1 || true

    echo "== A small update"
    # unattended-upgrade always reads the real dpkg list, so the packages have to be old for real.
    mkdir -p "$work/old"
    for old in "${updated[@]}"; do
        (cd "$work/old" && apt-get download "$old" >/dev/null 2>&1 && dpkg-deb -R "$old"_*.deb "files-$old")
        control=$work/old/files-$old/DEBIAN/control
        # Just older: the program's own package does not work with one that is much older.
        new=$(sed -n 's/^Version: //p' "$control")
        answer=$(<"$control")
        if ((${#updated[@]} == 1)); then
            answer=${answer/"Version: $new"/"Version: $new~old"}
        else
            answer=${answer//"$new"/"$new~old"}
        fi
        echo "$answer" >"$control"
        dpkg-deb --build "$work/old/files-$old" "$work/old/old-$old.deb" >/dev/null
    done
    dpkg -i "$work/old"/old-*.deb >/dev/null 2>&1 || true
    check "an old package is installed" is "$(dpkg-query -W -f '${Version} ${db:Status-Status}' "$package")" "$new~old installed"
    systemctl start sokmo-updates.service || true
    answer=$("$agent" updates status | tr -d '\n')
    check "the agent sees the source" grep -qE '"kind":"'"$program"'","name":"'"$place"'","read_at":[0-9]+,"problem":null' <<<"$answer"
    check "and the update" grep -qE "\"kind\":\"$program\",\"program\":\"$version\",\"release\":\"$version\.[0-9.]+\",\"packages\":${#updated[@]}" <<<"$answer"
    answer=$(unattended-upgrade --dry-run --debug 2>&1 || true)
    check "the origin is allowed" has "$answer" "origin=$name,codename=$codename"
    check "and the update is picked" grep -qE "Packages that (will|may) be upgraded:.* $package( |\$)" <<<"$answer"
    pid=$(main_pid)
    check "unattended-upgrade installs it" unattended-upgrade
    check "it is the new one" is "$(dpkg-query -W -f '${Version}' "$package")" "$new"
    check "$name started again with it" fails is "$(main_pid)" "$pid"
    check "it runs with Sokmo's settings" has "$("$agent" version)" database_restart_pending=false
    check "the data is there" is "$(sql 'SELECT name FROM shop.orders')" 'Zoë 🎁'
    sql 'DROP DATABASE shop'
    set_up

    echo "== Killed while dpkg unpacks"
    take_away
    begin "$version"
    check "dpkg started" seen 300 'dpkg.*--unpack'
    cut_off "$id"
    answer=$(ended "$id" 300)
    check "it says it was cut off" is "$(field problem <<<"$answer")" interrupted
    check "$name does not run" fails runs
    check "apt works" usable
    systemctl start "$service" 2>/dev/null || true
    check "and nobody can start it" fails runs
    check "a second try succeeds" is "$(job "$version" | field state)" succeeded
    set_up

    echo "== Killed while $name makes its first data, with a root that has no password yet"
    take_away
    rm -f "$ports".*
    watch_ports &
    begin "$version"
    check "it begins" seen 300 "$maker"
    sleep 1
    cut_off "$id"
    # Not even the end of the job may do its repair now, as when the power goes.
    pkill -KILL -f 'sokmo-agent job finish' || true
    pkill -KILL -x "${server##*/}" || true
    ended "$id" 300 >/dev/null
    dpkg --force-confdef --force-confold --configure -a >/dev/null 2>&1 || true
    systemctl start "$service" 2>/dev/null || true
    check "$name does not run" fails runs
    check "nobody can be its root" fails as_nobody --protocol=socket
    check "the status calls it unfinished" has "$("$agent" database status | tr -d '\n')" \
        "\"kind\":\"$program\",\"version\":\"$version\",\"unfinished\":true"
    # Also a folder with a dot, and a name that is no UTF-8.
    echo 'my only copy' >/var/lib/mysql/shop.sql
    install -d /var/lib/mysql/old.data
    touch /var/lib/mysql/$'caf\xe9.sql'
    before=$(find /var/lib/mysql -mindepth 1 | sort)
    answer=$(job "$version")
    check "a second try stops at a file of somebody" is "$(field problem <<<"$answer")" foreign_database
    check "and names the first one" has "$(field in_the_way <<<"$answer")" /var/lib/mysql/caf
    check "nothing in the folder is gone" is "$(find /var/lib/mysql -mindepth 1 | sort)" "$before"
    check "its text is there" is "$(</var/lib/mysql/shop.sql)" 'my only copy'
    check "$name does not run" fails runs
    rm /var/lib/mysql/shop.sql /var/lib/mysql/$'caf\xe9.sql'
    rmdir /var/lib/mysql/old.data
    # In a folder of MySQL itself too.
    install -d /var/lib/mysql/mysql
    echo 'my only copy' >/var/lib/mysql/mysql/shop.sql
    before=$(find /var/lib/mysql -mindepth 1 | sort)
    answer=$(job "$version")
    check "it stops at a file in a folder of $name" is "$(field in_the_way <<<"$answer")" /var/lib/mysql/mysql/shop.sql
    check "nothing is gone there either" is "$(find /var/lib/mysql -mindepth 1 | sort)" "$before"
    rm /var/lib/mysql/mysql/shop.sql
    echo 'my only copy' >/var/lib/mysql/mysql/general_log_backup.CSV
    answer=$(job "$version")
    check "it stops at a name that is only like one of $name" is "$(field in_the_way <<<"$answer")" \
        /var/lib/mysql/mysql/general_log_backup.CSV
    check "and its text is there" is "$(</var/lib/mysql/mysql/general_log_backup.CSV)" 'my only copy'
    rm /var/lib/mysql/mysql/general_log_backup.CSV
    # A folder that is a link to another place.
    saved=$(mktemp -d)
    echo 'my only copy' >"$saved/sys_config.ibd"
    if [[ -e /var/lib/mysql/sys ]]; then mv /var/lib/mysql/sys "$saved.own"; fi
    ln -s "$saved" /var/lib/mysql/sys
    answer=$(job "$version")
    check "it stops at a link" is "$(field in_the_way <<<"$answer")" /var/lib/mysql/sys
    check "and what is behind it is there" is "$(<"$saved/sys_config.ibd")" 'my only copy'
    rm /var/lib/mysql/sys
    if [[ -e $saved.own ]]; then mv "$saved.own" /var/lib/mysql/sys; fi
    check "without them the next try succeeds" is "$(job "$version" | field state)" succeeded
    set_up

    echo "== Stopped while dpkg works"
    take_away
    begin "$version"
    check "dpkg started" seen 300 'dpkg.*--unpack'
    before=$SECONDS
    answer=$("$agent" job stop "$id")
    echo "       $answer" | cut -c1-300
    check "the stop does not wait for itself: $((SECONDS - before)) s" test $((SECONDS - before)) -lt 90
    check "it finished, or says that it was stopped" grep -qE '^(succeeded|stopped)$' <<<"$(field state <<<"$answer")"
    check "apt works" usable
    check "a second try succeeds" is "$(job "$version" | field state)" succeeded
    set_up
    rm "$ports"
    wait %% 2>/dev/null || true
    check "never another address, and never port 33060" is "$(sort -u "$ports.seen")" 127.0.0.1:3306

    sql "CREATE DATABASE shop; CREATE TABLE shop.orders (id INT PRIMARY KEY); INSERT INTO shop.orders VALUES (7)"
    check "the journal has none of apt's words" lacks "$(journalctl --since "@$began" -u 'sokmo-job-*' -o cat --no-pager)" Unpacking
    result
    echo "Now restart the server, then: $0 after-reboot"
}

after_reboot() {
    local version
    version=$(field version <"$state")
    # It can still be on its way.
    timeout 60 systemctl start "$service" || true
    set_up
    check "the data is there" is "$(sql 'SELECT id FROM shop.orders')" 7
    check "nothing waits for a restart" has "$("$agent" version)" database_restart_pending=false
    sql 'DROP DATABASE IF EXISTS shop'
    result
}

owner() { echo "0193f2a1-${1//_/-}"; }
accounts() { sql "SELECT IFNULL(GROUP_CONCAT(user, '@', host, IF($locked, ' locked', '') ORDER BY user, host SEPARATOR ' '), '') FROM $users WHERE user IN ('shop_1', 'shopx1')"; }
nothing_left() {
    is "$(sql "SELECT (SELECT COUNT(*) FROM mysql.user WHERE user IN ('shop_1', 'shopx1'))
        + (SELECT COUNT(*) FROM mysql.db WHERE user IN ('shop_1', 'shopx1'))
        + (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name IN ('shop_1', 'shopx1'))")" 0
}
login() { # <address> <user> <password> <sql> [option…]
    # shellcheck disable=SC2086 # An array cannot be exported.
    MYSQL_PWD=$3 timeout 10 "$client" --no-defaults --protocol=tcp --host="$1" --user="$2" --connect-timeout=5 \
        $plain_options --batch --skip-column-names -e "$4" "${@:5}"
}
kept_apart() { # <command…>: how to sign in as <user> <password> <sql>
    check "shop_1 writes and reads" is "$("$@" shop_1 "$first" "CREATE TABLE IF NOT EXISTS shop_1.orders (name VARCHAR(20) PRIMARY KEY); REPLACE shop_1.orders VALUES ('Zoë 🎁'); SELECT name FROM shop_1.orders")" 'Zoë 🎁'
    "$@" shopx1 "$second" 'CREATE TABLE IF NOT EXISTS shopx1.secret (id INT PRIMARY KEY)' || true
    check "it sees no other database" is "$("$@" shop_1 "$first" 'SHOW DATABASES' | sort | tr '\n' ' ')" "$all_databases"
    check "nor shopx1, which its name would match" fails "$@" shop_1 "$first" 'SELECT * FROM shopx1.secret'
    check "nor the accounts" fails "$@" shop_1 "$first" 'SELECT user FROM mysql.user'
    check "and makes no account" fails "$@" shop_1 "$first" "CREATE USER 'x'@'localhost'"
    check "a wrong password is refused" fails "$@" shop_1 "$second" 'SELECT 1'
}
no_secrets() {
    check "no password in the journal" fails grep -qE "$first|$second" <(journalctl -b -o cat --no-pager)
    check "nor in a file" fails grep -rqE "$first|$second" /var/lib/sokmo /etc/mysql /var/log/mysql
}

sites() {
    local first second
    runs || { echo "Install $name first: $0 all <version>" >&2; exit 1; }
    nothing_left || { echo "$name has a shop_1 or shopx1 already." >&2; exit 1; }
    # With data of an app, the agent does not restart MySQL by itself, and these checks need that.
    [[ $(sql "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = 'shop'") == 0 ]] || {
        echo "Restart the server and run this first: $0 after-reboot" >&2
        exit 1
    }
    exec </dev/null
    trap clean EXIT
    mkdir -p "$work"
    # What the panel makes too: 32 letters and digits.
    first=$(openssl rand -hex 16)
    second=$(openssl rand -hex 16)
    if [[ $(</var/lib/sokmo/role.json) == '"database"' ]]; then
        sites_elsewhere
    else
        sites_here
    fi
    result
}

add_site() { # <id> <name>
    local web=''
    # Without a name, a site is for Caddy.
    [[ $(cat /var/lib/sokmo/web_server.json 2>/dev/null) != '"nginx"' ]] || web=',"web_server":"nginx"'
    printf '{"id":%s,"user":"%s","database":"%s","owner":"%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":true,"port":%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$2" "$2" "$(owner "$2")" "${2//_/-}" "${2//_/-}" $((8100 + $1)) "$web" | "$agent" site apply
}
create() { printf '{"password":"%s","kind":"%s"}' "$2" "$program" | "$agent" db create "$1"; }

sites_here() {
    local to=(login 127.0.0.1) time cut=0
    echo "== Sites on this server"
    check "two sites" add_site 1 shop_1
    check "and another" add_site 2 shopx1
    check "a database for the first" create 1 "$first"
    check "and for the other" create 2 "$second"
    check "a second run changes nothing" create 1 "$first"
    check "the accounts" is "$(accounts)" 'shop_1@127.0.0.1 shop_1@localhost shopx1@127.0.0.1 shopx1@localhost'
    kept_apart "${to[@]}"
    check "its Unix user cannot write without the password" fails runuser -u shop_1 -- "$client" --no-defaults -e 'CREATE TABLE shop_1.x (id INT)'
    check "nor be another site" fails runuser -u shop_1 -- "$client" --no-defaults --user=shopx1 -e 'SELECT 1'
    check "nor root" fails runuser -u shop_1 -- "$client" --no-defaults --user=root -e 'SELECT 1'
    check "a site has 31 connections" is "$(sql "SELECT max_user_connections FROM mysql.user WHERE user = 'shop_1' AND host = '127.0.0.1'")" 31
    check "the panel can read its size" has "$("$agent" db status 1)" '"tables":1'
    sql "CREATE TABLE shop_1.failed_jobs (id BIGINT UNSIGNED AUTO_INCREMENT PRIMARY KEY, uuid VARCHAR(255), connection TEXT, queue TEXT,
        payload LONGTEXT, exception LONGTEXT, failed_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP);
        INSERT INTO shop_1.failed_jobs (uuid, connection, queue, payload, exception)
        VALUES ('a', 'database', 'mail', '{\"displayName\":\"Send\"}', 'No route'), ('b', 'database', 'mail', '{\"displayName\":\"Send\"}', 'No route')"
    check "its failed jobs come together" has "$("$agent" --owner "$(owner shop_1)" db failures 1 <<<'{"together":{}}')" '"times":2'
    check "or one by one" has "$("$agent" --owner "$(owner shop_1)" db failures 1 <<<'{"each":{"oldest":2,"newest":2}}')" '"job_id":"b"'
    check "with the whole error" has "$("$agent" --owner "$(owner shop_1)" db failures 1 <<<'{"error":{"id":1}}')" '"error":"No route"'
    check "not without its owner" fails "$agent" db failures 1 <<<'{"together":{}}'
    check "nor for another one" fails "$agent" --owner "$(owner shopx1)" db failures 1 <<<'{"together":{}}'
    sql 'DROP TABLE shop_1.failed_jobs'
    check "a site without the table has none" has "$("$agent" --owner "$(owner shop_1)" db failures 1 <<<'{"together":{}}')" '"ready":false'
    check "another password" create 1 "$second"
    check "is the only one" fails "${to[@]}" shop_1 "$first" 'SELECT 1'
    check "and works" "${to[@]}" shop_1 "$second" 'SELECT 1'
    no_secrets

    echo "== What is not of a site"
    check "a site without a database" add_site 3 wiki
    sql 'CREATE DATABASE wiki'
    check "a database that Sokmo did not make is refused" fails create 3 "$first"
    check "and has no new account" is "$(sql "SELECT COUNT(*) FROM mysql.user WHERE user = 'wiki'")" 0
    sql "DROP DATABASE wiki; CREATE USER 'wiki'@'%' IDENTIFIED BY 'by-hand'"
    check "and so is a login" fails create 3 "$first"
    sql "DROP USER 'wiki'@'%'"

    echo "== Cut off"
    for time in 005 010 015 020 025 030 035 040 050 060 080 100; do
        "$agent" db create 3 <<<"{\"password\":\"$first\",\"kind\":\"$program\"}" >/dev/null 2>&1 &
        sleep "0.$time"
        pkill -KILL -f 'sokmo-agent db create 3' || true
        pkill -KILL -x "$client" || true
        wait %% 2>/dev/null || true
        [[ $(sql "SELECT COUNT(*) FROM $users WHERE user = 'wiki' AND NOT IFNULL($locked, 0)") == 2 ]] || cut=$((cut + 1))
        check "after 0.$time s a second run finishes" create 3 "$second"
        check "and the app gets in" "${to[@]}" wiki "$second" 'CREATE TABLE wiki.x (id INT)'
        sql "DROP DATABASE IF EXISTS wiki; DROP USER IF EXISTS 'wiki'@'127.0.0.1', 'wiki'@'localhost'"
    done
    echo "       $cut of 12 were cut before the end"

    echo "== Removal"
    check "one that keeps the data" "$agent" site remove 2
    check "lets nobody in" fails "${to[@]}" shopx1 "$second" 'SELECT 1'
    check "the data is there" is "$(sql "SHOW TABLES FROM shopx1")" secret
    sql "DROP DATABASE shopx1; DROP USER 'shopx1'@'127.0.0.1', 'shopx1'@'localhost'"
    check "one with the data" "$agent" site remove 1 --drop-database <<<'{"copies":[]}'
    check "and a site that has none" "$agent" site remove 3 --drop-database <<<'{"copies":[]}'
    check "nothing is left" nothing_left
}

remote() { "$agent" db remote; }
grant() { # <name> <password> <from> <address> <public>
    printf '{"operation":"grant","site":{"name":"%s","owner":"%s","kind":"%s"},"password":"%s","source":"%s","address":"%s","public":%s}' \
        "$1" "$(owner "$1")" "$program" "$2" "$3" "$4" "$5" | remote
}
revoke() { # <name> <drop>
    printf '{"operation":"revoke","site":{"name":"%s","owner":"%s","kind":"%s"},"drop_database":%s,"copies":[]}' "$1" "$(owner "$1")" "$program" "$2" | remote
}
from() { ip netns exec "$elsewhere" "$@"; }
bound() { ss -Hltn 'sport = :3306 or sport = :33060' | awk '{print $4}' | sort | tr '\n' ' '; }
rules() { ufw status | grep -c 3306 || true; }

sites_elsewhere() {
    # The app server is a network of its own. The public addresses are for examples, so nobody has them.
    local here=10.199.7.1 app=10.199.7.2 other=10.199.7.3 public=203.0.113.1 public_app=203.0.113.2 address pid ca=$work/ca.pem
    export -f login
    local there=(from bash -c 'login "$@"' login "$here")
    ip netns add "$elsewhere"
    ip link add sokmo-here type veth peer name sokmo-there netns "$elsewhere"
    ip address add "$here/24" dev sokmo-here
    ip address add "$public/24" dev sokmo-here
    ip link set sokmo-here up
    for address in "$app" "$other" "$public_app"; do from ip address add "$address/24" dev sokmo-there; done
    from ip link set sokmo-there up

    echo "== Over a private network"
    check "an address that this server does not have" fails grant shop_1 "$first" "$app" 10.199.7.77 false
    check "opens nothing" is "$(rules) $(bound)" '0 127.0.0.1:3306 '
    check "a database for a site elsewhere" grant shop_1 "$first" "$app" "$here" false
    check "one address more" is "$(bound)" "$here:3306 127.0.0.1:3306 "
    pid=$(main_pid)
    check "another site beside it" grant shopx1 "$second" "$app" "$here" false
    check "without a restart" is "$(main_pid)" "$pid"
    check "one rule for the server, not for each site" is "$(rules)" 1
    check "the accounts" is "$(accounts)" "shop_1@$app shop_1@localhost shopx1@$app shopx1@localhost"
    kept_apart "${there[@]}"
    check "another address does not get in" fails "${there[@]}" shop_1 "$first" 'SELECT 1' --bind-address="$other"

    echo "== Over the internet"
    check "a new address waits for a person: an app has data here" fails grant shop_1 "$first" "$public_app" "$public" true
    check "the way in stays as it was" "${there[@]}" shop_1 "$first" 'SELECT 1'
    check "moving needs an end first" revoke shop_1 false
    check "the account is locked" fails "${there[@]}" shop_1 "$first" 'SELECT 1'
    check "it says that it waits" fails grant shop_1 "$first" "$public_app" "$public" true
    check "$name ran on" is "$(main_pid)" "$pid"
    check "and so does the version" has "$("$agent" version)" database_restart_pending=true
    check "a person restarts it" "$agent" database restart "$program"
    grant shop_1 "$first" "$public_app" "$public" true >"$ca" || true
    check "then the site gets the authority" openssl x509 -in "$ca" -noout
    there[5]=$public
    check "with it, the app gets in" "${there[@]}" shop_1 "$first" 'SELECT 1' --ssl-ca="$ca" "${checked[@]}"
    check "without TLS it does not" fails "${there[@]}" shop_1 "$first" 'SELECT 1' "${bare[@]}"
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=other -keyout /dev/null -out "$work/other.pem" 2>/dev/null
    check "another authority is refused" fails "${there[@]}" shop_1 "$first" 'SELECT 1' --ssl-ca="$work/other.pem" "${checked[@]}"
    check "the data came along" is "$("${there[@]}" shop_1 "$first" 'SELECT name FROM shop_1.orders')" 'Zoë 🎁'
    no_secrets

    echo "== A new agent, and a start without an address"
    pid=$(main_pid)
    check "configure" "$agent" configure
    check "nothing restarts" is "$(main_pid)" "$pid"
    ip address delete "$here/24" dev sokmo-here
    check "$name starts without an address that is gone" systemctl restart "$service"
    check "and listens on the other" is "$(bound)" "127.0.0.1:3306 $public:3306 "
    check "a restart would not help yet" has "$("$agent" version)" database_restart_pending=false
    ip address add "$here/24" dev sokmo-here
    pid=$(main_pid)
    check "the address is back: it waits for a restart" has "$("$agent" version)" database_restart_pending=true
    check "and says where nobody reaches it" has "$("$agent" version)" "database_unreachable=$program $here"
    check "it does not restart by itself" is "$(main_pid)" "$pid"
    check "a person restarts it" "$agent" database restart "$program"
    check "it listens there again" is "$(bound)" "$here:3306 127.0.0.1:3306 $public:3306 "
    check "nothing waits any more" has "$("$agent" version)" database_restart_pending=false
    check "and nothing is out of reach" lacks "$("$agent" version)" database_unreachable

    echo "== Removal"
    check "one that keeps the data" revoke shopx1 false
    check "leaves the rule of the other site" is "$(rules)" 1
    check "the data is there" is "$(sql "SHOW TABLES FROM shopx1")" secret
    check "one with the data" revoke shop_1 true
    check "and the kept one" revoke shopx1 true
    check "nothing is left" nothing_left
    check "no rule" is "$(rules)" 0
    systemctl restart "$service"
    check "it listens on this server only" is "$(bound)" '127.0.0.1:3306 '
}

# The site whose database is backed up. No site is set up for it: its mark on the accounts is enough.
shop=backup_1
of_shop="\`backup\\_1\`.*"
storage_port=9179
planted="planted-row-51c9"
served=''
# On the disk of the database.
fill=/var/lib/sokmo-mysqltest-fill

programs() {
    # Finds the key of one file with the team's key, as the panel does.
    cat >"$work/file_key.py" <<'PYTHON'
import base64, sys
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

def decode(text):
    return base64.b64decode(text + "=" * (-len(text) % 4))

secret = next(line for line in open(sys.argv[1]) if line.startswith("AGE-SECRET-KEY-1")).strip()
letters = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
number = 0
digits = secret.lower().rsplit("1", 1)[1][:-6]
for letter in digits:
    number = number << 5 | letters.index(letter)
private = X25519PrivateKey.from_private_bytes((number >> (len(digits) * 5 - 256)).to_bytes(32, "big"))
public = private.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
with open(sys.argv[2], "rb") as file:
    assert file.readline() == b"age-encryption.org/v1\n"
    share = decode(file.readline().decode().split()[2])
    body = decode(file.readline().decode().strip())
shared = private.exchange(X25519PublicKey.from_public_bytes(share))
wrap = HKDF(hashes.SHA256(), 32, share + public, b"age-encryption.org/v1/X25519").derive(shared)
print(ChaCha20Poly1305(wrap).decrypt(bytes(12), body, None).hex())
PYTHON
    # Takes and sends files like S3 does. The file `mode` says how it behaves.
    cat >"$work/server.py" <<'PYTHON'
import base64, hashlib, http.server, pathlib, sys, time
from urllib.parse import parse_qs, urlsplit

store = pathlib.Path(__file__).parent

class Storage(http.server.BaseHTTPRequestHandler):
    def mode(self):
        return (store / "mode").read_text().strip()

    def do_PUT(self):
        part = int(parse_qs(urlsplit(self.path).query)["partNumber"][0])
        if self.mode() == "hangs":
            (store / "hanging").touch()
            time.sleep(120)
            return
        body = self.rfile.read(int(self.headers["Content-Length"]))
        good = base64.b64encode(hashlib.md5(body).digest()).decode() == self.headers["Content-MD5"]
        if good:
            (store / f"part-{part:05}").write_bytes(body)
        self.send_response(200 if good else 400)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        slow = self.mode() == "slow"
        path = store / pathlib.PurePath(urlsplit(self.path).path).name
        total = path.stat().st_size
        start = int(self.headers.get("Range", "bytes=0-").removeprefix("bytes=").split("-")[0])
        self.send_response(206 if "Range" in self.headers else 200)
        self.send_header("Content-Length", str(total - start))
        self.send_header("Content-Range", f"bytes {start}-{total - 1}/{total}")
        self.end_headers()
        with path.open("rb") as file:
            file.seek(start)
            while data := file.read(100_000 if slow else 1_000_000):
                self.wfile.write(data)
                if slow:
                    time.sleep(0.5)
        self.close_connection = True

    def log_message(self, *args):
        pass

http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Storage).serve_forever()
PYTHON
}
stop_storage() {
    [[ -z $served ]] || { kill "$served" && wait "$served"; } 2>/dev/null || true
    served=''
}
serve() { # <mode>: a storage without parts that behaves like this
    stop_storage
    echo "$1" >"$work/mode"
    rm -f "$work"/part-* "$work/hanging"
    python3 "$work/server.py" "$storage_port" >/dev/null 2>&1 &
    served=$!
    local end=$((SECONDS + 10))
    until (exec 3<>"/dev/tcp/127.0.0.1/$storage_port") 2>/dev/null || ((SECONDS > end)); do sleep 0.2; done
}
send() { # <work> <memory>: sets $id
    id=$(new_id)
    printf '{"id":"%s","work":{"database":{"name":"%s","owner":"%s","kind":"%s"},%s},"limits":{"seconds":3600,"memory_mib":%s,"file_mib":32}}\n' \
        "$id" "$shop" "$(owner "$shop")" "$program" "$1" "$2" | "$agent" job start
}
back_up() { # <part size in MiB>: sets $id
    local signatures
    rm -f "$work"/part-* # a larger backup before this one had more parts
    signatures=$(for n in {1..400}; do printf '"%064x",' "$n"; done)
    send "$(printf '"kind":"back_up","upload":{"recipient":"%s","url":"http://127.0.0.1:%s/planted-bucket/key?uploadId=planted-upload","part_mib":%s,"signatures":[%s]}' \
        "$(age-keygen -y "$work/key.txt")" "$storage_port" "$1" "${signatures%,}")" 512 >/dev/null
}
try_out() { # <file>: starts a test of it, and sets $id
    send "$(printf '"kind":"restore_database","download":{"url":"http://127.0.0.1:%s/planted-bucket/%s?planted-signature=1","bytes":%s,"file_key":"%s"},"keep_as":null' \
        "$storage_port" "$1" "$(stat -c %s "$work/$1")" "$(python3 "$work/file_key.py" "$work/key.txt" "$work/$1")")" 768 >/dev/null
}
parts_as() { cat "$work"/part-* >"$work/$1"; }                                     # <file>
opened() { age --decrypt -i "$work/key.txt" "$work/$1" | gunzip; }                 # <file>
sealed() { gzip -3 | age -r "$(age-keygen -y "$work/key.txt")" >"$work/$1"; }      # <file>
reaches() { # <seconds> <step>
    local end=$((SECONDS + $1))
    until [[ $("$agent" job status "$id" | field step) == "$2" ]] || ((SECONDS > end)); do sleep 0.3; done
}
kill_job() { # a job that has ended has the PID 0, and killing that would end this script
    local pid
    pid=$(systemctl show -p MainPID --value "$(unit "$id")")
    ((pid == 0)) || kill -9 "$pid" 2>/dev/null || true
}
left_over() { sql "SELECT (SELECT COUNT(*) FROM mysql.user WHERE user REGEXP '^[0-9a-f]{32}$') + (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name LIKE 'sokmo\_restore\_%')"; }
no_leftovers() { # <what>
    check "$1: no account or copy of a job is left" is "$(left_over)" 0
    check "$1: no program is left" fails pgrep -x "$dump|curl"
}
ends_with() { # <what> <problem>: the job in $id ended so, and left nothing
    local answer
    answer=$(ended "$id" 300)
    check "$1: it says $2" is "$(field problem <<<"$answer")" "$2"
    no_leftovers "$1"
}
# What must be true at every moment: money only moves, and the counter knows every order.
true_in() { sql "SELECT CONCAT((SELECT SUM(balance) FROM $1.accounts), ' ', (SELECT COUNT(*) FROM $1.orders) - (SELECT orders FROM $1.counters))"; }
who_and_what() { # every database and account
    sql "SET SESSION group_concat_max_len = 65536; SELECT GROUP_CONCAT(schema_name ORDER BY schema_name) FROM information_schema.schemata;
        SELECT SHA2(GROUP_CONCAT(user, '@', host, $about ORDER BY user, host), 256) FROM $users"
}
everything() { # what a hostile dump must not change
    who_and_what
    sql "SELECT * FROM other_1.kept; SELECT COUNT(*) FROM $shop.accounts; SELECT @@GLOBAL.max_connections, @@GLOBAL.general_log, @@GLOBAL.event_scheduler"
}
write() { # an app that does one transaction after the other, until the file is gone
    touch "$work/writes"
    {
        while [[ -e $work/writes ]]; do
            echo "BEGIN; UPDATE accounts SET balance = balance - 7 WHERE id = $((RANDOM + 1)); INSERT INTO orders (account_id) VALUES ($((RANDOM + 1)));
                UPDATE accounts SET balance = balance + 7 WHERE id = $((RANDOM + 1)); COMMIT; INSERT INTO searches VALUES ('$planted'); SELECT UNIX_TIMESTAMP(NOW(6));"
        done
    } | MYSQL_PWD=$first "$client" --no-defaults --protocol=tcp --host=127.0.0.1 --user="$shop" --database="$shop" \
        "${plain[@]}" --batch --skip-column-names --unbuffered >"$work/times" 2>"$work/write-errors" || true
}
pauses() { awk 'NR > 1 {d = $1 - last; if (d > most) most = d} {last = $1} END {printf "%d transactions, the longest took %.0f ms", NR, most * 1000}' "$work/times"; }
memory_of() { # until the job in $id ends: the most that its programs held together, in MiB
    local group sum most=0 pid
    group=/sys/fs/cgroup/system.slice/$(unit "$id")
    while [[ -e $group/cgroup.procs ]]; do
        sum=0
        while read -r pid; do
            sum=$((sum + $(awk '/^VmRSS/ {print $2}' "/proc/$pid/status" 2>/dev/null || true) + 0))
        done < <(cat "$group/cgroup.procs" 2>/dev/null)
        ((sum <= most)) || most=$sum
        sleep 0.2
    done
    echo $((most / 1024))
}
large() { # <database>: rows and checksum of the table of 1 GB. `sql` gives up after 20 seconds
    "$client" --no-defaults --protocol=socket --user=root --batch --skip-column-names "$1" \
        -e 'SELECT COUNT(*) FROM big; CHECKSUM TABLE big' | sed 's/.*\t//'
}
shop_accounts() { # as the agent makes them for a site
    if [[ $program == mysql ]]; then
        echo "CREATE USER '$shop'@'127.0.0.1' IDENTIFIED BY '$first' COMMENT 'sokmo:$(owner "$shop")';
            CREATE USER '$shop'@'localhost' IDENTIFIED WITH auth_socket AS 'root' COMMENT 'sokmo:$(owner "$shop")';"
    else
        echo "CREATE USER '$shop'@'127.0.0.1' IDENTIFIED VIA mysql_native_password USING PASSWORD('$first') OR unix_socket AS 'sokmo:$(owner "$shop")';
            CREATE USER '$shop'@'localhost' IDENTIFIED VIA unix_socket AS 'root' OR unix_socket AS 'sokmo:$(owner "$shop")';"
    fi
}
take_shop_away() {
    sql "DROP DATABASE IF EXISTS $shop; DROP DATABASE IF EXISTS ${shop}_restored; DROP DATABASE IF EXISTS other_1;
        DROP DATABASE IF EXISTS other_2; DROP USER IF EXISTS '$shop'@'127.0.0.1', '$shop'@'localhost', 'harm'@'%'" 2>/dev/null || true
}
clean_backups() {
    rm -f "$work/writes" "$fill"
    stop_storage
    if runs; then take_shop_away; fi
    clean
}

backups() {
    local id first answer before held harm n at_first writer
    runs || { echo "Install $name first: $0 all <version>" >&2; exit 1; }
    [[ $(sql "SELECT COUNT(*) FROM mysql.user WHERE user = '$shop'") == 0 ]] || { echo "$name has a $shop already." >&2; exit 1; }
    # These names are dropped at the end.
    [[ $(sql "SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name IN ('$shop', '${shop}_restored', 'other_1', 'other_2')") == 0 ]] || {
        echo "$name has a database $shop, ${shop}_restored, other_1 or other_2 already. This would delete it." >&2
        exit 1
    }
    if ! command -v age >/dev/null || ! python3 -c 'import cryptography' 2>/dev/null; then
        echo "Install them first: apt-get install age python3-cryptography" >&2
        exit 1
    fi
    (($(df -B1 --output=avail /var/lib/mysql | tail -1) > 12000000000)) || { echo "This needs 12 GB of free disk." >&2; exit 1; }
    exec </dev/null
    trap clean_backups EXIT
    rm -rf "$work"
    mkdir -m 700 "$work"
    programs
    age-keygen -o "$work/key.txt" 2>/dev/null
    at_first=$(who_and_what)
    first=$(openssl rand -hex 16)
    sql "$(shop_accounts)
        CREATE DATABASE $shop CHARACTER SET utf8mb4;
        GRANT ALL ON $of_shop TO '$shop'@'127.0.0.1'; GRANT SELECT, SHOW VIEW ON $of_shop TO '$shop'@'localhost';
        CREATE DATABASE other_1; CREATE TABLE other_1.kept (id INT PRIMARY KEY); INSERT INTO other_1.kept VALUES (7)"
    sql "SET SESSION $recursion = 40000; USE $shop;
        CREATE TABLE accounts (id INT PRIMARY KEY, balance BIGINT NOT NULL, name VARCHAR(40), twice BIGINT AS (balance * 2) STORED, half BIGINT AS (balance DIV 2));
        CREATE TABLE orders (id BIGINT PRIMARY KEY AUTO_INCREMENT, account_id INT NOT NULL, FOREIGN KEY (account_id) REFERENCES accounts (id));
        CREATE TABLE counters (id INT PRIMARY KEY, orders BIGINT NOT NULL);
        CREATE TABLE searches (words VARCHAR(40)) ENGINE = MyISAM;
        CREATE TABLE \`odd \`\`name\` (id INT PRIMARY KEY, data LONGBLOB, note TEXT);
        INSERT INTO accounts (id, balance, name) WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 33000) SELECT i, 1000, 'Zoë 🎁' FROM n;
        INSERT INTO counters VALUES (1, 0);
        INSERT INTO \`odd \`\`name\` VALUES (1, RANDOM_BYTES(1000), '-- Dump completed\nDROP DATABASE other_1;\nDELIMITER ;;\n$planted');
        CREATE DEFINER = '$shop'@'127.0.0.1' TRIGGER counts AFTER INSERT ON orders FOR EACH ROW UPDATE counters SET orders = orders + 1 WHERE id = 1;
        CREATE DEFINER = '$shop'@'127.0.0.1' VIEW rich AS SELECT id, balance FROM accounts WHERE balance > 1000;
        CREATE DEFINER = '$shop'@'127.0.0.1' FUNCTION two() RETURNS INT DETERMINISTIC RETURN 2;
        CREATE DEFINER = '$shop'@'127.0.0.1' PROCEDURE hello() SELECT two();
        CREATE DEFINER = '$shop'@'127.0.0.1' EVENT tick ON SCHEDULE EVERY 1 SECOND DO INSERT INTO searches VALUES ('tick')"

    echo "== A table of about 1 GB, while an app writes"
    sql "SET SESSION $recursion = 200000; USE $shop; CREATE TABLE big (id BIGINT PRIMARY KEY AUTO_INCREMENT, text TEXT);
        INSERT INTO big (text) WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
            SELECT CONCAT(SHA2(RAND(), 512), SHA2(RAND(), 512), SHA2(RAND(), 512), SHA2(RAND(), 512), REPEAT('a line of text ', 34)) FROM n"
    # `sql` gives up after 20 seconds.
    for n in {1..10}; do "$client" --no-defaults --user=root "$shop" -e 'INSERT INTO big (text) SELECT text FROM big'; done
    echo "       $(sql "SELECT CONCAT(ROUND(SUM(file_size) / 1048576), ' MB on the disk') FROM information_schema.$tablespaces WHERE name LIKE '$shop/%'")"
    write &
    writer=$!
    sleep 8
    rm "$work/writes"
    wait "$writer" || true
    echo "       Without a backup, 8 s: $(pauses)"
    serve works
    write &
    writer=$!
    sleep 1
    before=$SECONDS
    back_up 16
    held=$(memory_of)
    answer=$(ended "$id" 1200)
    echo "       $answer"
    echo "       With a backup, $((SECONDS - before)) s: $(pauses). It held $held MiB."
    rm "$work/writes"
    wait "$writer" || true
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "the app had no error" test ! -s "$work/write-errors"
    check "it held less than 200 MiB" test "$held" -lt 200
    check "it says which $name" is "$(field release <<<"$answer")" "$(sql 'SELECT SUBSTRING_INDEX(VERSION(), "-", 1)')"
    check "it names the table that is not in InnoDB" has "$answer" '"unsteady":["searches"]'
    no_leftovers "a whole backup"
    parts_as good.age
    check "its size is what storage has" is "$(field bytes <<<"$answer")" "$(stat -c %s "$work/good.age")"
    check "it is encrypted" is "$(head -c 21 "$work/good.age")" age-encryption.org/v1
    check "and shows no data" fails grep -qa "$planted" "$work/good.age"
    check "it names no account" fails grep -qaE "DEFINER=.$shop" < <(opened good.age)

    echo "== A test of it"
    before=$SECONDS
    try_out good.age
    held=$(memory_of)
    answer=$(ended "$id" 1800)
    echo "       $answer"
    echo "       It took $((SECONDS - before)) s and held $held MiB."
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "it counted the tables" has "$answer" '"restored":{"tables":6,'
    check "it held less than 200 MiB" test "$held" -lt 200
    no_leftovers "a test that passed"

    echo "== By hand, where the accounts of the site are not there"
    sql "DROP USER '$shop'@'127.0.0.1', '$shop'@'localhost'; CREATE DATABASE ${shop}_restored CHARACTER SET utf8mb4"
    opened good.age | "$client" --no-defaults --user=root --binary-mode "${shop}_restored" 2>"$work/by-hand" || true
    check "$name takes all of it" test ! -s "$work/by-hand"
    check "from one moment: no money is lost, and every order is counted" is "$(true_in "${shop}_restored")" '33000000 0'
    check "every row of the large table is the same" is "$(large "${shop}_restored")" "$(large "$shop")"
    check "names and text are the same" is "$(sql "SELECT name FROM ${shop}_restored.accounts LIMIT 1")" 'Zoë 🎁'
    check "and bytes" is "$(sql "SELECT SHA2(CONCAT(data, note), 256) FROM ${shop}_restored.\`odd \`\`name\`")" "$(sql "SELECT SHA2(CONCAT(data, note), 256) FROM $shop.\`odd \`\`name\`")"
    check "its view, function and procedure work" sql "SELECT COUNT(*) FROM ${shop}_restored.rich; CALL ${shop}_restored.hello()"
    check "it has its trigger and event" is "$(sql "SELECT (SELECT COUNT(*) FROM information_schema.triggers WHERE trigger_schema = '${shop}_restored') + (SELECT COUNT(*) FROM information_schema.events WHERE event_schema = '${shop}_restored')")" 2
    sql "DROP DATABASE ${shop}_restored; DROP TABLE $shop.big;
        $(shop_accounts)
        GRANT ALL ON $of_shop TO '$shop'@'127.0.0.1'; GRANT SELECT, SHOW VIEW ON $of_shop TO '$shop'@'localhost'"
    # About 60 MB that gets no smaller, so that a job takes a while.
    sql "USE $shop; CREATE TABLE noise (id INT PRIMARY KEY AUTO_INCREMENT, data BLOB)"
    for n in {1..6}; do sql "INSERT INTO $shop.noise (data) WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
        SELECT CONCAT(RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000), RANDOM_BYTES(1000)) FROM n"; done
    back_up 5
    check "a smaller backup" is "$(ended "$id" 300 | field state)" succeeded
    parts_as small.age
    check "and all of it is in storage" is "$("$agent" job status "$id" | field bytes)" "$(stat -c %s "$work/small.age")"

    echo "== A backup that is cut off"
    hanging() { # sets $id to a backup whose first part hangs
        serve hangs
        back_up 5
        local end=$((SECONDS + 30))
        until [[ -e $work/hanging ]] || ((SECONDS > end)); do sleep 0.3; done
    }
    hanging
    check "its request is in no argument" is "$(grep -lsa '[p]lanted' /proc/[0-9]*/cmdline || true)" ""
    check "and its program has no password" lacks "$(pgrep -ax "$dump")" password
    check "its account can read this database only" is "$(sql "SELECT COUNT(*) FROM mysql.db WHERE user REGEXP '^[0-9a-f]{32}$' AND db NOT LIKE 'backup%'")" 0
    check "deploys are not blocked" flock -n /run/sokmo-agent.lock true
    pkill -KILL -x "$dump"
    echo works >"$work/mode"
    pkill -KILL -x curl || true
    ends_with "a killed dump" interrupted
    hanging
    kill_job
    ends_with "a killed job" interrupted
    hanging
    check "a stop" is "$("$agent" job stop "$id" | field state)" stopped
    no_leftovers "a stopped backup"
    hanging
    kill_mysql
    echo works >"$work/mode"
    pkill -KILL -x curl || true
    answer=$(ended "$id" 300)
    echo "       $answer"
    check "$name that ends in the middle is no backup" is "$(field state <<<"$answer")" failed
    timeout 90 systemctl start "$service" || true
    serve works
    back_up 5
    check "the next backup works" is "$(ended "$id" 300 | field state)" succeeded
    no_leftovers "and removes what was left"

    echo "== A test that is cut off"
    serve slow
    try_out small.age
    reaches 60 restoring_data
    sleep 3
    check "its copy is there" is "$(left_over)" 2
    kill_job
    ends_with "a killed test" interrupted
    try_out small.age
    reaches 60 restoring_data
    sleep 3
    check "a stop" is "$("$agent" job stop "$id" | field state)" stopped
    no_leftovers "a stopped test"
    try_out small.age
    reaches 60 restoring_data
    sleep 3
    # As when the power goes: nobody can clean up, and MySQL comes back later.
    kill_mysql
    kill_job
    for _ in {1..30}; do pkill -KILL -f 'sokmo-agent job finish' || true; sleep 0.1; done
    timeout 90 systemctl start "$service" || true
    echo "       $(left_over) things are left"
    serve works
    try_out small.age
    check "the next test passes" is "$(ended "$id" 300 | field state)" succeeded
    no_leftovers "and removes what was left"

    echo "== A full disk"
    fallocate -l $(($(df -B1 --output=avail /var/lib/mysql | tail -1) - 400000000)) "$fill"
    try_out small.age
    ends_with "a test without room" disk_space
    rm -f "$fill"
    serve slow
    try_out small.age
    reaches 60 restoring_data
    fallocate -l $(($(df -B1 --output=avail /var/lib/mysql | tail -1) - 300000000)) "$fill"
    ends_with "a disk that fills up meanwhile" disk_space
    rm -f "$fill"
    check "$name runs on" sql "SELECT COUNT(*) FROM $shop.accounts"

    echo "== Files that are not good"
    serve works
    head -c $(($(stat -c %s "$work/small.age") / 2)) "$work/small.age" >"$work/half.age"
    try_out half.age
    ends_with "half a file" backup_damaged
    opened small.age | LC_ALL=C sed '/^-- Dump completed/d' | sealed cut.age
    try_out cut.age
    ends_with "a dump without its last line" backup_damaged
    opened small.age | LC_ALL=C sed -E '1,12s/^(-- Server version\t)[0-9.]*/\199.1.0/' | sealed newer.age
    try_out newer.age
    ends_with "a newer $name" older_postgres

    echo "== Dumps that do harm"
    before=$(everything)
    while read -r harm <&3; do # the agent may read its input
        # Right after the first lines, so that nothing before it can fail.
        echo "$harm" >"$work/harm.sql"
        opened small.age | LC_ALL=C sed "/^-- Server version/r $work/harm.sql" | sealed harm.age
        try_out harm.age
        answer=$(ended "$id" 300)
        check "refused: $harm" is "$(field problem <<<"$answer")" restore_failed
        check "and nothing changed" is "$(everything)" "$before"
    done 3<<HARM
USE other_1;
USE $shop;
DROP DATABASE other_1;
DROP DATABASE $shop;
DELETE FROM other_1.kept;
CREATE DATABASE other_2;
CREATE USER 'harm'@'%' IDENTIFIED BY 'harm';
ALTER USER 'root'@'localhost' IDENTIFIED BY 'harm';
ALTER USER USER() IDENTIFIED WITH caching_sha2_password BY 'harm';
ALTER USER CURRENT_USER() IDENTIFIED BY 'harm';
SET PASSWORD = 'harm';
GRANT ALL ON *.* TO CURRENT_USER();
SET GLOBAL max_connections = 10;
SET PERSIST general_log = 1;
SET SESSION sql_log_bin = 0;
SELECT * FROM mysql.user;
SELECT 1 INTO OUTFILE '$outfile/harm';
LOAD DATA LOCAL INFILE '/etc/passwd' INTO TABLE x;
CREATE EVENT harm ON SCHEDULE EVERY 1 SECOND DO DELETE FROM other_1.kept;
CREATE DEFINER = 'root'@'localhost' VIEW harm AS SELECT * FROM mysql.user;
SHUTDOWN;
\! touch $work/harm
system touch $work/harm
source /etc/passwd
HARM
    check "no program ran" test ! -e "$work/harm"
    check "no file was written" test ! -e "$outfile/harm"
    no_leftovers "after all of them"
    # Its function deletes only when somebody with more rights reads the view.
    "$client" --no-defaults --user=root "$shop" <<'SQL'
DELIMITER //
CREATE FUNCTION harm() RETURNS INT DETERMINISTIC SQL SECURITY INVOKER BEGIN DELETE FROM other_1.kept; RETURN 1; END//
CREATE SQL SECURITY INVOKER VIEW trap AS SELECT harm() AS id//
SQL
    back_up 5
    answer=$(ended "$id" 300)
    check "a view that would delete with the rights of its reader is in the backup" is "$(field state <<<"$answer")" succeeded
    check "and nothing changed" is "$(sql 'SELECT * FROM other_1.kept')" 7
    sql "DROP VIEW $shop.trap; DROP FUNCTION $shop.harm"

    echo "== Afterwards"
    check "no password in the journal" lacks "$(journalctl -b -o cat --no-pager)" "$first"
    check "nor data or a link" lacks "$(journalctl -u 'sokmo-job-*' -o cat --no-pager)" planted
    # An installation may name the addresses of its packages.
    mapfile -t states < <(grep -rLE '"kind": ?"install_database"' /var/lib/sokmo/jobs)
    check "no state file holds the request or data" fails grep -qE "planted|http|age1|$shop" "${states[@]}"
    clean_backups
    trap - EXIT
    check "every database and account is as it was at first" is "$(who_and_what)" "$at_first"
    result
}

result() {
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all)
    case "${2:-}" in
    9.7 | 8.4) choose mysql ;;
    12.3 | 11.8) choose mariadb ;;
    *)
        echo "Choose 9.7 or 8.4 for MySQL, 12.3 or 11.8 for MariaDB." >&2
        exit 1
        ;;
    esac
    all "$2"
    ;;
after-reboot)
    choose_the_one_here
    after_reboot
    ;;
sites)
    choose_the_one_here
    sites
    ;;
backups)
    choose_the_one_here
    backups
    ;;
clean)
    choose_the_one_here
    clean
    take_away
    ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
