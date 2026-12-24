#!/usr/bin/env bash
# Proves on a real server what the unit tests of `updates check` cannot: that apt's hook and the timer
# start it, that dpkg and systemd are read right, and that the record names what happened. It makes ten
# small sites and its own packages:
#
#   - a harmless package that gets a new version is one record, and all ten sites answered;
#   - a package whose update stops the web server is one record with its name and both versions, with
#     the sites and the web server in it;
#   - a site that was stopped before does not count;
#   - a real update of Nginx from its official source, with one site that breaks because of it, one that
#     was down before and one that is being deployed;
#   - after a restart of the server, a service made to fail is named.
#
# Run it only on a server or a container with systemd that you can throw away. Needs root, python3,
# Ubuntu 24.04 or 26.04 set up by Sokmo with Caddy or Nginx for apps (the group sokmo-sites, and "app" or
# "app_database" in /var/lib/sokmo/role.json) and no sites. With Nginx, test-authority.sh beside this script makes
# the certificates. It uses its own build of the agent, and puts the server's own back at the end:
#
#   cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-agent
#
#   test-agent-changes.sh updates <new agent>   the packages, about 5 minutes. Leaves the sites for the next step
#   test-agent-changes.sh real                  a real update of Nginx. Only on a server with Nginx
#   test-agent-changes.sh prepare               makes a service that fails at the next start. Then restart the server
#   test-agent-changes.sh restarted             4 minutes after the restart at the earliest
#   test-agent-changes.sh cost                  time and processor time of a check, with 10 and with 100 sites
#   test-agent-changes.sh clean                 put everything back, also after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
work=/var/tmp/sokmo-changestest
state=/var/lib/sokmo/changes.json
here=$(cd "$(dirname "$0")" && pwd)
web=caddy
web_field=''
if grep -qs nginx /var/lib/sokmo/web_server.json; then
    web=nginx
    web_field=',"web_server":"nginx"'
fi
failures=0
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l LC_ALL=C.UTF-8

usage() {
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
}
[[ $(uname) == Linux && $EUID == 0 ]] || { echo "Run as root on a server you can throw away." >&2; exit 1; }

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
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 1
    done
    return 1
}
ends() {
    echo
    echo "$failures failed."
    ((failures == 0))
}

# The agent's answer, as the panel reads it

ask() { # <expression>: about `c`, the changes, and `last`, the newest record
    "$agent" updates status </dev/null | python3 -c 'import json, sys
c = json.load(sys.stdin)["changes"]
last = c["records"][-1] if c["records"] else {}
print(eval(sys.argv[1]))' "$1"
}
show() { ask 'json.dumps(last, indent=2)' | sed 's/^/       /'; }

# Ten sites: 1 to 10, each a small program that answers on its own port. One that has a file `needs`
# works only with the Nginx of that inode.

spec() { # <site>
    printf '{"id":%s,"user":"changes%s","database":"changes%s_db","owner":"owner-%s","slug":"changes%s","domain":"changes%s.internal","aliases":[],"www_redirect":false,"port":%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$1" "$1" "$1" "$1" "$1" "$((8100 + $1))" "$web_field"
}
app() { # <port>
    cat <<PYTHON
#!/usr/bin/python3
import os, signal, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
# The queue worker and the scheduler run the same program, with arguments.
if sys.argv[1:] == ["schedule:run"]:
    sys.exit()
if sys.argv[1:]:
    signal.pause()
needs = os.path.join(os.path.dirname(os.path.realpath(__file__)), "needs")
def must_fit():
    if os.path.exists(needs) and open(needs).read().strip() != str(os.stat("/usr/sbin/nginx").st_ino):
        os._exit(1)
must_fit()
class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        must_fit()
        self.send_response(200)
        self.send_header("content-length", "4")
        self.end_headers()
        self.wfile.write(b"fine")
    def log_message(self, *_):
        pass
ThreadingHTTPServer(("127.0.0.1", $1), Site).serve_forever()
PYTHON
}
make_site() { # <site>
    local user=changes$1 release=/home/changes$1/changes$1/releases/one
    spec "$1" | "$agent" site apply 2>>"$work/sites.log"
    runuser -u "$user" -- mkdir -p "$release"
    app "$((8100 + $1))" >"$work/app"
    install -m 750 -o "$user" -g "$(id -gn "$user")" "$work/app" "$release/app"
    runuser -u "$user" -- ln -sfn "$release" "/home/$user/$user/current"
    "$agent" unit "$1" start web </dev/null
}
visitor() { # <site>
    [[ $(curl -sk -m 10 -o /dev/null -w '%{http_code}' --resolve "changes$1.internal:443:127.0.0.1" "https://changes$1.internal/up") == 200 ]]
}
visitors() {
    local id
    for id in {1..10}; do visitor "$id" || return 1; done
}

