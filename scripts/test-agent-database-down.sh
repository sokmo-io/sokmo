#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about `database answers` and `database start`: that a
# database program that is stopped, killed, frozen or cannot write to its disk is noticed, that one with
# all its connections in use still counts as running, that asking leaves nothing in a log, that it starts
# again, and what one question costs. It stops each database program of the server several times for some
# seconds, so run it only on a server you can throw away. The data is never touched: the bad disk is a
# small one with a copy of it, laid over the data for that check. Needs root, Ubuntu 24.04 or 26.04 set
# up by the panel (the login sokmo may use the agent with sudo) with PostgreSQL, MySQL or
# MariaDB, and the sokmo-agent to test at /usr/sbin/sokmo-agent after `sokmo-agent configure`.
#
#   test-agent-database-down.sh all      every check, about 5 minutes for each program
#   test-agent-database-down.sh cost     only what one question costs; stops nothing
#   test-agent-database-down.sh clean    put everything back after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
work=/var/tmp/sokmo-database-down
keys=/etc/ssh/sokmo/authorized_keys/sokmo
failures=0
# The client of the program beside PostgreSQL.
client=mysql
[[ ! -e /usr/sbin/mariadbd ]] || client=mariadb
export LC_ALL=C.UTF-8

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
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.5
    done
    return 1
}
is() { [[ $1 == "$2" ]]; }
within() { (($1 <= $2)); } # <number> <most>
matches() { grep -qE -- "$2" <<<"$1"; }

ask() { "$agent" database answers </dev/null; }
begin() { "$agent" database start "$kind" </dev/null; }
# One field of the answer about $kind: "true", "failed", or "None" when it is not said.
said() { # <field>
    ask | python3 -I -c 'import json, sys
kind, field = sys.argv[1:]
print(next((str(one.get(field)) for one in json.load(sys.stdin)["programs"] if one["kind"] == kind), "missing"))' \
        "$kind" "$1"
}
of() { # <field>, from the JSON on the input
    python3 -I -c 'import json, sys
value = json.load(sys.stdin).get(sys.argv[1])
print("\n".join(value) if isinstance(value, list) else value)' "$1"
}
answers() { [[ $(said answers) == True ]]; }
silent() { [[ $(said answers) == False ]]; }
state_is() { [[ $(said state) =~ ^($1)$ ]]; } # <pattern>
main_pid() { systemctl show -p MainPID --value "$unit"; }
# A program answers a moment before systemd knows its process. Until then the number is 0, and a signal
# to 0 would reach this script.
has_a_process() { (($(main_pid) > 1)); }

