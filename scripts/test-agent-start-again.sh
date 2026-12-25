#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about services that start again by themselves: that
# the web server, PostgreSQL, MySQL and MariaDB come back after a crash and after the memory was full, how long
# they are away, that a database program ends after five tries and a web server never, and that what a
# person, a package or a mask stopped stays stopped. One line for each case, with the seconds in which
# nobody got an answer. It kills and stops these services many times, so run it only on a server you can
# throw away; it refuses one that has a site or a database of an app. Needs root, Ubuntu 24.04 or 26.04
# set up by Sokmo, and the rules in place: by the setup, or by `sokmo-agent configure`.
#
#   test-agent-start-again.sh all       every part, about 10 minutes; puts everything back at the end
#   test-agent-start-again.sh killed    the main process is killed: as the server is now, so run this one
#                                       right after a reboot too, and after each kind of restart and reload;
#                                       and the memory is full
#   test-agent-start-again.sh why       PostgreSQL without three lines of its rule, one after the other
#   test-agent-start-again.sh mistake   a mistake in the config that somebody repairs after 10 seconds
#   test-agent-start-again.sh tries     a mistake that stays: five tries, and a web server that goes on
#   test-agent-start-again.sh disk      PostgreSQL on a full disk, and then there is room again
#   test-agent-start-again.sh stopped   stopped by a person, in every way
#   test-agent-start-again.sh package   the package is installed again, and PostgreSQL gets an update from the
#                                       version before, when its repository still has that one
#   test-agent-start-again.sh agent     `sokmo-agent configure` on a server without the rules
#   test-agent-start-again.sh clean     put everything back after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
work=/var/tmp/sokmo-start-again
rule=50-sokmo-restart.conf
extra=60-sokmo-test.conf
failures=0
skipped=0
part=
broke_at=
export LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
cd / # The other users may not look into /root.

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
skip() {
    echo "[SKIP] $1"
    skipped=$((skipped + 1))
}
is() { [[ $1 == "$2" ]]; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.2
    done
    return 1
}

find_services() {
    local found
    services=()
    version=$(pg_lsclusters --no-header 2>/dev/null | awk '$2 == "main" && $3 == 5432 { print $1 }' || true)
    # A run that was cut off can have left one of them turned off.
    if [[ -e $work/services ]]; then
        mapfile -t services <"$work/services"
        return 0
    fi
    for found in caddy nginx; do
        if systemctl is-enabled --quiet "$found.service" 2>/dev/null; then services+=("$found"); fi
    done
    if [[ -n $version ]]; then services+=(postgresql); fi
    if [[ -e /var/lib/sokmo/database.json ]]; then
        services+=("$(grep -oE 'mysql|mariadb' /var/lib/sokmo/database.json)")
    fi
    ((${#services[@]})) || { echo "Sokmo has set up no service on this server." >&2; exit 1; }
}
has() { [[ " ${services[*]} " == *" $1 "* ]]; }
choose() { # <service>
    service=$1
    unit=$1.service
    folder=/etc/systemd/system/$1.service.d
    restarts=on-failure
    case $1 in
    caddy) name=Caddy package=caddy mistake=/etc/caddy/sites/zz-sokmo-test.caddy ;;
    nginx) name=Nginx package=nginx mistake=/etc/nginx/sites/zz-sokmo-test.conf ;;
    postgresql)
        name="PostgreSQL $version"
        package=postgresql-$version
        unit=postgresql@$version-main.service
        folder=/etc/systemd/system/postgresql@.service.d
        mistake=/etc/postgresql/$version/main/conf.d/zz-sokmo-test.conf
        ;;
    mysql) name=MySQL package=mysql-community-server mistake= ;;
    # Its own unit makes no try after exit 1 either, as the one of MySQL.
    mariadb) name=MariaDB package=mariadb-server mistake='' restarts=on-abnormal ;;
    esac
}
answers() {
    case $service in
    # Without a site Caddy has no port. Any answer counts.
    caddy) curl -s -o /dev/null --max-time 1 --unix-socket /run/caddy/admin.sock http://localhost/config/ ;;
    nginx) curl -s -o /dev/null --max-time 1 http://127.0.0.1/ ;;
    postgresql) "/usr/lib/postgresql/$version/bin/pg_isready" -q -h /var/run/postgresql -p 5432 -t 1 ;;
    mysql) mysqladmin --no-defaults --protocol=socket --user=root --connect-timeout=1 ping ;;
    mariadb) mariadb-admin --no-defaults --protocol=socket --user=root --connect-timeout=1 ping ;;
    esac >/dev/null 2>&1
}
property() { systemctl show -p "$1" --value "$unit"; }
runs() { answers && state_is active; }
runs_or_is_down() { runs || state_is inactive || state_is failed; }
end_a_stop_that_hangs() { # PostgreSQL's unit lets one go on for an hour
    if state_is deactivating && ! wait_for 5 state_is inactive; then systemctl kill -s KILL "$unit" || true; fi
}
ready() { # a case that failed must not end the others
    wait_for 45 runs_or_is_down || true
    if ! runs; then
        echo "       $name is $(property ActiveState), so it is started by hand for the next case"
        end_a_stop_that_hangs
        systemctl reset-failed "$unit" || true
        systemctl restart "$unit" || true
        wait_for 60 runs || { echo "$name does not start by hand either." >&2; return 1; }
    fi
}
state_is() { [[ $(property ActiveState) == "$1" ]]; }
sql() { runuser -u postgres -- psql -XAtq -p 5432 -d "${2:-postgres}" -c "$1"; }

