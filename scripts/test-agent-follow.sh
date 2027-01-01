#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about `journal … follow`: that journalctl gives every
# line once and in order, also after a cut connection, a cleaned journal and a reboot, and that nothing
# stays behind when the panel goes away, in whatever way. It cleans the journal, so run it only on a server
# you can throw away. Needs root, Ubuntu 24.04 or 26.04 set up by the panel (the login sokmo may use the
# agent with sudo), no sites, and the sokmo-agent to test at /usr/sbin/sokmo-agent after
# `sokmo-agent configure`.
#
#   test-agent-follow.sh all              every check except the two below, about 2 minutes
#   test-agent-follow.sh longest          the program ends by itself after its longest time, 31 minutes
#   test-agent-follow.sh before-reboot    write lines and remember the place
#   test-agent-follow.sh after-reboot     go on from there after a reboot
#   test-agent-follow.sh clean            remove the site and the files of the checks
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
work=/var/tmp/sokmo-follow
base=/home/acme/shop
saved=/root/sokmo-follow-before-reboot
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
same() { # <what> <found> <expected>
    check "$1" test "$2" = "$3"
    [[ $2 == "$3" ]] || printf '       found    %.300s\n       expected %.300s\n' "$2" "$3"
}
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.1
    done
    return 1
}

# The site: an app that prints every line it gets.

