#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about a site that changes its main domain: that
# visitors lose no request, that the new name has its certificate before the change, that the old name
# redirects with its path, that a refused name goes back, and that Undo leaves no trace. The steps are
# those of the panel's job ChangeMainDomain, in the same order: .env, `site apply`, a visit. Run it only
# on a server you can throw away. Needs root, Ubuntu 24.04 or 26.04 with Caddy from
# ops/provision/07-caddy.sh, the login sokmo, the group sokmo-sites, no sites, the sokmo-agent to test at
# /usr/sbin/sokmo-agent after `sokmo-agent configure`, and "app" in /var/lib/sokmo/role.json.
#
# The .env is written by the engine's own command. Build that program with the agent and copy it to
# /usr/local/bin/sokmo-deploy-site:
#
#   cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-agent
#   cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-engine \
#       --example deploy_site
#
#   test-agent-site-domains.sh all                       every check with Caddy's own certificates, 2 minutes
#   test-agent-site-domains.sh all <old> <new> <other>   the same with public certificates: three names whose
#                                                        DNS leads to this server; <new> is not below <old>
#   test-agent-site-domains.sh full                      a change while the disk has room for 0 to 64 blocks: all of
#                                                        it happens or nothing does, about a minute
#   test-agent-site-domains.sh clean                     remove what the checks made
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
deployer=/usr/local/bin/sokmo-deploy-site
work=/var/tmp/sokmo-domains
base=/home/acme/shop
old=${2:-shop.internal}
new=${3:-store.internal}
other=${4:-other.internal}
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
    [[ $2 == "$3" ]] || printf '       found    %s\n       expected %s\n' "$2" "$3"
}
fails() { ! "$@"; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.25
    done
    return 1
}

# The site: 1 shop. Site 2 only tries to take its names.