refuse_a_server_in_use() {
    local found
    found=$(find /var/lib/sokmo/sites /etc/caddy/sites /etc/nginx/sites -type f \
        ! -name 'zz-sokmo-test.*' ! -name '_visitors.*' 2>/dev/null | head -3 || true)
    if [[ -z $found && -n $version ]]; then
        # One that does not answer cannot say what it has. The test's own database is not there yet either.
        found=$(sql "SELECT 'the database ' || datname FROM pg_database
            WHERE datname NOT IN ('postgres', 'template0', 'template1')") ||
            found="PostgreSQL, which gives no answer"
    fi
    if [[ -z $found ]] && { has mysql || has mariadb; }; then
        found=$("$(has mysql && echo mysql || echo mariadb)" --no-defaults --protocol=socket --user=root -BNe "SELECT CONCAT('the database ', schema_name)
            FROM information_schema.schemata
            WHERE schema_name NOT IN ('mysql', 'sys', 'information_schema', 'performance_schema')") ||
            found="MySQL or MariaDB, which gives no answer"
    fi
    if [[ -n $found ]]; then
        echo "This server is in use, so nothing was touched. It has: $found" >&2
        exit 1
    fi
}

# How long nobody gets an answer

watch() { # asks all the time, and notes each answer
    while [[ -e $work/watching ]]; do
        if answers; then echo "$EPOCHREALTIME yes"; else echo "$EPOCHREALTIME no"; fi
        sleep 0.03
    done >"$work/seen"
}
steady() { # yes, and nothing else for 2 seconds
    awk -v now="$EPOCHREALTIME" '$1 > now - 2 { n++; if ($2 == "no") bad = 1 } END { exit !(n > 5 && !bad) }' \
        "$work/seen"
}
gap() { # from the first "no" to the answer after the last one
    awk '$2 == "no" { if (!first) first = $1; last = $1; end = 0 } $2 == "yes" && last && !end { end = $1 }
        END { if (!first) print "0.0"; else if (!end) print "never"; else printf "%.1f\n", end - first }' "$work/seen"
}
soon() { [[ $away != never ]] && ((${away%.*} < 5)); }
begin_to_watch() { # [keep]: the count of the tries so far too
    ready
    if [[ ${1:-} != keep ]]; then systemctl reset-failed "$unit"; fi
    victim=
    : >"$work/seen"
    : >"$work/watching"
    watch &
    watcher=$!
    sleep 0.3
    since=$EPOCHREALTIME
}
end_to_watch() { # <seconds to wait at most>: sets $away
    # The end of a program can take a moment to show.
    sleep 1
    wait_for "$1" steady || true
    rm -f "$work/watching"
    wait "$watcher" || true
    away=$(gap)
}
away_after() { # <what> <seconds at most> <command…>
    local what=$1 most=$2
    shift 2
    begin_to_watch
    "$@" || what="$what (WHICH DID NOT WORK)" victim=none
    end_to_watch "$most"
    check "$name, $what: away for $away s" came_back
}
came_back() { # with a new main process, when the old one was killed
    answers && [[ $victim != none && $(property MainPID) != "$victim" ]]
}
tries() { # when systemd began each try, in seconds after the case began
    journalctl --sync
    journalctl -q --no-pager -o short-unix --since="@${since%.*}" _PID=1 "UNIT=$unit" |
        awk -v since="$since" '/Scheduled restart job/ && $1 >= since { printf "%s%.0f", n++ ? ", " : "", $1 - since }'
}

# What goes wrong

kill_main() {
    victim=$(property MainPID)
    # 0 would be this script.
    ((victim > 1)) && kill -KILL "$victim"
}
cgroup() { echo "/sys/fs/cgroup$(property ControlGroup)"; }
squeeze() { # so little memory that Linux has to end the program
    local group
    group=$(cgroup)
    echo 0 >"$group/memory.swap.max"
    echo 1M >"$group/memory.max" || true
    sleep 0.3
    let_go "$group"
}
let_go() { # <cgroup>, which can be gone
    { echo max >"$1/memory.max" && echo max >"$1/memory.swap.max"; } 2>/dev/null || true
}
one_connection() { # asks for more memory than there is, and Linux ends it
    local group used
    group=$(cgroup)
    used=$(awk '$1 == "anon" || $1 == "shmem" { sum += $2 } END { print sum }' "$group/memory.stat")
    echo 0 >"$group/memory.swap.max"
    echo $((used + 250000000)) >"$group/memory.max"
    sql "SELECT length(repeat('x', 900000000))" >/dev/null 2>&1 || true
    let_go "$group"
}
killed_for_memory() { # since the case began
    journalctl --sync
    [[ $(journalctl -k -q --no-pager --since="@${since%.*}") == *'Memory cgroup out of memory'* ]]
}
work_to_repair() { # changes that are only in the log, as on a server that works
    [[ $service == postgresql ]] || return 0
    ready
    if [[ $(sql "SELECT 1 FROM pg_database WHERE datname = 'sokmo_start_again'") != 1 ]]; then
        sql 'CREATE DATABASE sokmo_start_again'
        # Only then it is the script's own, to remove at the end.
        : >"$work/database"
    fi
    sql "SET client_min_messages = warning; CREATE TABLE IF NOT EXISTS work (id bigint, text text);
        INSERT INTO work SELECT n, md5(n::text) FROM generate_series(1, 200000) n" sokmo_start_again
}
break_config() {
    case $service in
    caddy) echo 'sokmo-test.invalid { nonsense }' ;;
    nginx) echo 'nonsense;' ;;
    postgresql) echo "shared_buffers = 'nonsense'" ;;
    esac >"$mistake"
}
repair_config() { rm -f "$mistake"; }
use() { # <line> for the rule of PostgreSQL, on top of what it has
    install -d "/run/systemd/system/postgresql@.service.d"
    printf '[Service]\n%s\n' "$1" >"/run/systemd/system/postgresql@.service.d/$extra"
    systemctl daemon-reload
}
use_the_rule() {
    if [[ -e /run/systemd/system/postgresql@.service.d/$extra ]]; then
        rm -f "/run/systemd/system/postgresql@.service.d/$extra"
        systemctl daemon-reload
    fi
}