choose() { # <kind>: sets what is different between the programs
    kind=$1
    case $kind in
    postgresql)
        name=PostgreSQL
        data=$(runuser -u postgres -- psql -XAtc 'SHOW data_directory')
        unit=postgresql@$(basename "$(dirname "$data")")-main.service
        ;;
    mysql)
        name=MySQL
        data=/var/lib/mysql
        unit=mysql.service
        ;;
    mariadb)
        name=MariaDB
        data=/var/lib/mysql
        unit=mariadb.service
        ;;
    esac
}
kinds() { ask | python3 -I -c 'import json, sys
print("\n".join(one["kind"] for one in json.load(sys.stdin)["programs"]))'; }

as_panel() { # <command…>, over a new SSH connection as sokmo, with sudo
    ssh -i "$work/key" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o LogLevel=ERROR sokmo@127.0.0.1 "sudo -n $agent $*" </dev/null
}
let_in() {
    if [[ -e $keys ]]; then cp -a "$keys" "$work/authorized_keys"; else install -m 644 /dev/null "$keys"; fi
    ssh-keygen -q -t ed25519 -N '' -f "$work/key" </dev/null >/dev/null
    printf '\n%s\n' "$(cat "$work/key.pub")" >>"$keys"
}
let_out() {
    [[ -e $work/key ]] || return 0
    if [[ -e $work/authorized_keys ]]; then cp -a "$work/authorized_keys" "$keys"; else rm -f "$keys"; fi
    rm -f "$work/key" "$work/key.pub" "$work/authorized_keys"
}

put_back() { # also after a check that was cut off
    local pid
    for pid in "$work"/*.holder; do
        [[ -e $pid ]] || continue
        kill "$(<"$pid")" 2>/dev/null || true
        rm -f "$pid"
    done
    if [[ -e $work/frozen ]]; then
        kill -CONT "$(<"$work/frozen")" 2>/dev/null || true
        rm -f "$work/frozen"
    fi
    if [[ -e $work/connections ]]; then
        "$client" --no-defaults --protocol=socket --user=root \
            -e "SET GLOBAL max_connections = $(<"$work/connections")" 2>/dev/null || true
        rm -f "$work/connections"
    fi
    if [[ -e $work/covered ]]; then
        local where what
        { read -r where; read -r what; } <"$work/covered"
        systemctl stop "$what" || true
        unlay "$where"
        rm -f "$work/covered"
        systemctl reset-failed "$what" 2>/dev/null || true
    fi
    if mountpoint -q "$work/full"; then umount "$work/full"; fi
    rm -f "$work/disk"
    if [[ -e $work/units ]]; then
        while read -r what; do
            systemctl is-active --quiet "$what" || systemctl start "$what" || true
        done <"$work/units"
        rm -f "$work/units"
    fi
    let_out
}

cost() {
    echo "== What one question costs"
    python3 -I - "$agent" <<'EOF'
import resource, statistics, subprocess, sys, time

times = []
before = resource.getrusage(resource.RUSAGE_CHILDREN)
for _ in range(30):
    start = time.monotonic()
    subprocess.run([sys.argv[1], "database", "answers"], stdin=subprocess.DEVNULL, capture_output=True, check=True)
    times.append((time.monotonic() - start) * 1000)
after = resource.getrusage(resource.RUSAGE_CHILDREN)
cpu = (after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime) * 1000 / len(times)
print(f"       {statistics.median(times):.0f} ms, the slowest of {len(times)} took {max(times):.0f} ms")
print(f"       {cpu:.0f} ms of processor time, and {after.ru_maxrss / 1024:.1f} MiB for the largest process")
EOF
    let_in
    local start end
    check "the panel can ask it over SSH" as_panel database answers
    start=$(date +%s%3N)
    for _ in {1..10}; do as_panel database answers >/dev/null || true; done
    end=$(date +%s%3N)
    echo "       $(((end - start) / 10)) ms with a new SSH connection from this server to itself"
    let_out
}

leaves_no_trace() {
    local since before
    # The script itself has just used runuser: a whole second later its own lines no longer count.
    sleep 1.1
    journalctl --sync
    since=$(date +%s)
    before=$(ask)
    for _ in {1..10}; do ask >/dev/null; done
    sleep 1
    journalctl --sync
    check "11 questions leave no line in the journal of $name" \
        is "$(journalctl -q --since="@$since" -u "$unit" -o cat | wc -l)" 0
    check "nor a line about a session" \
        is "$(journalctl -q --since="@$since" -t setpriv -t runuser -t su -o cat | wc -l)" 0
    check "it says how long the server runs" matches "$before" '"uptime":[0-9]+'
}

stopped() {
    echo "== $name is stopped"
    systemctl stop "$unit"
    check "it does not answer" silent
    check "systemd says that it stopped" state_is stopped
    check "and since when" matches "$(said since)" '^[0-9]{10}$'
    check "nobody works on the server" matches "$(ask)" '"busy":false'
    flock --no-fork /run/sokmo-agent.lock sleep 20 &
    echo $! >"$work/lock.holder"
    sleep 0.5
    check "while Sokmo changes the server, it says so" matches "$(ask)" '"busy":true'
    kill "$(<"$work/lock.holder")" 2>/dev/null || true
    wait 2>/dev/null || true
    rm -f "$work/lock.holder"
    check "it starts" is "$(begin | of answers)" True
    check "and answers" answers
    check "a second start changes nothing" is "$(main_pid) $(begin | of answers)" "$(main_pid) True"
}

killed() {
    echo "== $name is killed"
    local start
    # It says that it failed, though it killed.
    systemctl kill --kill-whom=all --signal=KILL "$unit" 2>/dev/null || true
    sleep 0.3
    if silent; then
        echo "       it was away, and systemd says: $(said state)"
    else
        echo "       systemd had it back before the question"
    fi
    start=$SECONDS
    check "it starts, and repairs its data" is "$(begin | of answers)" True
    echo "       after $((SECONDS - start)) s"
    check "and answers" answers
}

frozen() {
    echo "== $name runs, but it is frozen"
    local pid start
    wait_for 60 has_a_process || { check "systemd knows its process" false; return 0; }
    pid=$(main_pid)
    echo "$pid" >"$work/frozen"
    kill -STOP "$pid"
    start=$SECONDS
    check "it does not answer" silent
    check "the question ends by itself" within $((SECONDS - start)) 7
    check "systemd says that it runs" state_is running
    kill -CONT "$pid"
    rm -f "$work/frozen"
    check "it answers again" wait_for 20 answers
}

no_connection_left() {
    echo "== Every connection of $name is in use"
    local most pid
    if [[ $kind == postgresql ]]; then
        most=$(runuser -u postgres -- psql -XAtc 'SHOW max_connections')
        # Each one costs memory: a server for many sites has too many of them for this.
        if ((most > 200)); then
            echo "       left out: it takes $most connections"
            return 0
        fi
        (
            for ((i = 0; i < most; i++)); do
                runuser -u postgres -- psql -Xqc 'SELECT pg_sleep(25)' >/dev/null 2>&1 &
            done
            wait
        ) &
        pid=$!
        sleep 8
        check "a login is refused" refused
    else
        "$client" --no-defaults --protocol=socket --user=root -BNe 'SELECT @@max_connections' >"$work/connections"
        "$client" --no-defaults --protocol=socket --user=root -e 'SET GLOBAL max_connections = 1'
        # One more than the limit: there is a place for the administrator. MariaDB takes no limit below 10.
        most=$("$client" --no-defaults --protocol=socket --user=root -BNe 'SELECT @@max_connections')
        for ((i = 0; i <= most; i++)); do
            "$client" --no-defaults --protocol=socket --user=root -e 'SELECT SLEEP(15)' >/dev/null 2>&1 &
        done
        pid=$!
        sleep 1
        check "a login is refused" refused
    fi
    check "it still counts as answering" answers
    wait "$pid" 2>/dev/null || true
    if [[ $kind != postgresql ]]; then
        sleep 1
        "$client" --no-defaults --protocol=socket --user=root -e "SET GLOBAL max_connections = $(<"$work/connections")"
        rm -f "$work/connections"
    fi
    check "and logins work again" wait_for 40 login
}
login() {
    if [[ $kind == postgresql ]]; then
        runuser -u postgres -- psql -XAtc 'SELECT 1'
    else
        "$client" --no-defaults --protocol=socket --user=root -e 'SELECT 1'
    fi
}
refused() { matches "$(login 2>&1 || true)" 'too many clients|remaining connection slots|Too many connections'; }

# The program gets a small disk with a copy of its data, and then not one byte is free on it.
# PostgreSQL does not start on a full disk. The others do, so theirs is one that turned read-only, as
# Linux does after an error of the disk.
bad_disk() {
    local answer size free why='No space left'
    if [[ $kind != postgresql ]]; then why="Read-only file system|must be writable|not writable|errno: 30"; fi
    echo "== The disk of $name is $([[ $kind == postgresql ]] && echo full || echo read-only)"
    systemctl stop "$unit"
    size=$(($(du -sm "$data" | cut -f1) * 5 / 4 + 64))
    free=$(df -m --output=avail "$work" | tail -1)
    if ((free < size + 1024)); then
        echo "       left out: a copy of the data needs $size MB, and only $free MB is free"
        check "it starts again" is "$(begin | of answers)" True
        return 0
    fi
    mkdir -p "$work/full"
    truncate -s "${size}M" "$work/disk"
    mkfs.ext4 -q -m 0 "$work/disk"
    mount -o loop "$work/disk" "$work/full"
    cp -a "$data" "$work/full/copy"
    if [[ $kind != postgresql ]]; then
        mount -o remount,ro "$work/full"
    else
        dd if=/dev/zero of="$work/full/filler" bs=4k status=none 2>/dev/null || true
    fi
    printf '%s\n%s\n' "$data" "$unit" >"$work/covered"
    mount --bind "$work/full/copy" "$data"
    answer=$(begin)
    check "it does not start" is "$(of answers <<<"$answer")" False
    check "the last words of its log come back" matches "$(of log <<<"$answer")" '.'
    check "and they name the disk" matches "$(of log <<<"$answer")" "$why"
    of log <<<"$answer" | cut -c1-160 | sed 's/^/       | /'
    check "it does not answer" silent
    uncover
    check "with its own disk it starts" is "$(begin | of answers)" True
    check "and answers" answers
}
uncover() {
    systemctl stop "$unit" || true
    unlay "$data"
    umount "$work/full"
    rm -f "$work/covered" "$work/disk"
}
# Only the copy goes away. Data that has a disk of its own stays mounted.
unlay() { # <folder>
    if [[ $(findmnt -no SOURCE --mountpoint "$1" | tail -1) == /dev/loop*'[/copy]' ]]; then umount "$1"; fi
}

all() {
    local programs program
    programs=$(kinds)
    [[ -n $programs ]] || { echo "This server has no database program." >&2; exit 1; }
    mkdir -p "$work"
    trap put_back EXIT
    : >"$work/units"
    for program in $programs; do
        choose "$program"
        echo "$unit" >>"$work/units"
    done
    cost
    for program in $programs; do
        choose "$program"
        echo "== $name runs"
        check "it answers" answers
        check "then systemd is not asked" is "$(said state)" None
        leaves_no_trace
        stopped
        killed
        frozen
        no_connection_left
        bad_disk
    done
    put_back
    echo "== At the end"
    for program in $programs; do
        choose "$program"
        check "$name answers" wait_for 60 answers
    done
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case ${1:-} in
all) all ;;
cost)
    mkdir -p "$work"
    trap put_back EXIT
    cost
    ;;
clean)
    put_back
    rm -rf "$work"
    ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