# Packages of our own

package() { # <name> <version> [what its postinst does]
    local folder=$work/$1-$2
    mkdir -p "$folder/DEBIAN" "$folder/usr/share/$1"
    echo "$2" >"$folder/usr/share/$1/version"
    printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: Test <test@example.com>\nDescription: made up for a test\n' \
        "$1" "$2" >"$folder/DEBIAN/control"
    if [[ -n ${3:-} ]]; then
        printf '#!/bin/sh\nset -e\n%s\n' "$3" >"$folder/DEBIAN/postinst"
        chmod 755 "$folder/DEBIAN/postinst"
    fi
    dpkg-deb --root-owner-group --build "$folder" "$work/$1-$2.deb" >/dev/null
}
by_itself() { # <file>: as apt's daily work does it, which holds this lock
    # shellcheck disable=SC2016
    flock /var/lib/apt/daily_lock sh -c 'apt-get install -yq "$1" </dev/null >"$2" 2>&1; sleep 5' sh "$1" "$work/apt.log"
}
settled() { # <records>
    [[ $(ask 'len(c["records"]) if not c["checking"] else -1') == "$1" ]]
}
# Ten minutes later, a change is a new record. Nobody waits for that here.
later() {
    python3 -c 'import json, sys
state = json.load(open(sys.argv[1]))
for record in state["records"]:
    for time in ("at", "checked_at"):
        record[time] -= 1200
json.dump(state, open(sys.argv[1], "w"))' "$state"
}

put_back() {
    local id
    systemctl disable --now sokmo-changestest.service >/dev/null 2>&1 || true
    rm -f "$units/sokmo-changestest.service"
    systemctl daemon-reload
    systemctl reset-failed sokmo-changestest.service 2>/dev/null || true
    dpkg --purge sokmotest-harmless sokmotest-breaker >/dev/null 2>&1 || true
    systemctl start "$web" || true
    rm -f /var/lib/sokmo/sites/8.deploying
    for id in {100..1}; do
        if [[ -e /var/lib/sokmo/sites/$id.json || -e /var/lib/sokmo/sites/$id.creating ]]; then
            "$agent" site remove "$id" </dev/null >/dev/null 2>&1 || echo "Could not remove site $id." >&2
        fi
    done
    if [[ -e /var/lib/sokmo-test-authority ]]; then "$here/test-authority.sh" stop; fi
    if [[ -e $work/agent ]]; then
        systemctl disable --now sokmo-changes.timer >/dev/null 2>&1 || true
        systemctl stop sokmo-changes.service 2>/dev/null || true
        rm -f "$units/sokmo-changes.timer" "$units/sokmo-changes.service" "$state"
        systemctl daemon-reload
        install -m 755 "$work/agent" "$agent.new"
        mv -f "$agent.new" "$agent"
        "$agent" configure </dev/null || echo "The old agent could not configure the server." >&2
    fi
    rm -rf "$work"
}