# The parts

rules() {
    echo "== The rules"
    local limit
    for service in "${services[@]}"; do
        choose "$service"
        limit=5
        if [[ $service == caddy || $service == nginx ]]; then limit=0s; fi
        check "$name starts again after a crash" is "$(property Restart)" "$restarts"
        check "$name waits longer each time" is "$(property RestartSteps)" "$([[ $limit == 0s ]] && echo 5 || echo 4)"
        if [[ $limit == 0s ]]; then
            check "$name never ends its tries" is "$(property StartLimitIntervalUSec)" 0
        else
            check "$name ends its tries after 5 in 10 minutes" \
                is "$(property StartLimitBurst) $(property StartLimitIntervalUSec)" "5 10min"
        fi
    done
}

repaired_itself() { # <main process before>
    [[ $(property MainPID) == "$1" && $away != never ]] && ((${away%.*} < 10))
}
killed() {
    echo "== Killed, and out of memory"
    local before
    for service in "${services[@]}"; do
        choose "$service"
        away_after "the main process is killed, as the server is now" 40 kill_main
        work_to_repair
        systemctl restart "$unit"
        work_to_repair
        away_after "killed after systemctl restart" 40 kill_main
        ready
        systemctl daemon-reload
        away_after "killed after a daemon-reload" 40 kill_main
        ready
        systemctl daemon-reexec
        away_after "killed after systemd itself started anew" 40 kill_main
        if [[ $service == postgresql ]]; then
            ready
            pg_ctlcluster "$version" main restart
            away_after "killed after pg_ctlcluster restart" 40 kill_main
            ready
            pg_ctlcluster "$version" main restart
            systemctl daemon-reload
            away_after "killed after pg_ctlcluster restart and a daemon-reload" 40 kill_main
            work_to_repair
            before=$(property MainPID)
            away_after "one connection is killed for memory" 40 one_connection
            check "       the same main process, and less than 10 s" repaired_itself "$before"
        else
            away_after "killed for memory" 40 squeeze
        fi
        check "       it was Linux that ended it" killed_for_memory
    done
}