spec() {
    local web=''
    if grep -qs nginx /var/lib/sokmo/web_server.json; then web=',"web_server":"nginx"'; fi
    printf '{"id":1,"user":"acme","database":"acme_db","owner":"owner-1","slug":"shop","domain":"shop.internal","aliases":[],"www_redirect":false,"port":8101,"binary_name":"app","workers":1,"queues":[]%s}' "$web"
}
as_site() { (cd / && umask 027 && exec runuser -u acme -- "$@"); }
make_site() {
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away, or run clean first." >&2
        exit 1
    fi
    spec | "$agent" site apply >"$work/site.log" 2>&1 || { cat "$work/site.log"; exit 1; }
    as_site mkdir -p "$base/releases/one" "$base/shared"
    as_site mkfifo "$base/shared/lines"
    as_site tee "$base/releases/one/app" >/dev/null <<APP
#!/bin/sh
[ \$# = 0 ] || exec sleep infinity
while :; do cat $base/shared/lines; done
APP
    as_site chmod 750 "$base/releases/one/app"
    as_site ln -sfn "$base/releases/one" "$base/current"
    "$agent" unit 1 restart all </dev/null
}
say() { printf '%s\n' "$@" >"$base/shared/lines"; }

# One follow. Its input is file descriptor 8: closing it is what the end of the connection does.

following=''
follow() { # [cursor]
    rm -f "$work/in"
    mkfifo "$work/in"
    "$agent" journal 1 web 200 follow "$@" <"$work/in" >"$work/out" 2>"$work/err" &
    following=$!
    exec 8>"$work/in"
    wait_for 10 grep -qx following "$work/out"
}
hang_up() { exec 8>&-; }
running() { kill -0 "$following"; }
followers() { pgrep -fc '^/usr/bin/journalctl .*--follow' || true; }
nothing_left() { [[ $(followers) == 0 ]] && ! pgrep -f "^$agent journal"; }
messages() { grep '^{' "$work/out" | python3 -c 'import json, sys
for line in sys.stdin: print(json.loads(line)["MESSAGE"])'; }
numbers() { messages | sed -n 's/^number //p'; }
last_cursor() { grep '^{' "$work/out" | tail -n 1 | python3 -c 'import json, sys; print(json.load(sys.stdin)["__CURSOR"])'; }
printed() { grep -q "\"$1\"" "$work/out"; }

all() {
    mkdir -p "$work"
    make_site
    check "nothing follows a log at the start" nothing_left

    echo "Lines"
    say "first line"
    sleep 1
    follow
    check "the lines from before come first" printed "first line"
    local started now
    started=$(date +%s%3N)
    say "second line"
    check "a new line arrives" wait_for 5 printed "second line"
    now=$(date +%s%3N)
    echo "       after $((now - started)) ms, measured every 100 ms"
    seq -f 'number %.0f' 1 5000 >"$base/shared/lines"
    wait_for 60 printed "number 5000" || true
    same "5,000 fast lines arrive once and in order" "$(numbers | sha256sum)" "$(seq 1 5000 | sha256sum)"
    check "journald did not drop lines of the test" test -z "$(messages | grep -i suppressed || true)"
    started=$SECONDS
    "$agent" unit 1 restart web </dev/null
    check "another command for the site does not wait for the follow" test $((SECONDS - started)) -lt 15

    echo "Going on after a cut"
    say "before the cut"
    wait_for 5 printed "before the cut" || true
    local cursor
    cursor=$(last_cursor)
    hang_up
    check "the program ends with its input" wait_for 5 nothing_left
    say "during the cut 1" "during the cut 2"
    sleep 1
    follow "$cursor"
    say "after the cut"
    wait_for 5 printed "after the cut" || true
    same "every line comes once" "$(messages | grep 'the cut')" $'during the cut 1\nduring the cut 2\nafter the cut'
    cursor=$(last_cursor)
    hang_up
    wait_for 5 nothing_left || true
    follow "$cursor"
    say "after a quiet cut"
    wait_for 5 printed "after a quiet cut" || true
    same "also when nothing was written meanwhile" "$(messages)" "after a quiet cut"
    hang_up
    wait_for 5 nothing_left || true
    seq -f 'many %.0f' 1 2500 >"$base/shared/lines"
    sleep 2
    follow "$cursor"
    same "more than 2,000 missed lines start at the newest" "$(head -n 1 "$work/out")" cursor-behind
    same "with the 200 newest" "$(messages | wc -l)" 200
    hang_up
    wait_for 5 nothing_left || true

    echo "A cleaned journal"
    journalctl --rotate >/dev/null 2>&1
    journalctl --vacuum-time=1s >/dev/null 2>&1
    say "after the cleaning"
    sleep 1
    follow "$cursor"
    same "a cursor that is gone is said" "$(head -n 1 "$work/out")" cursor-gone
    check "and the newest lines come" printed "after the cleaning"
    say "and on"
    check "and new ones" wait_for 5 printed "and on"
    hang_up
    wait_for 5 nothing_left || true

    echo "Nothing stays behind"
    follow
    pkill -KILL -f "^$agent journal" || true
    check "journalctl dies with a killed agent" wait_for 5 nothing_left
    hang_up
    follow
    pkill -KILL -f '^/usr/bin/journalctl .*--follow' || true
    check "the agent ends with a killed journalctl" wait_for 5 nothing_left
    hang_up
    rm -f "$work/in"
    mkfifo "$work/in"
    "$agent" journal 1 web 200 follow <"$work/in" 2>/dev/null | head -n 1 >/dev/null &
    exec 8>"$work/in"
    check "it ends when nobody reads, without a new line" wait_for 5 nothing_left
    hang_up
    over_ssh

    echo "The checks notice what stays behind"
    systemd-run -q --unit sokmo-follow-planted /usr/bin/journalctl --follow -n 0
    sleep 1
    check "a planted journalctl is found" test "$(followers)" = 1
    systemctl stop sokmo-follow-planted
    finish
}

# As the panel does it: over SSH as sokmo, with sudo.
over_ssh() {
    local keys=/etc/ssh/sokmo/authorized_keys/sokmo client
    rm -f "$work/key" "$work/key.pub" "$work/authorized_keys"
    # A server that no panel connected to has no such file.
    if [[ -e $keys ]]; then cp -a "$keys" "$work/authorized_keys"; else install -m 644 /dev/null "$keys"; fi
    ssh-keygen -q -t ed25519 -N '' -f "$work/key" </dev/null >/dev/null
    printf '\n%s\n' "$(cat "$work/key.pub")" >>"$keys"
    connect() {
        rm -f "$work/in"
        mkfifo "$work/in"
        ssh -i "$work/key" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR \
            sokmo@127.0.0.1 "sudo -n $agent journal 1 web 200 follow" <"$work/in" >"$work/out" 2>"$work/err" &
        client=$!
        exec 8>"$work/in"
        wait_for 10 grep -qx following "$work/out"
    }
    check "it follows over SSH" connect
    say "over ssh"
    check "a line comes over SSH" wait_for 5 printed "over ssh"
    kill -KILL "$client"
    check "nothing stays after ssh was killed" wait_for 5 nothing_left
    hang_up
    connect || true
    hang_up
    check "nothing stays after the panel closed the input" wait_for 5 nothing_left
    connect || true
    pkill -KILL -u sokmo -f 'sshd' || true
    check "nothing stays after the server's side of SSH was killed" wait_for 5 nothing_left
    hang_up
    if [[ -e $work/authorized_keys ]]; then cp -a "$work/authorized_keys" "$keys"; else rm -f "$keys"; fi
}

longest() {
    mkdir -p "$work"
    [[ -e /var/lib/sokmo/sites/1.json ]] || make_site
    follow
    local started=$SECONDS
    echo "Waiting for 30 minutes."
    check "it still runs after 29 minutes" sleep 1740
    check "it is still there" running
    check "it ends by itself" wait_for 90 nothing_left
    echo "       after $((SECONDS - started)) seconds"
    hang_up
    finish
}

before_reboot() {
    mkdir -p "$work"
    make_site
    say "before the reboot"
    sleep 1
    follow
    last_cursor >"$saved"
    hang_up
    wait_for 5 nothing_left || true
    say "missed 1" "missed 2"
    sleep 1
    journalctl --sync
    echo "Reboot now, then run: $0 after-reboot"
}
after_reboot() {
    mkdir -p "$work"
    wait_for 60 systemctl -q is-active shop-web.service || true
    say "since the reboot"
    sleep 1
    follow "$(cat "$saved")"
    say "new line"
    wait_for 5 printed "new line" || true
    same "every line of both boots comes once" "$(messages)" $'missed 1\nmissed 2\nsince the reboot\nnew line'
    hang_up
    check "nothing stays behind" wait_for 5 nothing_left
    rm -f "$saved"
    finish
}

finish() {
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}
clean() {
    if [[ -e /var/lib/sokmo/sites/1.json || -e /var/lib/sokmo/sites/1.creating ]]; then
        "$agent" site remove 1 </dev/null 2>/dev/null || true
    fi
    rm -rf "$work"
    rm -f "$saved"
}

case ${1:-} in
all) all ;;
longest) longest ;;
before-reboot) before_reboot ;;
after-reboot) after_reboot ;;
clean) clean ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