updates() {
    local new=${1:-} id before
    [[ -x $new ]] || { echo "Name the new agent: $0 updates <new agent>" >&2; exit 1; }
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    if [[ -e $work ]]; then
        echo "An earlier run is still here. Run '$0 clean' first." >&2
        exit 1
    fi
    mkdir -p "$work"
    chmod 755 "$work"
    cp -a "$agent" "$work/agent"
    install -m 755 "$new" "$agent.new"
    mv -f "$agent.new" "$agent"
    package sokmotest-harmless 1.0-1
    package sokmotest-harmless 1.1-1
    package sokmotest-breaker 2.0-1
    package sokmotest-breaker 2.1-1 "systemctl stop $web"
    dpkg -i "$work/sokmotest-harmless-1.0-1.deb" "$work/sokmotest-breaker-2.0-1.deb" >/dev/null
    if [[ $web == nginx ]]; then "$here/test-authority.sh" start changes{1..10}.internal; fi
    for id in {1..10}; do make_site "$id"; done
    check "visitors reach all ten sites" wait_for 60 visitors

    echo "== The first look"
    check "configure ends well" "$agent" configure
    check "the timer waits" systemctl is-active sokmo-changes.timer
    check "also after a restart of the server" systemctl is-enabled sokmo-changes.timer
    # The hook of the packages above may be at work.
    sleep 5
    rm -f "$state"
    check "a check ends well" "$agent" updates check
    check "it found nothing to tell" settled 0
    same "it knows ten sites that answer" \
        "$(python3 -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["calm"]["sites"]))' "$state")" 10

    echo "== A harmless update"
    by_itself "$work/sokmotest-harmless-1.1-1.deb"
    check "apt's hook wrote one record" wait_for 90 settled 1
    show
    same "it has the name and both versions" \
        "$(ask '[(p["source"], p["from"], p["to"]) for p in last["programs"]]')" "[('sokmotest-harmless', '1.0-1', '1.1-1')]"
    same "all ten sites answered" "$(ask '(last["sites"], last["stopped"], last["services"])')" "(10, [], [])"
    same "nobody started it" "$(ask 'last["automatic"]')" True

    echo "== An update that stops the web server"
    later
    # A site that was down before does not count.
    "$agent" unit 10 stop web </dev/null
    "$agent" updates check
    before=$SECONDS
    by_itself "$work/sokmotest-breaker-2.1-1.deb"
    check "apt's hook wrote a second record" wait_for 120 settled 2
    echo "       after $((SECONDS - before)) seconds"
    show
    same "it has the name and both versions" \
        "$(ask '[(p["source"], p["from"], p["to"]) for p in last["programs"]]')" "[('sokmotest-breaker', '2.0-1', '2.1-1')]"
    same "nobody reaches the nine others" "$(ask 'sorted(last["stopped"])')" "[1, 2, 3, 4, 5, 6, 7, 8, 9]"
    same "the web server is named" "$(ask 'last["services"][0]["unit"]')" "$web.service"

    echo "== Later"
    systemctl start "$web"
    "$agent" unit 10 start web </dev/null
    check "visitors are back" wait_for 60 visitors
    "$agent" updates check
    same "a quiet check adds nothing" "$(ask 'len(c["records"])')" 2
    ends
}

nightly() { # what the server does by itself each day
    rm -f /var/lib/apt/periodic/upgrade-stamp
    systemctl start apt-daily-upgrade.service
}
older() {
    apt-get -q install -y --allow-downgrades "nginx=$old" "nginx-module-njs=$module" </dev/null >"$work/apt.log" 2>&1
    systemctl restart nginx
    check "visitors reach all ten sites" wait_for 60 visitors
    # The hook of this step may be at work.
    sleep 30
}
real() {
    local new old module needs before
    [[ -e $work/agent ]] || { echo "Run '$0 updates <new agent>' first." >&2; exit 1; }
    [[ $web == nginx ]] || { echo "This part needs a server with Nginx." >&2; exit 1; }
    apt-get -q update >/dev/null
    new=$(apt-cache madison nginx | awk '/nginx.org/ { print $3; exit }')
    old=$(apt-cache madison nginx | awk -v new="${new%-*}" '/nginx.org/ && index($3, new "-") != 1 { print $3; exit }')
    module=$(apt-cache madison nginx-module-njs | awk -v old="${old%-*}+" 'index($3, old) == 1 { print $3; exit }')
    echo "== Nginx $old, from nginx.org"
    older
    needs=/home/changes7/changes7/current/needs
    stat -c %i /usr/sbin/nginx >"$needs"
    chmod 644 "$needs"
    "$agent" unit 7 restart web </dev/null
    check "the site that needs this Nginx answers" wait_for 30 visitor 7
    "$agent" unit 9 stop web </dev/null
    rm -f "$state"
    "$agent" updates check
    # A deploy says how long its next step may take. Its site is silent meanwhile.
    echo $(($(date +%s) + 900)) >/var/lib/sokmo/sites/8.deploying
    "$agent" unit 8 stop web </dev/null

    echo "== The server updates it by itself"
    before=$(date +%s)
    nightly
    same "the newest Nginx is there" "$(dpkg-query -W -f '${Version}' nginx)" "$new"
    check "apt's hook wrote one record" wait_for 120 settled 1
    echo "       $(ask 'last["checked_at"]' | awk -v before="$before" '{ print $1 - before }') seconds after the update began"
    show
    same "Nginx is named, with both versions" \
        "$(ask '[(p["source"], p["from"], p["to"]) for p in last["programs"] if p["source"] == "nginx"]')" "[('nginx', '$old', '$new')]"
    same "only the site that broke is in it, and not the one being deployed" "$(ask 'last["stopped"]')" "[7]"
    same "8 sites were judged" "$(ask 'last["sites"]')" 8
    same "every service came back" "$(ask 'last["services"]')" "[]"
    same "nobody started it" "$(ask 'last["automatic"]')" True

    rm -f "$needs" /var/lib/sokmo/sites/8.deploying
    "$agent" unit 7 restart web </dev/null
    "$agent" unit 8 start web </dev/null
    "$agent" unit 9 start web </dev/null
    check "visitors are back" wait_for 90 visitors
    "$agent" updates check
    same "a quiet check adds nothing" "$(ask 'len(c["records"])')" 1

    echo "== The same, while the hook of another run waits"
    older
    rm -f "$state"
    "$agent" updates check
    # A dry run calls apt's hooks too, before the daily work begins.
    unattended-upgrade --dry-run >/dev/null 2>&1
    nightly
    check "apt's hook wrote one record" wait_for 120 settled 1
    same "all ten sites answered" "$(ask '(last["sites"], last["stopped"], last["services"])')" "(10, [], [])"
    same "nobody started it" "$(ask 'last["automatic"]')" True
    ends
}