why() {
    echo "== PostgreSQL without a line of its rule"
    has postgresql || { skip "there is no PostgreSQL"; return 0; }
    local policy round before times same
    choose postgresql
    for policy in continue stop; do
        use "OOMPolicy=$policy"
        times=
        same=0
        for round in 1 2 3; do
            work_to_repair
            begin_to_watch
            before=$(property MainPID)
            one_connection
            end_to_watch 40
            times+="${times:+, }$away"
            if [[ $(property MainPID) == "$before" ]]; then same=$((same + 1)); fi
            if ! answers; then break; fi
        done
        echo "       OOMPolicy=$policy, one connection is killed for memory: away for $times s, the same main" \
            "process $same of $round times, and after 40 s it is $(property ActiveState)"
    done
    ready
    use 'SuccessExitStatus='
    runuser -u postgres -- pg_ctlcluster "$version" main stop >/dev/null 2>&1 || true
    sleep 7
    echo "       without SuccessExitStatus=2, stopped by the user postgres, after 7 s: $(property ActiveState)"
    use 'ExecStopPost='
    systemctl reset-failed "$unit"
    systemctl restart "$unit" || true
    restart_7_times
    echo "       without ExecStopPost, restarted 7 times by hand: $(property ActiveState)"
    ready
    kill_main || true
    sleep 7
    echo "       without ExecStopPost, killed, after 7 s: $(property ActiveState)"
    use_the_rule
    systemctl reset-failed "$unit"
    systemctl start "$unit"
    check "with its whole rule it answers" wait_for 30 answers
}
restart_7_times() {
    local count
    for count in 1 2 3 4 5 6 7; do
        systemctl restart "$unit" 2>/dev/null || echo "       restart $count by hand is refused"
    done
}

mistake() {
    echo "== A mistake in the config, repaired after 10 seconds"
    for service in "${services[@]}"; do
        choose "$service"
        [[ -n $mistake ]] || continue
        begin_to_watch
        break_config
        kill_main
        sleep 10
        repair_config
        end_to_watch 30
        check "$name, a mistake for 10 s: away for $away s, tries after $(tries) s" answers
    done
}