names() { # <name…>: as a JSON list
    local list
    list=$(printf '"%s",' "$@")
    echo "[${list%,}]"
}
spec() { # <main> <aliases> <redirects>
    local redirects=''
    if [[ $3 != '[]' ]]; then redirects=",\"redirects\":$3"; fi
    printf '{"id":1,"user":"acme","database":"acme_db","owner":"owner-1","slug":"shop","domain":"%s","aliases":%s,"www_redirect":false,"port":8101,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$2" "$redirects"
}
apply() { spec "$@" | "$agent" site apply 2>&1; }
environment() { # <domain in APP_URL>
    spec "$old" '[]' '[]' >"$work/spec"
    chmod 644 "$work/spec"
    printf 'APP_KEY=kept\nAPP_URL=https://%s\n' "$1" |
        (cd / && exec runuser -u sokmo -- "$deployer" write-env "$work/spec") >"$work/env.log" 2>&1
}
as_site() { (cd / && umask 027 && exec runuser -u acme -- "$@"); }
make_site() {
    apply "$old" '[]' '[]' >/dev/null
    as_site mkdir -p "$base/releases/one" "$base/shared"
    as_site tee "$base/releases/one/app" >/dev/null <<'EOF'
#!/usr/bin/python3
"""Answers like Laravel for Rust and Go: only the host in APP_URL and those below it."""
import os
import select
import signal
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

if sys.argv[1:2] == ["queue:work"]:
    signal.pause()
if len(sys.argv) > 1:
    sys.exit(0)
with open(".env") as file:
    values = dict(line.rstrip("\n").split("=", 1) for line in file if "=" in line)
trusted = values["APP_URL"].split("://", 1)[1]


class App(BaseHTTPRequestHandler):
    def do_GET(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        host = self.headers.get("Host", "").split(":")[0]
        known = host == trusted or host.endswith("." + trusted)
        body = f"{trusted} {self.path}".encode()
        self.send_response(200 if known else 400)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_POST = do_GET

    def log_message(self, *_):
        pass


class Server(ThreadingHTTPServer):
    daemon_threads = False
    request_queue_size = 128


server = Server((os.environ["SERVER_HOST"], int(os.environ["SERVER_PORT"])), App)
signal.signal(signal.SIGTERM, lambda *_: threading.Thread(target=server.shutdown).start())
server.serve_forever()
# It stops without a look at connections that already wait, and Caddy never sends a form twice.
server.timeout = 0
while select.select([server], [], [], 0)[0]:
    server.handle_request()
server.server_close()
EOF
    as_site chmod 750 "$base/releases/one/app"
    environment "$old"
    as_site ln -sfn "$base/shared/.env" "$base/releases/one/.env"
    as_site ln -sfn "$base/releases/one" "$base/current"
    "$agent" unit 1 restart all </dev/null
}

get() { # <name> <path> [curl options]
    local host=$1 path=$2 trust=()
    shift 2
    if [[ $old == *.internal ]]; then trust=(-k); fi
    curl -s "${trust[@]}" -m 30 --resolve "$old:443:127.0.0.1" --resolve "$new:443:127.0.0.1" \
        --resolve "$other:443:127.0.0.1" "$@" "https://$host$path"
}
code() { get "$@" -o /dev/null -w '%{http_code}' || true; }
visit() { # Caddy itself refuses about one connection in 80 reloads. Nothing was sent, so a browser tries again.
    local answer status=0
    answer=$(get "$@" -o /dev/null -w '%{http_code}') || status=$?
    if ((status == 7)); then
        echo >>"$work/refused"
        answer=$(code "$@")
    fi
    echo "$answer $(date +%s%3N)"
}
up() { [[ $(code "$1" /up) == 200 ]]; }
answers() { [[ $(code "$1" /up) != 000 ]]; }
goes_to() { get "$1" '/a/b?c=1&d=2' -o /dev/null -w '%{http_code} %{redirect_url}'; }
header() { get "$1" / -o /dev/null -D - | tr -d '\r' | sed -nE "s/^$2: //Ip"; }
caddy_file() { cat /etc/caddy/sites/shop.caddy; }

# Visitors: 8 of them on the old name, following redirects, half of them sending forms.

load_start() {
    local n
    : >"$work/go"
    : >"$work/refused"
    rm -f "$work"/load.*
    for n in 1 2 3 4 5 6 7 8; do
        while [[ -e $work/go ]]; do
            if ((n % 2)); then
                visit "$old" /visit -L
            else
                # A form is not sent again to another name: the redirect is its answer.
                visit "$old" /visit -d "a=$n"
            fi
        done >"$work/load.$n" 2>/dev/null &
    done
    sleep 1
}
load_stop() { # sets $lost, and $refused with $window: the answers of an app that does not know its new name yet
    sleep 1
    rm -f "$work/go"
    # Not in a subshell, where the visitors would not be its children.
    wait
    cat "$work"/load.* >"$work/answers"
    lost=$(grep -vcE '^(200|301|400) ' "$work/answers" || true)
    refused=$(grep -c '^400 ' "$work/answers" || true)
    window=$(awk '$1 == 400 { if (!from || $2 < from) from = $2; if ($2 > to) to = $2 } END { print to - from }' "$work/answers")
    echo "       $(wc -l <"$work/answers") requests, $refused answered 400 within $window ms, $(wc -l <"$work/refused") connected at the second try"
    if ((lost)); then
        echo "       lost: $(grep -vE '^(200|301|400) ' "$work/answers" | cut -d' ' -f1 | sort | uniq -c | xargs)"
    fi
}
nothing_lost() {
    # A slow server answers less often, and has lost nothing.
    check "there were enough requests to tell" test "$(wc -l <"$work/answers")" -gt 50
    same "no request was lost" "$lost" 0
}

change() { # <main> <aliases> <redirects> <domain in APP_URL>: as ChangeMainDomain does it
    environment "$4"
    apply "$1" "$2" "$3" >/dev/null
    wait_for 30 up "$1"
}

clean() {
    local id
    rm -f "$work/go"
    for id in 2 1; do
        if [[ -e /var/lib/sokmo/sites/$id.json || -e /var/lib/sokmo/sites/$id.creating ]]; then
            "$agent" site remove "$id" </dev/null 2>/dev/null || true
        fi
    done
    rm -rf "$work"
}

state() { # every file of the site that the agent writes
    sha256sum /var/lib/sokmo/sites/1.json /etc/caddy/sites/shop.caddy /etc/systemd/system/shop-* 2>/dev/null
}
fill() { # <blocks of 4 KiB that stay free>
    local free
    if (($1)); then dd if=/dev/zero of=/var/tmp/sokmo-domains-spare bs=4096 count="$1" status=none; sync; fi
    free=$(stat -f -c %f /)
    until fallocate -l $((free * 4096)) /var/tmp/sokmo-domains-fill 2>/dev/null; do free=$((free - 2048)); done
    dd if=/dev/zero of=/var/tmp/sokmo-domains-fill-2 bs=4096 status=none 2>/dev/null || true
    sync
    rm -f /var/tmp/sokmo-domains-spare
    sync
}
room() { rm -f /var/tmp/sokmo-domains-fill /var/tmp/sokmo-domains-fill-2 /var/tmp/sokmo-domains-spare; sync; }
full() {
    local blocks before after answer free worked=0 stayed=0
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    trap 'room; clean' EXIT
    mkdir -p "$work"; chmod 755 "$work"
    make_site
    check "the site answers on $old" wait_for 120 up "$old"
    # Once, so that Caddy has both certificates and the later changes need none.
    apply "$old" '[]' "$(names "$new")" >/dev/null
    check "$new gets its certificate" wait_for 120 answers "$new"
    for blocks in 0 1 2 3 4 5 6 8 10 12 16 24 32 64; do
        before=$(state)
        fill "$blocks"
        answer=0
        spec "$new" '[]' "$(names "$old")" | timeout 100 "$agent" site apply >/run/sokmo-domains.log 2>&1 || answer=$?
        free=$(stat -f -c %f /)
        room
        after=$(state)
        echo "       $blocks blocks: exit $answer, $free free afterwards, $(tail -c 220 /run/sokmo-domains.log | tr '\n' ' ')"
        if ((answer)); then
            stayed=$((stayed + 1))
            same "$blocks: every file is as before" "$after" "$before"
            check "$blocks: $old still answers" wait_for 20 up "$old"
            same "$blocks: and $new still leads there" "$(goes_to "$new")" "301 https://$old/a/b?c=1&d=2"
            same "$blocks: no unfinished file is left" "$(find /var/lib/sokmo/sites /etc/caddy /etc/systemd/system -newer "$work/spec" \( -name '*.new' -o -name '*.tmp' -o -name '*.old' -o -name '.*' \) -type f)" ''
        else
            worked=$((worked + 1))
            check "$blocks: $new is the main domain" wait_for 20 answers "$new"
            apply "$old" '[]' "$(names "$new")" >/dev/null
            check "$blocks: and back" wait_for 20 up "$old"
        fi
    done
    echo "       $stayed stayed as before, $worked worked."
    check "some failed for want of room" test "$stayed" -gt 0
    apply "$new" '[]' "$(names "$old")" >/dev/null
    check "with room the change works" wait_for 20 answers "$new"
    if ((failures)); then echo "$failures checks failed."; exit 1; fi
    echo "Every check passed."
}

all() {
    local before lost refused window pid
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
    trap clean EXIT
    mkdir -p "$work"
    chmod 755 "$work"
    make_site
    check "the site answers on $old" wait_for 120 up "$old"
    before=$(caddy_file)

    echo "Add a domain"
    load_start
    apply "$old" '[]' "$(names "$new")" >/dev/null
    check "$new gets its certificate" wait_for 120 answers "$new"
    load_stop
    nothing_lost
    same "nobody was refused" "$refused" 0
    same "$new redirects, with its path and query" "$(goes_to "$new")" "301 https://$old/a/b?c=1&d=2"
    same "and no browser keeps that for good" "$(header "$new" cache-control)" no-cache

    echo "Another site cannot take it"
    spec "$other" '[]' "$(names "$new")" | sed 's/"id":1,/"id":2,/; s/owner-1/owner-2/; s/"slug":"shop"/"slug":"thief"/; s/8101/8102/; s/acme/thief/g' >"$work/thief"
    check "as a domain that redirects" fails "$agent" site apply <"$work/thief"
    check "and nothing of it stays" fails test -e /etc/caddy/sites/thief.caddy

    echo "Make it the main domain, with APP_URL"
    pid=$(systemctl show -p MainPID --value shop-web.service)
    load_start
    check "$new answers as the main domain" change "$new" '[]' "$(names "$old")" "$new"
    load_stop
    nothing_lost
    check "the app refused its new name for less than 5 seconds" test "${window:-0}" -lt 5000
    check "the app restarted" test "$pid" != "$(systemctl show -p MainPID --value shop-web.service)"
    same "the app knows its new address" "$(get "$new" /x)" "$new /x"
    same "$old redirects, with its path and query" "$(goes_to "$old")" "301 https://$new/a/b?c=1&d=2"

    echo "Undo"
    load_start
    check "$old answers as the main domain again" change "$old" '[]' "$(names "$new")" "$old"
    load_stop
    nothing_lost
    same "$new redirects again" "$(goes_to "$new")" "301 https://$old/a/b?c=1&d=2"
    apply "$old" '[]' '[]' >/dev/null
    same "without the other domain, Caddy has the file from before" "$(caddy_file)" "$before"

    echo "A main domain that the app refuses, because APP_URL stayed"
    apply "$old" "$(names "$new")" '[]' >/dev/null
    check "$new serves the site" wait_for 60 answers "$new"
    same "the app refuses it" "$(code "$new" /up)" 400
    apply "$new" '[]' "$(names "$old")" >/dev/null
    check "it stays refused as the main domain" fails wait_for 5 up "$new"
    apply "$old" "$(names "$new")" '[]' >/dev/null
    check "the old configuration works again" wait_for 30 up "$old"

    echo "The checks notice a loss"
    load_start
    "$agent" unit 1 stop web </dev/null
    sleep 33
    "$agent" unit 1 start web </dev/null
    load_stop
    check "a site that is away for 33 seconds loses requests" test "$lost" -gt 0

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "All checks passed."
}

case ${1:-} in
all) all ;;
full) full ;;
clean) clean ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