measured() { # <what>: the middle one of 5 checks, with the programs they start
    python3 -c 'import json, resource, subprocess, sys, time
agent, state, changed = sys.argv[1], sys.argv[2], sys.argv[3] == "changed"
runs = []
for _ in range(5):
    if changed:
        now = json.load(open(state))
        now["calm"]["dpkg"], now["records"] = "0", []
        now["calm"]["packages"]["sokmotest-harmless"]["version"] = "1.0-1"
        json.dump(now, open(state, "w"))
    before, start = resource.getrusage(resource.RUSAGE_CHILDREN), time.monotonic()
    subprocess.run([agent, "updates", "check"], check=True)
    took, after = time.monotonic() - start, resource.getrusage(resource.RUSAGE_CHILDREN)
    runs.append((took, after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime))
print("       %s: %.2f s, processor %.2f s" % (sys.argv[4], sorted(r[0] for r in runs)[2], sorted(r[1] for r in runs)[2]))' \
        "$agent" "$state" "$1" "$2"
}
cost() {
    local id
    [[ -e $work/agent ]] || { echo "Run '$0 updates <new agent>' first." >&2; exit 1; }
    measured quiet "10 sites, nothing changed"
    measured changed "10 sites, after an update"
    for id in {11..100}; do make_site "$id" >/dev/null; done
    sleep 20
    "$agent" updates check
    same "100 sites answer" \
        "$(python3 -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["calm"]["sites"]))' "$state")" 100
    measured quiet "100 sites, nothing changed"
    measured changed "100 sites, after an update"
    echo "       the file of the agent: $(stat -c %s "$state") bytes"
    ends
}

prepare() {
    [[ -e $work/agent ]] || { echo "Run '$0 updates <new agent>' first." >&2; exit 1; }
    # It runs now. At the next start the file in /run is gone.
    printf '%s\n' '[Service]' "ExecStart=/bin/sh -c 'test -e /run/sokmo-changestest && exec sleep infinity'" '' \
        '[Install]' 'WantedBy=multi-user.target' >"$units/sokmo-changestest.service"
    touch /run/sokmo-changestest
    systemctl daemon-reload
    systemctl enable --now sokmo-changestest.service
    later
    "$agent" updates check
    ask 'len(c["records"])' >"$work/records"
    echo "Restart the server now, and run '$0 restarted' 4 minutes later."
}

restarted() {
    [[ -e $work/records ]] || { echo "Run '$0 prepare' and restart the server first." >&2; exit 1; }
    check "the timer wrote one record" wait_for 240 settled $(($(<"$work/records") + 1))
    show
    same "it is a restart" "$(ask 'last["restarted"]')" True
    same "it names the service that failed" \
        "$(ask '[s["unit"] for s in last["services"]]')" "['sokmo-changestest.service']"
    same "all ten sites answered" "$(ask '(last["sites"], last["stopped"])')" "(10, [])"
    ends
}

case ${1:-} in
updates) updates "${2:-}" ;;
real) real ;;
prepare) prepare ;;
restarted) restarted ;;
cost) cost ;;
clean) put_back ;;
*) usage ;;
esac