five_tries() {
    echo "== A mistake that stays"
    local web=
    if has caddy; then web=caddy; elif has nginx; then web=nginx; fi
    if [[ -n $web ]]; then
        choose "$web"
        ready
        systemctl reset-failed "$unit"
        break_config
        kill_main
    fi
    if has postgresql; then
        choose postgresql
        begin_to_watch
        break_config
        kill_main
        wait_for 140 state_is failed || true
        # `Result` keeps the reason of the last start that failed, so only the journal tells of the limit.
        local said starts refused after
        after=$((${EPOCHREALTIME%.*} - ${since%.*}))
        repair_config
        # Longer than the longest pause: with good files, one more try would bring it back.
        sleep 35
        journalctl --sync
        said=$(journalctl -q --no-pager -o cat --since="@${since%.*}" _PID=1 "UNIT=$unit")
        starts=$(grep -c "^Starting $unit" <<<"$said" || true)
        refused=$(grep -c 'Start request repeated too quickly' <<<"$said" || true)
        check "$name ends its tries after $after s: $starts starts, and systemd refused $refused more" \
            is "$starts $refused" "5 1"
        echo "       the pauses ended after $(tries) s"
        check "it stays down, also when its files are right again" state_is failed
        rm -f "$work/watching"
        wait "$watcher" || true
        if knows_the_rule; then
            check "Start in the panel starts it" "$agent" database start postgresql
        else
            systemctl reset-failed "$unit"
            check "it starts after reset-failed" systemctl start "$unit"
        fi
        check "and answers" wait_for 30 answers
    else
        sleep 100
    fi
    if [[ -n $web ]]; then
        choose "$web"
        check "$name still tries" is "$(property ActiveState)" activating
        repair_config
        check "$name comes back by itself, at most a minute after the repair" wait_for 65 runs
        begin_to_watch keep
        kill_main
        end_to_watch 70
        check "$name, killed after that: away for $away s, not a minute again" soon
    fi
}

full_disk() {
    echo "== PostgreSQL on a full disk"
    has postgresql || { skip "there is no PostgreSQL"; return 0; }
    choose postgresql
    local data size free
    ready
    data=$(sql 'SHOW data_directory')
    systemctl stop "$unit"
    size=$(($(du -sm "$data" | cut -f1) * 5 / 4 + 64))
    free=$(df -m --output=avail "$work" | tail -1)
    if ((free < size + 1024)); then
        systemctl start "$unit"
        skip "a copy of the data needs $size MB, and only $free MB is free"
        return 0
    fi
    # A small disk with a copy of the data, laid over the data. The data itself is never touched.
    mkdir -p "$work/disk"
    truncate -s "${size}M" "$work/image"
    mkfs.ext4 -q -m 0 "$work/image"
    mount -o loop "$work/image" "$work/disk"
    cp -a "$data" "$work/disk/copy"
    echo "$data" >"$work/covered"
    mount --bind "$work/disk/copy" "$data"
    systemctl start "$unit"
    begin_to_watch
    fill
    kill_main
    # What the dead program leaves behind makes room for a moment.
    for _ in {1..20}; do
        fill
        sleep 0.5
    done
    check "it does not start without room" state_is activating
    rm -f "$work/disk/filler"
    end_to_watch 30
    check "$name, no room for 10 s: away for $away s, tries after $(tries) s" answers
    uncover
    systemctl start "$unit"
    check "with its own disk it answers" wait_for 30 answers
}
fill() { dd if=/dev/zero bs=4k status=none 2>/dev/null >>"$work/disk/filler" || true; }
uncover() {
    [[ -e $work/covered ]] || return 0
    systemctl stop "$unit" || true
    # Data that has a disk of its own stays mounted.
    if [[ $(findmnt -no SOURCE --mountpoint "$(<"$work/covered")" | tail -1) == /dev/loop*'[/copy]' ]]; then
        umount "$(<"$work/covered")"
    fi
    if mountpoint -q "$work/disk"; then umount "$work/disk"; fi
    rm -f "$work/covered" "$work/image"
}

