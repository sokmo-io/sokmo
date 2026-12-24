#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot: that the agent installs MySQL without ever
# opening it to the internet, refuses what it must not touch, survives a cut-off install, keeps the
# settings, updates and memory in order, and keeps the databases of sites apart. It kills dpkg and MySQL in the middle of their work and removes
# MySQL with its data, so run it only on a server you can throw away. Needs root, Ubuntu 24.04 or 26.04
# on x86 with at least 2 GB, without MySQL and without sites, and the sokmo-agent to test at
# /usr/sbin/sokmo-agent.
#
#   test-agent-mysql.sh all <9.7|8.4>      every check, about 10 minutes; MySQL stays
#   test-agent-mysql.sh after-reboot       run it once more after a restart of the server
#   test-agent-mysql.sh sites              databases for sites, once MySQL is there: on a database server
#                                          for sites elsewhere, on another one for its own
#   test-agent-mysql.sh clean              remove what the checks made, and MySQL with its data
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
key=/usr/share/keyrings/sokmo-mysql.asc
source=/etc/apt/sources.list.d/sokmo-mysql.sources
drop_in=/etc/systemd/system/mysql.service.d/50-sokmo.conf
listen=/etc/mysql/conf.d/sokmo-listen.cnf
settings=/etc/mysql/mysql.conf.d/sokmo.cnf
state=/var/lib/sokmo/database.json
unfinished=/var/lib/sokmo/database-unfinished
files=("$key" "$source" /etc/apt/preferences.d/sokmo-mysql /etc/apt/apt.conf.d/54sokmo-mysql "$drop_in"
    "$listen" "$settings" "$state" "$unfinished")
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
        "$1" "${3:-mysql}" "$2"
}
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
unit() { echo "sokmo-job-$1.service"; }
main_pid() { systemctl show -p MainPID --value mysql.service; }
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
is() { [[ $1 == "$2" ]]; }
fails() { ! "$@"; }
usable() { [[ -z $(dpkg --audit) ]] && apt-get check; }
runs() { systemctl is-active --quiet mysql.service; }
sql() { timeout 20 mysql --no-defaults --protocol=socket --user=root --batch --skip-column-names -e "$1"; }
as_nobody() { runuser -u nobody -- timeout 10 mysql --no-defaults --user=root "$@" -e 'SELECT 1'; }
no_files() {
    local file
    for file in "${files[@]}"; do [[ ! -e $file ]] || return 1; done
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
cut_off() { # <id>: systemd also fails when a process of the job ends at the same moment
    systemctl kill --signal=KILL "$(unit "$1")" 2>/dev/null || true
}
take_away() { # MySQL, its data and what Sokmo wrote for it
    local end=$((SECONDS + 300))
    # A job that was cut off repairs the packages first.
    while [[ -n $(systemctl list-units --no-legend --state=active,activating,deactivating 'sokmo-job-*') ]] &&
        ((SECONDS < end)); do sleep 1; done
    systemctl stop mysql.service 2>/dev/null || true
    apt-get purge -y 'mysql-community-*' mysql-client mysql-common >/dev/null 2>&1 || true
    if [[ -e /usr/sbin/mysqld ]]; then
        echo "MySQL is still there. Look at: apt-get purge 'mysql-community-*'" >&2
        exit 1
    fi
    rm -rf /var/lib/mysql /var/lib/mysql-files /var/lib/mysql-keyring
    rm -f "${files[@]}"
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
    check "nothing waits for the end of the installation" test ! -e "$unfinished"
    check "it is $version" has "$(sql 'SELECT VERSION()')" "$version."
    check "its accounts" is "$(sql "SELECT GROUP_CONCAT(user, '@', host, ' ', plugin ORDER BY user SEPARATOR ', ') FROM mysql.user")" \
        "mysql.infoschema@localhost caching_sha2_password, mysql.session@localhost caching_sha2_password, mysql.sys@localhost caching_sha2_password, root@localhost auth_socket"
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
    check "it starts with the server" systemctl is-enabled mysql.service
    answer=$("$agent" log mysql 50 json)
    check "its log is in the journal" has "$answer" 'ready for connections'
    check "and not in a file" test ! -s /var/log/mysql/error.log
    check "apt works" usable
}

all() {
    local version=$1 other=8.4 id answer before pid codename new small stopped='' began=$EPOCHSECONDS
    [[ $version == 8.4 ]] && other=9.7
    codename=$(sed -n 's/^VERSION_CODENAME=//p' /etc/os-release)
    if [[ -e /usr/sbin/mysqld || -e $state ]]; then
        echo "This server already has MySQL. Use a new one, or: $0 clean" >&2
        exit 1
    fi
    if command -v cloud-init >/dev/null; then cloud-init status --wait >/dev/null 2>&1 || true; fi
    # The agent reads its input to the end, which never comes from a terminal.
    exec </dev/null
    trap clean EXIT
    rm -rf "$work"
    mkdir -p "$work"

    echo "== What is refused"
    check "MariaDB, before a job starts" fails "$agent" job start < <(request "$(new_id)" 12.3 mariadb)
    check "a version that Sokmo does not know" fails "$agent" job start < <(request "$(new_id)" 8.0)
    install -d /var/lib/mysql/shop
    refused "data of another MySQL" foreign_database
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
    echo '{"kind":"mariadb","version":"12.3"}' >"$state"
    chmod 600 "$state"
    check "the other program" is "$(job "$version" | field problem)" other_database_program
    echo "{\"kind\":\"mysql\",\"version\":\"$other\"}" >"$state"
    check "the other version" is "$(job "$version" | field problem)" other_database_version
    rm "$state"
    instead /usr/bin/dpkg $'#!/bin/sh\necho arm64\n'
    refused "another processor" no_packages_for_processor
    real /usr/bin/dpkg
    memory 700
    refused "too little memory" server_too_small
    real /proc/meminfo
    instead /usr/bin/df $'#!/bin/sh\necho Avail\necho 1000000000\n'
    refused "too little disk" disk_space
    real /usr/bin/df
    instead /usr/bin/gpg $'#!/bin/sh\ncat >/dev/null\necho pub:-:4096:1:B7B3B788A8D3785C:1:2::-:\necho fpr:::::::::0000000000000000000000000000000000000000:\n'
    refused "a wrong key" wrong_key
    real /usr/bin/gpg
    printf 'deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] https://repo.mysql.com/apt/ubuntu/ %s mysql-tools\n' \
        "$codename" >/etc/apt/sources.list.d/mysqltest.list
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
    answer=$(dpkg-query -W -f '${Package} ${Version}\n' | grep -E "ubuntu(24|26)\.04$" | grep -E '^[^ ]* (8\.4|9\.7)\.' | grep -v '^mysql-' || true)
    check "only packages of MySQL are from its source" is "$answer" ""
    check "the source has no other version" has "$(apt-cache policy mysql-community-server | sed -n 's/.*Candidate: //p')" "$version."

    echo "== The same installation again"
    sql "CREATE DATABASE shop; CREATE TABLE shop.orders (id INT PRIMARY KEY, name VARCHAR(20)); INSERT INTO shop.orders VALUES (1, 'Zoë 🎁')"
    before=$(stat -c '%n %i %Y %s' "${files[@]}" /var/log/dpkg.log 2>/dev/null || true)
    pid=$(main_pid)
    check "it succeeds" is "$(job "$version" | field state)" succeeded
    check "and changed nothing" is "$(stat -c '%n %i %Y %s' "${files[@]}" /var/log/dpkg.log 2>/dev/null || true)" "$before"
    check "MySQL ran on" is "$(main_pid)" "$pid"
    check "the other version is refused" is "$(job "$other" | field problem)" other_database_version

    echo "== What the agent says about it"
    answer=$("$agent" database status)
    echo "       $answer"
    check "MySQL runs" grep -qE "\"kind\":\"mysql\",\"version\":\"$version\.[0-9]+\",\"running\":true,\"memory_bytes\":[0-9]+" <<<"$answer"
    if command -v pg_lsclusters >/dev/null; then
        check "PostgreSQL runs" grep -qE '"kind":"postgresql","version":"[0-9.]+","running":true,"memory_bytes":[0-9]+' <<<"$answer"
    fi
    stopped=$(main_pid)
    kill -STOP "$stopped"
    before=$SECONDS
    answer=$("$agent" database status)
    kill -CONT "$stopped"
    stopped=''
    check "a MySQL that hangs is shown without numbers" grep -qE '"kind":"mysql".*"connections":null' <<<"$answer"
    check "after $((SECONDS - before)) s" test $((SECONDS - before)) -lt 25
    systemctl stop mysql.service
    check "one that is down is shown as down" grep -qE '"kind":"mysql",[^}]*"running":false' <<<"$("$agent" database status)"
    systemctl start mysql.service

    echo "== A new agent"
    pid=$(main_pid)
    "$agent" configure >/dev/null
    check "MySQL has no error in its settings" lacks "$("$agent" tuning status)" MySQL
    check "nothing restarts" is "$(main_pid)" "$pid"
    printf '[mysqld]\nbind_address = 0.0.0.0\n' >"$listen"
    echo '# by hand' >>"$settings"
    "$agent" configure >/dev/null
    check "files changed by hand are put back" fails grep -qE '0\.0\.0\.0|by hand' "$listen" "$settings"
    printf '[mysqld]\nbind_address = 203.0.113.9\n' >"$listen"
    timeout 20 systemctl restart mysql.service 2>/dev/null || true
    check "MySQL does not start with a wrong address" fails runs
    "$agent" configure >/dev/null
    check "a new agent repairs the address and starts it" runs
    pid=$(main_pid)
    memory 1963
    "$agent" configure >/dev/null
    # A server without sites has more to give.
    small=$'128\t100'
    [[ $(</var/lib/sokmo/role.json) == '"database"' ]] && small=$'512\t150'
    check "a smaller server gets a smaller cache at once" is "$(sql 'SELECT @@innodb_buffer_pool_size DIV 1048576, @@max_connections')" "$small"
    check "still without a restart" is "$(main_pid)" "$pid"
    check "and without one that waits" has "$("$agent" version)" database_restart_pending=false
    check "a restart is refused then" fails "$agent" database restart mysql
    memory 7937
    "$agent" configure >/dev/null
    check "what needs a restart only says so" has "$("$agent" version)" database_restart_pending=true
    check "because an app has data here" is "$(main_pid)" "$pid"
    check "a person can restart it" "$agent" database restart mysql
    check "then nothing waits" has "$("$agent" version)" database_restart_pending=false
    check "the data is there" is "$(sql 'SELECT name FROM shop.orders')" 'Zoë 🎁'
    real /proc/meminfo
    "$agent" configure >/dev/null
    "$agent" database restart mysql >/dev/null 2>&1 || true

    echo "== A small update"
    # unattended-upgrade always reads the real dpkg list, so one package has to be old for real.
    mkdir -p "$work/old"
    (cd "$work/old" && apt-get download mysql-community-server >/dev/null 2>&1 && dpkg-deb -R mysql-community-server_*.deb files)
    # Just older: the program's own package does not work with one that is much older.
    new=$(sed -n 's/^Version: //p' "$work/old/files/DEBIAN/control")
    sed -i "s/^Version: .*/Version: $new~old/" "$work/old/files/DEBIAN/control"
    dpkg-deb --build "$work/old/files" "$work/old/old.deb" >/dev/null
    dpkg -i "$work/old/old.deb" >/dev/null 2>&1 || true
    check "an old package is installed" is "$(dpkg-query -W -f '${Version} ${db:Status-Status}' mysql-community-server)" "$new~old installed"
    systemctl start sokmo-updates.service || true
    answer=$("$agent" updates status)
    check "the agent sees the source" grep -qE '"kind":"mysql","name":"repo\.mysql\.com","read_at":[0-9]+,"problem":null' <<<"$answer"
    check "and the update" grep -qE "\"kind\":\"mysql\",\"program\":\"$version\",\"release\":\"$version\.[0-9.]+\",\"packages\":1" <<<"$answer"
    answer=$(unattended-upgrade --dry-run --debug 2>&1 || true)
    check "the origin is allowed" has "$answer" "origin=MySQL,codename=$codename"
    check "and the update is picked" grep -qE 'Packages that (will|may) be upgraded:.* mysql-community-server( |$)' <<<"$answer"
    pid=$(main_pid)
    check "unattended-upgrade installs it" unattended-upgrade
    check "it is the new one" is "$(dpkg-query -W -f '${Version}' mysql-community-server)" "$new"
    check "MySQL started again with it" fails is "$(main_pid)" "$pid"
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
    check "MySQL does not run" fails runs
    check "apt works" usable
    systemctl start mysql.service 2>/dev/null || true
    check "and nobody can start it" fails runs
    check "a second try succeeds" is "$(job "$version" | field state)" succeeded
    set_up

    echo "== Killed while MySQL makes its first data, with a root that has no password yet"
    take_away
    rm -f "$ports".*
    watch_ports &
    begin "$version"
    check "it begins" seen 300 'mysqld --initialize'
    sleep 1
    cut_off "$id"
    # Not even the end of the job may do its repair now, as when the power goes.
    pkill -KILL -f 'sokmo-agent job finish' || true
    pkill -KILL mysqld || true
    ended "$id" 300 >/dev/null
    dpkg --force-confdef --force-confold --configure -a >/dev/null 2>&1 || true
    systemctl start mysql.service 2>/dev/null || true
    check "MySQL does not run" fails runs
    check "nobody can be its root" fails as_nobody --protocol=socket
    check "the status does not show it yet" lacks "$("$agent" database status)" mysql
    check "a second try succeeds" is "$(job "$version" | field state)" succeeded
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
    timeout 60 systemctl start mysql.service || true
    set_up
    check "the data is there" is "$(sql 'SELECT id FROM shop.orders')" 7
    check "nothing waits for a restart" has "$("$agent" version)" database_restart_pending=false
    result
}

owner() { echo "0193f2a1-${1//_/-}"; }
accounts() { sql "SELECT IFNULL(GROUP_CONCAT(user, '@', host, IF(account_locked = 'Y', ' locked', '') ORDER BY user, host SEPARATOR ' '), '') FROM mysql.user WHERE user IN ('shop_1', 'shopx1')"; }
nothing_left() {
    is "$(sql "SELECT (SELECT COUNT(*) FROM mysql.user WHERE user IN ('shop_1', 'shopx1'))
        + (SELECT COUNT(*) FROM mysql.db WHERE user IN ('shop_1', 'shopx1'))
        + (SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name IN ('shop_1', 'shopx1'))")" 0
}
login() { # <address> <user> <password> <sql> [option…]
    MYSQL_PWD=$3 timeout 10 mysql --no-defaults --protocol=tcp --host="$1" --user="$2" --connect-timeout=5 \
        --get-server-public-key --batch --skip-column-names -e "$4" "${@:5}"
}
kept_apart() { # <command…>: how to sign in as <user> <password> <sql>
    check "shop_1 writes and reads" is "$("$@" shop_1 "$first" "CREATE TABLE IF NOT EXISTS shop_1.orders (name VARCHAR(20) PRIMARY KEY); REPLACE shop_1.orders VALUES ('Zoë 🎁'); SELECT name FROM shop_1.orders")" 'Zoë 🎁'
    "$@" shopx1 "$second" 'CREATE TABLE IF NOT EXISTS shopx1.secret (id INT PRIMARY KEY)' || true
    check "it sees no other database" is "$("$@" shop_1 "$first" 'SHOW DATABASES' | sort | tr '\n' ' ')" 'information_schema performance_schema shop_1 '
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
    runs || { echo "Install MySQL first: $0 all <9.7|8.4>" >&2; exit 1; }
    nothing_left || { echo "MySQL has a shop_1 or shopx1 already." >&2; exit 1; }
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
create() { printf '{"password":"%s","kind":"mysql"}' "$2" | "$agent" db create "$1"; }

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
    check "its Unix user cannot write without the password" fails runuser -u shop_1 -- mysql --no-defaults -e 'CREATE TABLE shop_1.x (id INT)'
    check "nor be another site" fails runuser -u shop_1 -- mysql --no-defaults --user=shopx1 -e 'SELECT 1'
    check "nor root" fails runuser -u shop_1 -- mysql --no-defaults --user=root -e 'SELECT 1'
    check "a site has 31 connections" is "$(sql "SELECT max_user_connections FROM mysql.user WHERE user = 'shop_1' AND host = '127.0.0.1'")" 31
    check "the panel can read its size" has "$("$agent" db status 1)" '"tables":1'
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
        "$agent" db create 3 <<<"{\"password\":\"$first\",\"kind\":\"mysql\"}" >/dev/null 2>&1 &
        sleep "0.$time"
        pkill -KILL -f 'sokmo-agent db create 3' || true
        pkill -KILL -x mysql || true
        wait %% 2>/dev/null || true
        [[ $(sql "SELECT COUNT(*) FROM mysql.user WHERE user = 'wiki' AND account_locked = 'N'") == 2 ]] || cut=$((cut + 1))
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
    check "one with the data" "$agent" site remove 1 --drop-database
    check "and a site that has none" "$agent" site remove 3 --drop-database
    check "nothing is left" nothing_left
}

remote() { "$agent" db remote; }
grant() { # <name> <password> <from> <address> <public>
    printf '{"operation":"grant","site":{"name":"%s","owner":"%s","kind":"mysql"},"password":"%s","source":"%s","address":"%s","public":%s}' \
        "$1" "$(owner "$1")" "$2" "$3" "$4" "$5" | remote
}
revoke() { # <name> <drop>
    printf '{"operation":"revoke","site":{"name":"%s","owner":"%s","kind":"mysql"},"drop_database":%s}' "$1" "$(owner "$1")" "$2" | remote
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
    check "MySQL ran on" is "$(main_pid)" "$pid"
    check "and so does the version" has "$("$agent" version)" database_restart_pending=true
    check "a person restarts it" "$agent" database restart mysql
    grant shop_1 "$first" "$public_app" "$public" true >"$ca" || true
    check "then the site gets the authority" openssl x509 -in "$ca" -noout
    there[5]=$public
    check "with it, the app gets in" "${there[@]}" shop_1 "$first" 'SELECT 1' --ssl-ca="$ca" --ssl-mode=VERIFY_IDENTITY
    check "without TLS it does not" fails "${there[@]}" shop_1 "$first" 'SELECT 1' --ssl-mode=DISABLED
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=other -keyout /dev/null -out "$work/other.pem" 2>/dev/null
    check "another authority is refused" fails "${there[@]}" shop_1 "$first" 'SELECT 1' --ssl-ca="$work/other.pem" --ssl-mode=VERIFY_IDENTITY
    check "the data came along" is "$("${there[@]}" shop_1 "$first" 'SELECT name FROM shop_1.orders')" 'Zoë 🎁'
    no_secrets

    echo "== A new agent, and a start without an address"
    pid=$(main_pid)
    check "configure" "$agent" configure
    check "nothing restarts" is "$(main_pid)" "$pid"
    ip address delete "$here/24" dev sokmo-here
    check "MySQL starts without an address that is gone" systemctl restart mysql.service
    check "and listens on the other" is "$(bound)" "127.0.0.1:3306 $public:3306 "
    ip address add "$here/24" dev sokmo-here
    check "at the next start" systemctl restart mysql.service
    check "it listens there again" is "$(bound)" "$here:3306 127.0.0.1:3306 $public:3306 "

    echo "== Removal"
    check "one that keeps the data" revoke shopx1 false
    check "leaves the rule of the other site" is "$(rules)" 1
    check "the data is there" is "$(sql "SHOW TABLES FROM shopx1")" secret
    check "one with the data" revoke shop_1 true
    check "and the kept one" revoke shopx1 true
    check "nothing is left" nothing_left
    check "no rule" is "$(rules)" 0
    systemctl restart mysql.service
    check "it listens on this server only" is "$(bound)" '127.0.0.1:3306 '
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
    [[ ${2:-} == 9.7 || ${2:-} == 8.4 ]] || { echo "Choose 9.7 or 8.4." >&2; exit 1; }
    all "$2"
    ;;
after-reboot) after_reboot ;;
sites) sites ;;
clean)
    clean
    take_away
    ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
