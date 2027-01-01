#!/usr/bin/env bash
# Proves on a real server that a site behind a proxy sees the visitor's own address, and that a header which is
# made up and sent straight to the server changes nothing. The proxies and the strangers are addresses in a
# network namespace on the same server, so nothing outside takes part. For Cloudflare, an example network joins
# the server's own copy of the list through the agent, with the same checks as any newer list, and goes again at
# the end. docs/decisions/0032-visitors-behind-a-proxy.md has the design. Run it only on a server you can throw
# away. Needs root, Ubuntu 24.04 or 26.04 with the web server from ops/provision/07-*.sh, the login sokmo, the
# group sokmo-sites, "app" in /var/lib/sokmo/role.json, `sokmo-agent configure` done, no sites, and python3.
# The firewall has to let the test network in. A server that was set up as a database server does not: run
# `ufw allow in on sokmo-cdn0` before, and `ufw delete allow in on sokmo-cdn0` after it.
#
#   test-agent-cdn.sh <agent>          every check, about two minutes. <agent> is the program to test, such as
#                                      /usr/sbin/sokmo-agent
#   test-agent-cdn.sh <agent> clean    remove what the checks made
set -Eeuo pipefail

agent=${1:-}
owner=cdn-test
records=/var/lib/sokmo/sites
state=/var/lib/sokmo/cloudflare.json
work=/var/tmp/sokmo-cdn-test
space=sokmo-cdn
failures=0
export LC_ALL=C.UTF-8

usage() {
    sed -n '/^#   test-agent-cdn/,/^set /{/^#/s/^# *//p;}' "$0" >&2
    exit 2
}
[[ -n $agent ]] || usage
[[ -x $agent ]] || { echo "$agent is not a program." >&2; exit 2; }
[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }

if grep -qs nginx /var/lib/sokmo/web_server.json; then
    server=nginx
    field=',"web_server":"nginx"'
    shared=/etc/nginx/cloudflare.conf
    file() { echo "/etc/nginx/sites/$1.conf"; }
else
    server=caddy
    field=''
    shared=/etc/caddy/cloudflare.caddy
    file() { echo "/etc/caddy/sites/$1.caddy"; }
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

# Everybody who visits, in a network of their own

here4=203.0.113.1      # the server, as visitors reach it
here6=2001:db8:77::1
cloudflare4=203.0.113.9 # stands for Cloudflare once its network is in the list
cloudflare6=2001:db8:77::9
proxy4=10.77.0.2       # the team's own proxies
second4=10.77.0.3
proxy6=fd77::2
stranger4=198.51.100.9
stranger6=2001:db8:99::9

network() {
    ip netns add "$space"
    ip link add sokmo-cdn0 type veth peer name sokmo-cdn1
    ip link set sokmo-cdn1 netns "$space"
    ip addr add "$here4/24" dev sokmo-cdn0
    ip addr add 10.77.0.1/24 dev sokmo-cdn0
    ip addr add 198.51.100.1/24 dev sokmo-cdn0
    ip -6 addr add "$here6/64" dev sokmo-cdn0 nodad
    ip -6 addr add fd77::1/64 dev sokmo-cdn0 nodad
    ip -6 addr add 2001:db8:99::1/64 dev sokmo-cdn0 nodad
    ip link set sokmo-cdn0 up
    ip -n "$space" link set lo up
    ip -n "$space" addr add "$cloudflare4/24" dev sokmo-cdn1
    ip -n "$space" addr add "$proxy4/24" dev sokmo-cdn1
    ip -n "$space" addr add "$second4/24" dev sokmo-cdn1
    ip -n "$space" addr add "$stranger4/24" dev sokmo-cdn1
    ip -n "$space" -6 addr add "$cloudflare6/64" dev sokmo-cdn1 nodad
    ip -n "$space" -6 addr add "$proxy6/64" dev sokmo-cdn1 nodad
    ip -n "$space" -6 addr add "$stranger6/64" dev sokmo-cdn1 nodad
    ip -n "$space" link set sokmo-cdn1 up
}
visit() { # <from> <site> [curl options]: what the app was told about the visitor
    local from=$1 name=$2.internal to
    shift 2
    case $from in *:*) to="[$here6]" ;; *) to=$here4 ;; esac
    ip netns exec "$space" curl -gsk -m 15 --interface "$from" --resolve "$name:443:$to" "$@" "https://$name/who" ||
        echo "curl $?"
}
sees() { # <what> <expected visitor> <from> <site> [curl options]
    local what=$1 visitor=$2 from=$3 name=$4
    shift 4
    same "$what" "$(visit "$from" "$name" "$@")" "$visitor https $name.internal"
}

# Three sites, whose app says who it was told the visitor is