stays_stopped() { # <how> <command…>
    local how=$1 state
    shift
    ready
    systemctl reset-failed "$unit"
    "$@" >/dev/null 2>&1 || true
    sleep 6
    state=$(property ActiveState)
    if answers || [[ $state == activating ]]; then state="$state, and it is back"; fi
    check "$name, $how, after 6 s: $state" is "${state%%,*}$(if answers; then echo ' again'; fi)" inactive
    systemctl reset-failed "$unit"
    systemctl start "$unit"
}
stop_between_tries() {
    break_config
    kill_main
    sleep 3
    systemctl stop "$unit"
    repair_config
    # A stop leaves the last failure to see, and this looks only for a new start.
    systemctl reset-failed "$unit"
}
stopped() {
    echo "== Stopped by a person"
    for service in "${services[@]}"; do
        choose "$service"
        stays_stopped "systemctl stop" systemctl stop "$unit"
        if [[ -n $mistake ]]; then stays_stopped "systemctl stop between two tries" stop_between_tries; fi
        if [[ $service == postgresql ]]; then
            local mode
            for mode in smart fast immediate; do
                stays_stopped "pg_ctlcluster stop -m $mode by root" pg_ctlcluster "$version" main stop -m "$mode"
                stays_stopped "pg_ctlcluster stop -m $mode by postgres" \
                    runuser -u postgres -- pg_ctlcluster "$version" main stop -m "$mode"
                stays_stopped "pg_ctl stop -m $mode by postgres" runuser -u postgres -- \
                    "/usr/lib/postgresql/$version/bin/pg_ctl" stop -D "$(sql 'SHOW data_directory')" -m "$mode"
            done
        fi
        if [[ $service != caddy && $service != nginx ]]; then
            ready
            restart_7_times
            check "$name, restarted 7 times by hand: it runs" wait_for 30 answers
        fi
    done
}

package() {
    echo "== The package is installed again"
    for service in "${services[@]}"; do
        choose "$service"
        begin_to_watch
        if ! DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l apt-get install -y -q --reinstall \
            -o DPkg::Lock::Timeout=300 -o Dpkg::Options::=--force-confold "$package" >"$work/apt.log" 2>&1; then
            tail -3 "$work/apt.log"
            check "$package can be installed again" false
        fi
        end_to_watch 40
        check "$name, $package installed again: away for $away s" answers
        check "       the rule did not start it in the middle" is "$(tries)" ""
        check "       and is still there" is "$(property Restart)" "$restarts"
    done
}

get_packages() { # <package=version…>
    DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l apt-get install -y -q --allow-downgrades \
        -o DPkg::Lock::Timeout=300 -o Dpkg::Options::=--force-confold "$@" >"$work/apt.log" 2>&1 ||
        { tail -3 "$work/apt.log"; return 1; }
}
update() {
    echo "== PostgreSQL gets an update"
    has postgresql || { skip "there is no PostgreSQL"; return 0; }
    choose postgresql
    local now old packages
    now=$(dpkg-query -W -f '${Version}' "$package")
    # Of the same repository, but not only packed anew.
    old=$(apt-cache madison "$package" | awk -F ' *[|] *' -v now="${now%%-*}-" \
        '$2 ~ /pgdg/ && index($2, now) != 1 && !n++ { print $2 }')
    [[ -n $old ]] || { skip "the repository has no version before $now"; return 0; }
    mapfile -t packages < <(dpkg-query -W -f '${Package} ${Version}\n' | awk -v now="$now" '$2 == now { print $1 }')
    printf '%s\n' "${packages[@]/%/=$now}" >"$work/newest"
    get_packages "${packages[@]/%/=$old}"
    ready
    check "PostgreSQL $old runs" is "$(sql 'SHOW server_version_num')" "$(number "$old")"
    begin_to_watch
    get_packages "${packages[@]/%/=$now}"
    end_to_watch 40
    check "$name, from $old to $now: away for $away s" is "$(sql 'SHOW server_version_num')" "$(number "$now")"
    check "       the rule did not start it in the middle" is "$(tries)" ""
    check "       and is still there" is "$(property Restart)" "$restarts"
    rm -f "$work/newest"
}
number() { awk -F '[.-]' '{ printf "%d%04d\n", $1, $2 }' <<<"$1"; }

