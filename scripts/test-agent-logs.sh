#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about `log <name> …`: that the fixed filters find the
# lines of the web server, PostgreSQL, Ubuntu and the agent in a real journal, that the noise stays out,
# and that a follow leaves nothing behind. It writes test lines to the journal and restarts nothing but
# the web server's configuration, so run it only on a server you can throw away. Needs root, Ubuntu 24.04
# or 26.04 set up by the panel (the login sokmo may use the agent with sudo), and the sokmo-agent to test
# at /usr/sbin/sokmo-agent after `sokmo-agent configure`. How a follow goes on after a cut, a cleaned
# journal or a reboot is the same code as for sites: see test-agent-follow.sh.
#
#   test-agent-logs.sh all      every check, about 1 minute
#   test-agent-logs.sh clean    remove the files of the checks
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
work=/var/tmp/sokmo-logs
keys=/etc/ssh/sokmo/authorized_keys/sokmo
mark="check-$$-$RANDOM"
failures=0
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
        sleep 0.2
    done
    return 1
}
not() { ! "$@"; }

# What the panel would show of a log: "<priority> <program>: <message>".
lines() { # <log>
    journalctl --sync
    "$agent" log "$1" 2000 json </dev/null | python3 -c 'import json, sys
for line in sys.stdin:
    if not line.startswith("{"):
        print(line.strip())
        continue
    entry = json.loads(line)
    message = entry.get("MESSAGE")
    if isinstance(message, list):
        message = bytes(message).decode(errors="replace")
    print(entry.get("PRIORITY"), str(entry.get("SYSLOG_IDENTIFIER")) + ":", json.dumps(message, ensure_ascii=False))'
}
has() { grep -qE -- "$2" <<<"$(lines "$1")"; }      # <log> <pattern>
count() { lines "$1" | grep -cE -- "$2" || true; } # <log> <pattern>
refuses() { ! "$agent" log "$@" </dev/null; }
followers() { pgrep -fc '^/usr/bin/journalctl .*--follow' || true; }
nothing_left() { [[ $(followers) == 0 ]] && ! pgrep -f "^$agent log"; }
needs() { ! grep -qs "$1" /var/lib/sokmo/role.json; } # <role that this server must not have>

as_panel() { # <command…>, over SSH as sokmo, with sudo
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

only_fixed_logs() {
    echo "Only the fixed logs"
    check "a unit is not a log" refuses ssh.service 10 json
    check "nor is a path" refuses ../system 10 json
    check "an option is not a number of lines" refuses system --file=/etc/shadow json
    check "an option is not a cursor" refuses system 10 follow --file=/etc/shadow
    check "another format is refused" refuses system 10 short
}

web_server() {
    local unit=caddy.service
    grep -qs nginx /var/lib/sokmo/web_server.json && unit=nginx.service
    echo "The web server ($unit)"
    if ! needs '"database"'; then
        check "a server without one says so" has web-server '^not-found$'
        return 0
    fi
    systemctl reload "$unit"
    sleep 1
    check "it has lines" has web-server '^[0-7] '
    check "also what systemd says about it" has web-server ' systemd: .*(Reload|reload)'
    check "and none of another program" not has web-server '^[0-7] (sshd|postgres|kernel):'
    # Caddy itself asks sudo to trust its local certificates. That is a line of the web server.
    check "and none of what Sokmo does with sudo" not has web-server '^[0-7] sudo: .*sokmo'
}

system() {
    echo "The system"
    echo "<3>sokmo-check: $mark kernel error" >/dev/kmsg
    echo "<4>sokmo-check: $mark kernel warning" >/dev/kmsg
    systemd-run -q --wait --unit "sokmo-$mark-bad" /bin/false || true
    systemctl reset-failed "sokmo-$mark-bad" 2>/dev/null || true
    systemd-run -q --wait --unit "sokmo-$mark-good" /bin/true
    sleep 1
    check "an error of the kernel is there" has system "$mark kernel error"
    check "a warning of the kernel is not, as each blocked packet is one" not has system "$mark kernel warning"
    check "a service that failed is there" has system "sokmo-$mark-bad.service: Failed"
    check "a service that just ran is not" not has system "sokmo-$mark-good"
    as_panel version >/dev/null || true
    check "a sign-in of the panel is not" not has system 'Accepted publickey'
    check "nor is a line of a site or the panel" not has system '(-web|-worker|-scheduler|sokmo):'
}

agent_log() {
    echo "The agent"
    check "the panel can use the agent" as_panel version
    sleep 1
    check "what the panel asked for is there" has agent ' sudo: .*COMMAND=.*sokmo-agent version'
    setsid --wait sudo -n /bin/echo "$mark" >/dev/null || true
    sleep 1
    check "a command of somebody else is not" not has agent "$mark"
}

postgresql() {
    echo "PostgreSQL"
    if [[ $(systemctl show -p LoadState --value postgresql.service) != loaded ]]; then
        check "a server without it says so" has postgresql '^not-found$'
        return 0
    fi
    if grep -q '"app"' /var/lib/sokmo/role.json 2>/dev/null; then
        echo "       Skipped: Sokmo does not set up PostgreSQL on a server for apps only."
        return 0
    fi
    local sql=(runuser -u postgres -- psql -X -q)
    check "it writes to the journal and to its file" \
        test "$(cd / && "${sql[@]}" -Atc 'show log_destination')" = 'stderr,syslog'
    (cd / && "${sql[@]}" -c "select '$mark'::int" >/dev/null 2>&1) || true
    (cd / && "${sql[@]}" -c "select pg_sleep(0.7),
        '$mark slow'" >/dev/null 2>&1) || true
    sleep 1
    check "an error is there, as a warning of the journal" has postgresql "^4 postgres: .*ERROR: .*$mark"
    check "a slow query of two lines is one entry" \
        test "$(count postgresql "^6 postgres: .*duration: .*pg_sleep.*\\\\n.*$mark slow")" = 1
    check "the file still has it" grep -rqs "$mark" /var/log/postgresql
    check "and nothing of the server's other programs" not has postgresql '^[0-7] (sudo|sshd|kernel|caddy|nginx):'
}

following() {
    echo "Following"
    rm -f "$work/in"
    mkfifo "$work/in"
    ssh -i "$work/key" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o LogLevel=ERROR sokmo@127.0.0.1 "sudo -n $agent log system 200 follow" <"$work/in" >"$work/out" 2>"$work/err" &
    exec 8>"$work/in"
    check "it follows over SSH" wait_for 10 grep -qx following "$work/out"
    echo "<3>sokmo-check: $mark while following" >/dev/kmsg
    check "a new line arrives" wait_for 5 grep -q "$mark while following" "$work/out"
    exec 8>&-
    check "nothing stays after the panel closed the input" wait_for 5 nothing_left
}

all() {
    mkdir -p "$work"
    trap let_out EXIT
    let_in
    check "nothing follows a log at the start" nothing_left
    only_fixed_logs
    web_server
    system
    agent_log
    postgresql
    following
    let_out
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case ${1:-} in
all) all ;;
clean)
    let_out
    rm -rf "$work"
    ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