site() { # <1|2|3> <arrival, as JSON, or nothing: then the request does not speak of it>
    local arrival=
    [[ -z ${2:-} ]] || arrival=",\"arrival\":$2"
    printf '{"id":920%s,"user":"cdntest%s","database":"cdntest%s_db","owner":"%s","slug":"cdn%s","domain":"cdn%s.internal","aliases":[],"www_redirect":false,"port":892%s,"binary_name":"app","workers":1,"queues":[]%s%s}' \
        "$1" "$1" "$1" "$owner-$1" "$1" "$1" "$1" "$field" "$arrival" | "$agent" site apply 2>&1
}
as_site() { # <1|2|3> <command…>
    local user=cdntest$1
    shift
    (cd / && umask 027 && exec runuser -u "$user" -- "$@")
}
make_site() { # <1|2|3>
    local base="/home/cdntest$1/cdn$1"
    site "$1" >"$work/site$1.log" || { cat "$work/site$1.log" >&2; return 1; }
    if [[ $server == nginx ]]; then
        # Caddy makes its own certificate for a name that ends in .internal.
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj "/CN=cdn$1.internal" \
            -keyout "$work/key$1" -out "$work/certificate$1" 2>/dev/null
        cat "$work/certificate$1" "$work/key$1" >"$work/both$1"
        install -m 640 -g nginx "$work/both$1" "/etc/nginx/certificates/cdn$1.internal.pem"
    fi
    as_site "$1" mkdir -p "$base/releases/one" "$base/shared"
    as_site "$1" tee "$base/releases/one/app" >/dev/null <<'APP'
#!/usr/bin/python3
import os
import signal
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

if sys.argv[1:2] == ["queue:work"]:
    signal.pause()
if len(sys.argv) > 1:
    sys.exit(0)


class App(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        told = [", ".join(self.headers.get_all(name) or ["-"]) for name in ("X-Forwarded-For", "X-Forwarded-Proto", "Host")]
        body = " ".join(told).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


# `site apply` restarts the app. Like a real one, it first answers everybody whose connection it has.
class Server(ThreadingHTTPServer):
    daemon_threads = False
    request_queue_size = 128
    timeout = 0.05
    waiting = True

    def handle_timeout(self):
        self.waiting = False

    def stop(self, *_):
        self.timeout = 0


server = Server((os.environ["SERVER_HOST"], int(os.environ["SERVER_PORT"])), App)
signal.signal(signal.SIGTERM, server.stop)
while server.waiting or server.timeout:
    server.waiting = True
    server.handle_request()
server.server_close()
APP
    as_site "$1" chmod 750 "$base/releases/one/app"
    as_site "$1" ln -sfn "$base/releases/one" "$base/current"
    "$agent" unit "920$1" restart all </dev/null
}
is_up() { [[ $(visit "$stranger4" "cdn$1") == "$stranger4 https cdn$1.internal" ]]; }

# Cloudflare's networks, as the agent wrote them for the first site that needs them

networks() { grep -v '^#' "$shared" | grep -oE '[0-9a-f.:]+/[0-9]+'; }
list() { # <IPv4 networks> <IPv6 networks>, one on each line
    quoted() { sed '/^$/d;s/.*/"&"/' <<<"$1" | paste -sd, -; }
    printf '{"ipv4":[%s],"ipv6":[%s]}' "$(quoted "$1")" "$(quoted "$2")"
}
give() { list "$1" "$2" | "$agent" cloudflare apply 2>&1; }
files() { sha256sum "$shared" "$(file cdn1)" "$(file cdn2)" "$(file cdn3)"; }

clean() {
    local number
    rm -f "$work/visiting"
    for number in 1 2 3; do
        if grep -qs "\"owner\":\"$owner-$number\"" "$records/920$number.json" "$records/920$number.creating"; then
            "$agent" site remove "920$number" </dev/null >/dev/null 2>&1 || true
        fi
        rm -f "/etc/nginx/certificates/cdn$number.internal.pem"
    done
    if [[ -e $work ]]; then
        # Nothing takes the list in any more, and `all` began on a server without one.
        rm -f "$(file cdn-broken)" "$state" "$shared"
    fi
    ip link del sokmo-cdn0 2>/dev/null || true
    ip netns del "$space" 2>/dev/null || true
    rm -rf "$work"
}

app_is_up() {
    local left=50
    until curl -s -m 1 -o /dev/null http://127.0.0.1:8921/who || ((--left == 0)); do
        sleep 0.1
    done
    sleep 0.8 # Caddy tries again every 500 ms, so a visitor waits a little longer than the app needs
}

all() {
    local cf='CF-Connecting-IP' xff='X-Forwarded-For' visitor=192.0.2.44 visitor6=2001:db8:44::4 made_up=192.0.2.66
    local own ipv4 ipv6 before direct number visits total refused
    local -a answered=(-e '200 0')
    if compgen -G "$records/*.json" >/dev/null || [[ -e $state || -e $shared ]]; then
        echo "This server has sites, or a list of Cloudflare. Use one you can throw away." >&2
        exit 1
    fi
    if grep -q "^$space" <<<"$(ip netns list)" || ip link show sokmo-cdn0 >/dev/null 2>&1; then
        echo "The network of an earlier run is still there: $0 $agent clean" >&2
        exit 1
    fi
    trap clean EXIT
    mkdir -p "$work"
    chmod 700 "$work"
    network
    for number in 1 2 3; do make_site "$number"; done
    for number in 1 2 3; do check "site $number answers" wait_for 90 is_up "$number"; done
    direct=$(cat "$(file cdn1)")

    echo "Straight, as every site begins"
    sees "a visitor is who they are" "$stranger4" "$stranger4" cdn1
    sees "over IPv6 too" "$stranger6" "$stranger6" cdn1
    sees "a made-up header changes nothing" "$stranger4" "$stranger4" cdn1 -H "$xff: $made_up"
    check "no list of Cloudflare is here" test ! -e "$shared"

    echo "Site 1 through Cloudflare, site 2 through own proxies, site 3 straight"
    check "the agent takes Cloudflare" site 1 '"cloudflare"'
    own="{\"proxies\":[\"$proxy4/32\",\"$second4/32\",\"fd77::/64\"]}"
    check "the agent takes own proxies" site 2 "$own"
    check "the list came with the agent" test "$(networks | wc -l)" -ge 20
    ipv4=$(networks | grep -v :)
    ipv6=$(networks | grep :)
    sleep 1
    sees "who is not in the list cannot say who they are" "$cloudflare4" "$cloudflare4" cdn1 -H "$cf: $made_up"
    before=$(sha256sum "$(file cdn1)" "$(file cdn2)" "$(file cdn3)")
    check "a newer list is taken" give "$ipv4"$'\n'203.0.113.0/24 "$ipv6"$'\n'2001:db8:77::/48
    same "it changed no file of a site" "$(sha256sum "$(file cdn1)" "$(file cdn2)" "$(file cdn3)")" "$before"
    sleep 1

    sees "Cloudflare says who the visitor is" "$visitor" "$cloudflare4" cdn1 -H "$cf: $visitor"
    sees "a visitor with IPv6" "$visitor6" "$cloudflare4" cdn1 -H "$cf: $visitor6"
    sees "Cloudflare over IPv6" "$visitor" "$cloudflare6" cdn1 -H "$cf: $visitor"
    sees "the other header does not count there" "$visitor" "$cloudflare4" cdn1 -H "$cf: $visitor" -H "$xff: $made_up"
    sees "a stranger with a made-up header stays who they are" "$stranger4" "$stranger4" cdn1 -H "$cf: $made_up" -H "$xff: $made_up"
    sees "over IPv6 too" "$stranger6" "$stranger6" cdn1 -H "$cf: $made_up"
    sees "somebody else's proxy cannot say it here" "$proxy4" "$proxy4" cdn1 -H "$xff: $made_up" -H "$cf: $made_up"

    sees "an own proxy says who the visitor is" "$visitor" "$proxy4" cdn2 -H "$xff: $visitor"
    sees "over IPv6 too" "$visitor6" "$proxy6" cdn2 -H "$xff: $visitor6"
    sees "what the visitor wrote before it does not count" "$visitor" "$proxy4" cdn2 -H "$xff: $made_up, $visitor"
    sees "two own proxies, one after the other" "$visitor" "$proxy4" cdn2 -H "$xff: $made_up, $visitor, $second4"
    sees "in two headers" "$visitor" "$proxy4" cdn2 -H "$xff: $made_up" -H "$xff: $visitor, $second4"
    sees "a proxy that says nothing" "$proxy4" "$proxy4" cdn2
    sees "a stranger with a made-up header stays who they are" "$stranger4" "$stranger4" cdn2 -H "$xff: $made_up"
    sees "Cloudflare cannot say it here" "$cloudflare4" "$cloudflare4" cdn2 -H "$cf: $made_up" -H "$xff: $made_up"

    sees "the site beside them believes nobody" "$proxy4" "$proxy4" cdn3 -H "$xff: $made_up"
    sees "nor Cloudflare" "$cloudflare4" "$cloudflare4" cdn3 -H "$cf: $made_up" -H "$xff: $made_up"
    sees "the scheme and the host cannot be made up" "$visitor" "$proxy4" cdn2 -H "$xff: $visitor" \
        -H 'X-Forwarded-Proto: http' -H 'X-Forwarded-Host: evil.internal'

    echo "A bad list, and a file that the web server refuses"
    before=$(files)
    check "an empty list" fails give "" "$ipv6"
    check "a much shorter one" fails give "$(head -n 3 <<<"$ipv4")" "$ipv6"
    check "one with the whole internet" fails give "$ipv4"$'\n'0.0.0.0/0 "$ipv6"
    check "one with a network that is too wide" fails give "$ipv4" "$ipv6"$'\n'2000::/16
    check "one with a private network" fails give "$ipv4"$'\n'10.0.0.0/8 "$ipv6"
    check "one with this server" fails give "$ipv4"$'\n'127.0.0.1/32 "$ipv6"
    check "no list at all" fails "$agent" cloudflare apply <<<'<html>'
    check "own proxies with the whole internet" fails site 2 '{"proxies":["0.0.0.0/0"]}'
    echo 'this is no configuration {' >"$(file cdn-broken)"
    check "a list while the web server refuses the files" fails give "$ipv4" "$ipv6"
    check "a site while the web server refuses the files" fails site 2 '"direct"'
    rm -f "$(file cdn-broken)"
    same "every file is as before" "$(files)" "$before"
    sees "and so is what a site sees" "$visitor" "$cloudflare4" cdn1 -H "$cf: $visitor"

    echo "No visitor is lost while the setting changes"
    # Every visit is a new connection. The last one ends by itself, so that each has a whole line.
    touch "$work/visiting"
    # shellcheck disable=SC2016
    ip netns exec "$space" bash -c 'while [[ -e $3 ]]; do
        curl -gsk -m 15 -o /dev/null -w "%{http_code} " --interface "$1" --resolve "cdn1.internal:443:$2" https://cdn1.internal/who
        echo "$?"
    done' visits "$stranger4" "$here4" "$work/visiting" >"$work/visits.log" &
    visits=$!
    # Each change starts the app again. A reload of Caddy meanwhile answers 502 to who waits
    # for it (sokmo#387), and a person does not change it twice within half a second.
    for number in 1 2 3; do
        site 1 '"direct"' >/dev/null
        app_is_up
        site 1 "$own" >/dev/null
        app_is_up
        give "$ipv4" "$ipv6" >/dev/null
        site 1 '"cloudflare"' >/dev/null
        app_is_up
        give "$ipv4"$'\n'203.0.113.0/24 "$ipv6"$'\n'2001:db8:77::/48 >/dev/null
    done
    sleep 1
    rm -f "$work/visiting"
    wait "$visits"
    total=$(wc -l <"$work/visits.log")
    check "many visits took place" test "$total" -ge 50
    # A reload closes some new connections before their request is sent, also without Sokmo. Caddy ends the
    # TLS handshake (curl 35, sokmo#387). Nginx closes them right after it (curl 55).
    if [[ $server == caddy ]]; then known='000 35'; else known='000 55'; fi
    refused=$(grep -cx "$known" "$work/visits.log" || true)
    echo "       reloads refused $refused of $total new connections, which is known"
    check "that is at most 2 of 100" test "$((refused * 100))" -le "$((total * 2))"
    answered+=(-e "$known")
    same "each of the other visits, of $total, got its answer" "$(grep -vx "${answered[@]}" "$work/visits.log" | sort | uniq -c)" ""

    echo "The note of the list is gone, or empty"
    before=$(files)
    for number in gone empty; do
        rm -f "$state"
        [[ $number == gone ]] || printf '{"ipv4":[],"ipv6":[]}' >"$state"
        check "a site is set up without it ($number)" site 1 '"cloudflare"'
        same "the newer list stays" "$(files)" "$before"
        check "the panel hears it" grep -qx 'cloudflare_list_lost=true' <<<"$("$agent" version)"
        check "it takes the list again" give "$ipv4"$'\n'203.0.113.0/24 "$ipv6"$'\n'2001:db8:77::/48
        check "and says no more" fails grep -q cloudflare_list_lost <<<"$("$agent" version)"
    done

    echo "What an older panel and an older agent do not know"
    before=$(files)
    check "a request that says nothing about it" site 1
    same "it changed no file" "$(files)" "$before"
    check "the records do not speak of it, so an older agent can read them" fails grep -q '"arrival"' "$records/9201.json" "$records/9202.json"

    echo "Back to straight"
    check "the agent takes it" site 1 '"direct"'
    check "nothing of it is left beside the record" test ! -e "$records/9201.arrival"
    sleep 1
    same "the file is the one from the beginning" "$(cat "$(file cdn1)")" "$direct"
    sees "Cloudflare's word does not count any more" "$cloudflare4" "$cloudflare4" cdn1 -H "$xff: $made_up"
    sees "the other site keeps its proxies" "$visitor" "$proxy4" cdn2 -H "$xff: $visitor"

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "All checks passed."
}

case ${2:-all} in
all) all ;;
clean) clean ;;
*) usage ;;
esac