knows_the_rule() { grep -qF "$rule" "$agent" 2>/dev/null; }
configure_agent() {
    echo "== sokmo-agent configure on a server without the rules"
    knows_the_rule || { skip "the agent of this server does not know the rules yet"; return 0; }
    local before=() after=()
    for service in "${services[@]}"; do
        choose "$service"
        ready
        [[ $service == mysql || $service == mariadb ]] || rm -f "$folder/$rule" "/run${folder#/etc}/$rule"
        before+=("$(property MainPID)")
    done
    systemctl daemon-reload
    "$agent" configure </dev/null >/dev/null || true
    for service in "${services[@]}"; do
        choose "$service"
        after+=("$(property MainPID)")
        check "$name has its rule again" is "$(property Restart)" "$restarts"
    done
    check "and nothing was restarted" is "${after[*]}" "${before[*]}"
    for service in "${services[@]}"; do
        # Without its databases the agent cannot finish, which is another matter.
        [[ $service == caddy || $service == nginx ]] || continue
        choose "$service"
        systemctl disable --now --quiet "$unit"
        rm -f "$folder/$rule"
        systemctl daemon-reload
        "$agent" configure </dev/null >/dev/null 2>&1 || true
        sleep 4
        check "$name that is turned off stays off" is "$(property ActiveState) $(property UnitFileState)" \
            "inactive disabled"
        systemctl enable --now --quiet "$unit"
    done
    check "the agent is content at the end" "$agent" configure
}

put_back() { # also after a run that was cut off
    local newest
    rm -f "$work/watching"
    if [[ -e $work/newest ]]; then
        mapfile -t newest <"$work/newest"
        get_packages "${newest[@]}" || true
    fi
    use_the_rule
    rules_back
    for service in "${services[@]}"; do
        choose "$service"
        if [[ -n $mistake ]]; then repair_config; fi
        if [[ $service == postgresql ]]; then uncover; fi
        let_go "$(cgroup)"
        systemctl enable --quiet "$unit" 2>/dev/null || true
        end_a_stop_that_hangs
        if ! systemctl is-active --quiet "$unit"; then
            systemctl reset-failed "$unit" 2>/dev/null || true
            systemctl restart "$unit" || true
        fi
        if [[ $service == postgresql ]]; then
            wait_for 60 answers || true
            if [[ -e $work/database ]] && ! sql 'DROP DATABASE IF EXISTS sokmo_start_again'; then
                echo "The database sokmo_start_again is still there. Remove it by hand." >&2
            fi
        fi
    done
    rm -rf "$work"
}

broke_off() {
    set +e
    trap - ERR
    put_back
    echo
    echo "BROKEN OFF in the part $part${broke_at:+, at $broke_at}. Nothing after that was tried." \
        "Before it, $failures checks failed."
    exit 1
}

remember() { # for `clean`, also after a power cut
    mkdir -p "$work/rules"
    for service in "${services[@]}"; do
        choose "$service"
        if [[ -e $folder/$rule ]]; then cp -p "$folder/$rule" "$work/rules/$service"; fi
    done
    printf '%s\n' "${services[@]}" >"$work/services.new"
    sync "$work/services.new"
    mv "$work/services.new" "$work/services"
    sync "$work"
}
rules_back() {
    local reload=
    for service in "${services[@]}"; do
        choose "$service"
        [[ -e $work/rules/$service && ! -e $folder/$rule ]] || continue
        cp -p "$work/rules/$service" "$folder/$rule"
        reload=1
    done
    if [[ -n $reload ]]; then systemctl daemon-reload; fi
}

run() { # <part…>
    if [[ -e $work/services ]]; then
        echo "A run was cut off here. First: $0 clean" >&2
        exit 1
    fi
    refuse_a_server_in_use
    remember
    trap broke_off EXIT
    trap 'exit 130' INT TERM HUP
    trap 'broke_at="line $LINENO: $BASH_COMMAND"' ERR
    part=rules
    rules
    for part in "$@"; do "$part"; done
    part=end
    put_back
    trap - EXIT ERR
    echo "== At the end"
    for service in "${services[@]}"; do
        choose "$service"
        check "$name answers" wait_for 60 answers
    done
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    if ((skipped)); then echo "Every check passed, and $skipped parts were left out."; else echo "Every check passed."; fi
}

find_services
case ${1:-} in
all) run killed why mistake five_tries full_disk stopped package update configure_agent ;;
killed | why | mistake | stopped) run "$1" ;;
package) run package update ;;
tries) run five_tries ;;
disk) run full_disk ;;
agent) run configure_agent ;;
clean) put_back ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
