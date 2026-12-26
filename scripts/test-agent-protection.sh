#!/usr/bin/env bash
# Proves on a real server what Protection refuses, what it lets through, and that a site which is Off again has
# its old file byte by byte. All visitors are addresses in a network namespace on the same server, so nothing
# outside takes part. docs/decisions/0033-protection.md has the design. Run it only on a server you can throw
# away. Needs root, Ubuntu 24.04 or 26.04 with the web server from ops/provision/07-*.sh, the login sokmo, the
# group sokmo-sites, "app" in /var/lib/sokmo/role.json, `sokmo-agent configure` done, no sites, and python3.
# The firewall has to let the test network in. A server that was set up as a database server does not: run
# `ufw allow in on sokmo-prot0` before, and `ufw delete allow in on sokmo-prot0` after it.
#
#   test-agent-protection.sh <agent>                every check, about three minutes. <agent> is the program to
#                                                   test, such as /usr/sbin/sokmo-agent
#   test-agent-protection.sh <agent> before-reboot  leave one protected site here. Then restart the server
#   test-agent-protection.sh <agent> after-reboot   check that it is protected again, and remove it
#   test-agent-protection.sh <agent> clean          remove what the checks made
set -Eeuo pipefail

agent=${1:-}
owner=prot-test
records=/var/lib/sokmo/sites
work=/var/tmp/sokmo-prot-test
space=sokmo-prot
mount=var-lib-sokmo-refused.mount
broken=/run/systemd/system/$mount.d
failures=0
export LC_ALL=C.UTF-8

usage() {
    sed -n '/^#   test-agent-protection/,/^set /{/^#/s/^# *//p;}' "$0" >&2
    exit 2
}
[[ -n $agent ]] || usage
[[ -x $agent ]] || { echo "$agent is not a program." >&2; exit 2; }
[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }

if grep -qs nginx /var/lib/sokmo/web_server.json; then
    server=nginx
    field=',"web_server":"nginx"'
    log=/var/lib/sokmo/refused/requests.log
    file() { echo "/etc/nginx/sites/$1.conf"; }
else
    server=caddy
    field=''
    log=/var/log/caddy/sokmo-refused.log
    file() { echo "/etc/caddy/sites/$1.caddy"; }
fi
shared=/etc/nginx/sites/-protection.conf
challenges=/var/lib/sokmo-certificates/www/.well-known/acme-challenge
list=/etc/nginx/cloudflare.conf # the networks of Cloudflare, once a site is behind it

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
has() { grep -qF -- "$2" <<<"$1"; }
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
finish() {
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "All checks passed."
}

# Everybody who visits, in a network of their own. Each check has a visitor of its own, so none waits for
# the limit of another.

here4=198.51.100.1 # the server, as visitors reach it
here6=2001:db8:98::1
visitor() { echo "198.51.100.$((10 + $1))"; } # <1 to 40>
home6=2001:db8:98:1::9    # two devices of one home, and somebody else
home6too=2001:db8:98:1::a
other6=2001:db8:98:2::9
cloudflare=173.245.48.9 # in a network of Cloudflare. For the time of the checks it leads into the namespace

network() {
    local number address
    ip netns add "$space"
    ip link add sokmo-prot0 type veth peer name sokmo-prot1
    ip link set sokmo-prot1 netns "$space"
    ip addr add "$here4/24" dev sokmo-prot0
    ip -6 addr add "$here6/48" dev sokmo-prot0 nodad
    ip link set sokmo-prot0 up
    ip route add "$cloudflare/32" dev sokmo-prot0
    ip -n "$space" link set lo up
    for number in {1..40}; do ip -n "$space" addr add "$(visitor "$number")/24" dev sokmo-prot1; done
    ip -n "$space" addr add "$cloudflare/32" dev sokmo-prot1
    for address in "$home6" "$home6too" "$other6"; do
        ip -n "$space" -6 addr add "$address/48" dev sokmo-prot1 nodad
    done
    ip -n "$space" link set sokmo-prot1 up
}
visit() { # <from> <site> <path, may have [1-60]> [curl options]
    local from=$1 name=$2.internal page=$3 to
    shift 3
    case $from in *:*) to="[$here6]" ;; *) to=$here4 ;; esac
    ip netns exec "$space" curl -sk -m 60 --interface "$from" --resolve "$name:443:$to" "$@" "https://$name$page"
}
codes() { # the same: how often which answer came, such as "60 200, 10 429"
    visit "$@" -o /dev/null -w '%{http_code}\n' | sort | uniq -c | awk '{ printf "%s%s %s", (NR > 1 ? ", " : ""), $1, $2 }'
}
answers() { # <what> <expected> <from> <site> <path> [curl options]
    local what=$1 expected=$2
    shift 2
    same "$what" "$(codes "$@")" "$expected"
}

# Three sites, whose app answers every page and says which one it was

site() { # <1|2|3> [how visitors arrive, as JSON]
    printf '{"id":930%s,"user":"prottest%s","database":"prottest%s_db","owner":"%s","slug":"prot%s","domain":"prot%s.internal","aliases":[],"www_redirect":false,"port":893%s,"binary_name":"app","workers":1,"queues":[]%s%s}' \
        "$1" "$1" "$1" "$owner-$1" "$1" "$1" "$1" "$field" "${2:+,\"arrival\":$2}" | "$agent" site apply 2>&1
}
as_site() { # <1|2|3> <command…>
    local user=prottest$1
    shift
    (cd / && umask 027 && exec runuser -u "$user" -- "$@")
}
make_site() { # <1|2|3>
    local base="/home/prottest$1/prot$1"
    site "$1" >"$work/site$1.log" || { cat "$work/site$1.log" >&2; return 1; }
    if [[ $server == nginx ]]; then
        # Caddy makes its own certificate for a name that ends in .internal.
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -subj "/CN=prot$1.internal" \
            -keyout "$work/key$1" -out "$work/certificate$1" 2>/dev/null
        cat "$work/certificate$1" "$work/key$1" >"$work/both$1"
        install -m 640 -g nginx "$work/both$1" "/etc/nginx/certificates/prot$1.internal.pem"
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
    disable_nagle_algorithm = True

    def do_GET(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        body = ("app " + self.command + " " + self.path).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_POST = do_GET

    def log_message(self, *_):
        pass


class Server(ThreadingHTTPServer):
    request_queue_size = 512


Server((os.environ["SERVER_HOST"], int(os.environ["SERVER_PORT"])), App).serve_forever()
APP
    as_site "$1" chmod 750 "$base/releases/one/app"
    as_site "$1" ln -sfn "$base/releases/one" "$base/current"
    "$agent" unit "930$1" restart all </dev/null
}
is_up() { [[ $(visit "$(visitor 40)" "prot$1" /up) == "app GET /up" ]]; }

protect() { # <1|2|3> <settings, as JSON>
    "$agent" protection apply "930$1" <<<"$2" 2>&1 && sleep 1
}
settings() { # <mode> <sign-ins a minute> <requests a minute> [allowed, as JSON]
    local limits=
    if [[ $server == nginx ]]; then
        limits=",\"sign_in\":{\"path\":\"/login\",\"per_minute\":$2,\"allowed\":[${4:-}]},\"site\":{\"per_minute\":$3,\"allowed\":[${4:-}],\"paths\":[\"/free/*\"]}"
    fi
    echo "{\"mode\":\"$1\",\"pages\":[\"wordpress\",\"secret_files\",\"database_tools\"]$limits}"
}
off='{"mode":"off"}'
counted() { # <1|2|3> <check> [address]: how many the server counted
    "$agent" protection seen "930$1" </dev/null | python3 -Ic '
import json, sys
rows = json.load(sys.stdin)["rows"]
print(sum(r["count"] for r in rows if r["check"] == sys.argv[1] and r["address"].startswith(sys.argv[2])))' "$2" "${3:-}"
}
log_is_empty() { # Caddy goes on at its place, so zeros may stand there
    [[ -z $(tr -d '\0' <"$log") ]]
}
wants() { grep -qw -- "$2" <<<"$(systemctl show nginx -p "$1" --value)"; }
is_mounted() { [[ $(findmnt -n -o FSTYPE --mountpoint /var/lib/sokmo/refused) == tmpfs ]]; }

clean() {
    local number
    rm -f "$broken/sokmo-test.conf"
    rmdir "$broken" 2>/dev/null || true
    systemctl daemon-reload
    for number in 1 2 3; do
        if grep -qs "\"owner\":\"$owner-$number\"" "$records/930$number.json" "$records/930$number.creating"; then
            "$agent" site remove "930$number" </dev/null >/dev/null 2>&1 || true
        fi
        rm -f "/etc/nginx/certificates/prot$number.internal.pem"
    done
    rm -f "$challenges/sokmo-prot-test"
    # Nothing takes the list in any more, and the checks began on a server without one.
    if [[ -e $work/without-list ]]; then rm -f "$list"; fi
    ip link del sokmo-prot0 2>/dev/null || true
    ip netns del "$space" 2>/dev/null || true
    rm -rf "$work"
}
empty_server() {
    if compgen -G "$records/*.json" >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    if grep -q "^$space" <<<"$(ip netns list)" || ip link show sokmo-prot0 >/dev/null 2>&1; then
        echo "The network of an earlier run is still there: $0 $agent clean" >&2
        exit 1
    fi
}
begin() { # <number of sites>
    local number
    mkdir -p "$work"
    chmod 700 "$work"
    [[ -e $list ]] || touch "$work/without-list"
    network
    for ((number = 1; number <= $1; number++)); do make_site "$number"; done
    for ((number = 1; number <= $1; number++)); do check "site $number answers" wait_for 90 is_up "$number"; done
}

question() { # the certificate authority asks for a file
    local page=/.well-known/acme-challenge
    if [[ $server != nginx ]]; then
        same "$page/x goes on to the app" "$(visit "$(visitor 1)" prot1 "$page/x" | cut -c1-4)" "app "
        return
    fi
    # Nginx answers it before the app and before Protection, also on port 443.
    (umask 022 && mkdir -p "$challenges" && echo "a known answer" >"$challenges/sokmo-prot-test")
    same "Nginx answers the certificate authority" "$(visit "$(visitor 1)" prot1 "$page/sokmo-prot-test")" "a known answer"
    answers "and says so when there is no such file" "1 404" "$(visitor 1)" prot1 "$page/x"
    answers "also when its name looks like a scanner's" "1 404" "$(visitor 1)" prot1 "$page/.env"
    same "without the page of the app or of Protection" \
        "$(visit "$(visitor 1)" prot1 "$page/x" | grep -cE '^app |This page does not exist')" "0"
    rm -f "$challenges/sokmo-prot-test"
}

pages() { # what both web servers can do
    local page
    echo "Pages that only scanners ask for: site 1 is On, site 2 in Watch, site 3 Off"
    for page in /wp-login.php /WP-Admin/ /xmlrpc.php /.env /.env.backup /app/.git/config /phpmyadmin/; do
        answers "$page is refused" "1 404" "$(visitor 1)" prot1 "$page"
    done
    for page in /wp-login.php-help /environment /blog/wp-login /.well-known/other; do
        same "$page goes on to the app" "$(visit "$(visitor 1)" prot1 "$page" | cut -c1-4)" "app "
    done
    question
    answers "Watch refuses nobody" "1 200" "$(visitor 1)" prot2 /wp-login.php
    answers "Off refuses nobody" "1 200" "$(visitor 1)" prot3 /wp-login.php
    same "the answer is a plain page" "$(visit "$(visitor 1)" prot1 /.env | grep -c 'This page does not exist')" "1"
    same "and JSON for whoever asks for it" "$(visit "$(visitor 1)" prot1 /.env -H 'Accept: application/json')" \
        '{"message":"This page does not exist."}'
    visit "$(visitor 2)" prot1 '/.env?token=hidden-word' -H 'Authorization: Bearer hidden-word' \
        -H 'Cookie: session=hidden-word' -d 'password=hidden-word' -o /dev/null
    # Bytes that are no text, and a line break.
    visit "$(visitor 2)" prot1 '/wp-admin/%FF%FE%0A%0D%22broken' -o /dev/null
    sleep 6
    check "the log keeps no query, header or body" fails grep -rqs hidden-word "$log"
    same "a visitor's bad bytes do not stop the count" "$(counted 1 wordpress "$(visitor 2)")" "1"
    same "secret files are counted" "$(counted 1 secret_files "$(visitor 2)")" "1"
    same "Watch counts too" "$(counted 2 wordpress "$(visitor 1)")" "1"
    same "and Off does not" "$("$agent" protection seen 9303 </dev/null | grep -c wordpress || true)" "0"
    check "no address stays in the log after the count" log_is_empty
}

limits() { # Nginx alone
    local allowed
    allowed=$(visitor 9)
    echo "Limits: site 1 has 5 sign-ins and 60 requests a minute, site 2 watches 3 and 60"
    answers "5 sign-ins at once pass, and no more" "5 200, 3 429" "$(visitor 3)" prot1 '/login?[1-8]' -d a=b
    same "the answer says when to come back" \
        "$(visit "$(visitor 3)" prot1 /login -d a=b -o /dev/null -D - | tr -d '\r' | grep -i '^retry-after' | tr '[:upper:]' '[:lower:]')" "retry-after: 12"
    answers "opening the page is no sign-in" "8 200" "$(visitor 3)" prot1 '/login?[1-8]'
    answers "somebody else signs in" "1 200" "$(visitor 4)" prot1 /login -d a=b
    sleep 13
    answers "after 12 seconds one more passes" "1 200, 1 429" "$(visitor 3)" prot1 '/login?[1-2]' -d a=b
    answers "Watch refuses no sign-in" "12 200" "$(visitor 3)" prot2 '/login?[1-12]' -d a=b
    answers "Off neither" "12 200" "$(visitor 3)" prot3 '/login?[1-12]' -d a=b

    answers "a page with 60 files loads: the page" "1 200" "$(visitor 5)" prot1 /
    answers "a page with 60 files loads: its files" "60 200" "$(visitor 5)" prot1 '/build/assets/file-[1-60].js'
    answers "and three times that, with pictures" "180 200" "$(visitor 5)" prot1 '/storage/picture-[1-180].png'
    check "far too many requests are refused" has "$(codes "$(visitor 6)" prot1 '/page?[1-90]')" " 429"
    answers "a page without a limit goes on" "20 200" "$(visitor 6)" prot1 '/free/page?[1-20]'
    answers "the health check goes on" "20 200" "$(visitor 6)" prot1 '/up?[1-20]'
    answers "Watch refuses none of them" "90 200" "$(visitor 6)" prot2 '/page?[1-90]'
    answers "an allowed address has no limit: sign-in" "12 200" "$allowed" prot1 '/login?[1-12]' -d a=b
    answers "an allowed address has no limit: pages" "90 200" "$allowed" prot1 '/page?[1-90]'

    answers "Cloudflare never counts while the site is straight" "12 200" "$cloudflare" prot1 '/login?[1-12]' -d a=b

    answers "IPv6: 5 sign-ins from one device" "5 200" "$home6" prot1 '/login?[1-5]' -d a=b
    answers "the other device of that home is the same visitor" "2 429" "$home6too" prot1 '/login?[1-2]' -d a=b
    answers "another home is not" "1 200" "$other6" prot1 /login -d a=b
    sleep 6
    check "refused sign-ins are counted with the address" test "$(counted 1 sign_in "$(visitor 3)")" -ge 4
    check "a home has one line, a /64" test "$(counted 1 sign_in 2001:db8:98:1::/64)" -ge 2
    check "Watch counts what it would refuse" test "$(counted 2 sign_in "$(visitor 3)")" -ge 8
    same "who is allowed is not in it" "$(counted 1 sign_in "$allowed")" "0"
}

arrival() { # Nginx alone: a limit counts the visitor whom a proxy names, and nobody who only says so
    local before proxy cf='CF-Connecting-IP' xff='X-Forwarded-For' allowed
    allowed=$(visitor 9)
    proxy=$(visitor 14)
    before=$(cat "$(file prot1)")
    echo "Limits behind own proxies"
    check "the agent takes the proxy" site 1 "{\"proxies\":[\"$proxy/32\"]}"
    check "and keeps the settings of the protection" cmp "$records/9301.protection" "$work/protection1"
    sleep 1
    answers "one visitor through it" "5 200, 3 429" "$proxy" prot1 '/login?[1-8]' -d a=b -H "$xff: 192.0.2.44"
    answers "another visitor through it has a limit of their own" "5 200" "$proxy" prot1 '/login?[1-5]' -d a=b -H "$xff: 192.0.2.45"
    answers "an allowed address through it has no limit" "12 200" "$proxy" prot1 '/login?[1-12]' -d a=b -H "$xff: $allowed"
    answers "a stranger who says to be that address has one" "5 200, 7 429" "$(visitor 15)" prot1 '/login?[1-12]' -d a=b -H "$xff: $allowed"
    answers "a scanner through it is refused" "1 404" "$proxy" prot1 /.env -H "$xff: 192.0.2.46"

    echo "Limits behind Cloudflare"
    check "the agent takes Cloudflare" site 1 '"cloudflare"'
    sleep 1
    answers "one visitor through it" "5 200, 3 429" "$cloudflare" prot1 '/login?[1-8]' -d a=b -H "$cf: 192.0.2.54"
    answers "another visitor through it has a limit of their own" "5 200" "$cloudflare" prot1 '/login?[1-5]' -d a=b -H "$cf: 192.0.2.55"
    answers "an allowed address through it has no limit" "12 200" "$cloudflare" prot1 '/login?[1-12]' -d a=b -H "$cf: $allowed"
    answers "a stranger who says to be that address has one" "5 200, 7 429" "$(visitor 16)" prot1 '/login?[1-12]' -d a=b -H "$cf: $allowed"
    sleep 6
    check "the visitor is in the log" test "$(counted 1 sign_in 192.0.2.44)" -ge 3
    check "also the one through Cloudflare" test "$(counted 1 sign_in 192.0.2.54)" -ge 3
    same "the proxy is not" "$(counted 1 sign_in "$proxy")" "0"
    same "nor Cloudflare" "$(counted 1 sign_in "$cloudflare")" "0"

    check "back to straight" site 1 '"direct"'
    sleep 1
    same "the file is the one from before" "$(cat "$(file prot1)")" "$before"
}

memory() { # Nginx alone: the file system for the log
    echo "The log in memory, and the order at a start"
    check "it is a file system in memory" is_mounted
    same "it has 16 MB" "$(findmnt -bn -o SIZE --mountpoint /var/lib/sokmo/refused | tr -d ' ')" "16777216"
    check "systemd finds no fault in the unit" systemd-analyze verify "/etc/systemd/system/$mount"
    check "Nginx starts after it" wants After "$mount"
    check "Nginx wants it" wants Wants "$mount"
    check "but does not need it" fails wants Requires "$mount"

    dd if=/dev/zero of=/var/lib/sokmo/refused/full bs=1M count=20 2>/dev/null || true
    answers "a full log: a scanner is still refused" "20 404" "$(visitor 10)" prot1 '/.env?[1-20]'
    answers "a full log: a visitor still gets the page" "1 200" "$(visitor 10)" prot1 /
    rm -f /var/lib/sokmo/refused/full

    systemctl stop nginx "$mount"
    check "it is gone" fails is_mounted
    systemctl start nginx
    check "it comes back with Nginx" is_mounted
    check "and the site answers" wait_for 20 is_up 1

    systemctl stop nginx "$mount"
    mkdir -p "$broken"
    printf '[Mount]\nOptions=no-such-option=1,size=none\n' >"$broken/sokmo-test.conf"
    systemctl daemon-reload
    systemctl start nginx
    check "the mount fails now" fails is_mounted
    check "Nginx starts all the same" systemctl is-active nginx
    check "the site answers" wait_for 20 is_up 1
    answers "and it is protected" "1 404" "$(visitor 11)" prot1 /.env
    rm -f "$broken/sokmo-test.conf"
    rmdir "$broken"
    systemctl daemon-reload
    systemctl reset-failed "$mount" 2>/dev/null || true
    check "the agent brings the log back" "$agent" configure
    check "it is a file system in memory again" is_mounted
    check "and the site answers" wait_for 20 is_up 1
}

damaged() {
    local before now
    echo "A damaged file of settings"
    before=$(cat "$(file prot1)")
    cp -p "$records/9301.protection" "$work/settings"
    echo '{"mode":"o' >"$records/9301.protection"
    now=$("$agent" configure </dev/null 2>&1 || true)
    check "the agent says which site it is" has "$now" "protection settings of site 9301"
    same "the file of the web server stays" "$(cat "$(file prot1)")" "$before"
    answers "the site is still protected" "1 404" "$(visitor 12)" prot1 /.env
    answers "the others answer" "1 200" "$(visitor 12)" prot2 /
    check "a change of the site waits" fails site 1
    check "a change of another site does not" site 2
    printf '{"mode":"on\377\376"}' >"$records/9301.protection"
    now=$("$agent" configure </dev/null 2>&1 || true)
    check "bytes that are no text: the agent says which site it is" has "$now" "protection settings of site 9301"
    check "and a change of another site does not wait" site 2
    rm -f "$records/9301.protection"
    now=$("$agent" configure </dev/null 2>&1 || true)
    check "a missing file is not Off" has "$now" "protection settings of site 9301 are missing"
    same "the file of the web server stays" "$(cat "$(file prot1)")" "$before"
    check "the panel sends the settings again" protect 1 "$settings1"
    same "and all is as before" "$(cat "$(file prot1)")" "$before"
    check "the site can change again" site 1
}

cpu() { systemctl show "$server" -p CPUUsageNSec --value; }
measure() { # <site> <visitor>: "<requests a second> <microseconds of the web server for one>"
    local started ended before after count=2000
    before=$(cpu)
    started=$(date +%s%N)
    codes "$(visitor "$2")" "$1" "/page?[1-$count]" >"$work/codes" || true
    ended=$(date +%s%N)
    after=$(cpu)
    [[ $(cat "$work/codes") == "$count 200" ]] || { echo "refused"; return; }
    echo "$((count * 1000000000 / (ended - started))) $(((after - before) / count / 1000))"
}
cost() { # Six rounds, one after the other, so that a busy moment is not only in one of them
    local round limit=6000
    echo "What a normal request costs, one connection, 2,000 requests each"
    for round in 1 2 3; do
        protect 3 "$off" >/dev/null
        echo "       Off  $(measure prot3 $((20 + round))) (requests a second, microseconds of $server for one)"
        protect 3 "$(settings on 5 "$limit")" >/dev/null
        echo "       On   $(measure prot3 $((25 + round)))"
    done
    protect 3 "$off" >/dev/null
}

all() {
    local first number
    empty_server
    trap clean EXIT
    begin 3
    for number in 1 2 3; do cp -p "$(file "prot$number")" "$work/before$number"; done
    first=$(ls /etc/nginx/sites /etc/caddy/sites 2>/dev/null || true)
    settings1=$(settings on 5 60 "\"$(visitor 9)/32\"")
    check "the agent takes On" protect 1 "$settings1"
    cp -p "$records/9301.protection" "$work/protection1"
    check "the agent takes Watch" protect 2 "$(settings watch 3 60)"
    same "the site that is Off keeps its file" "$(cat "$(file prot3)")" "$(cat "$work/before3")"
    check "settings that make no sense are refused" fails "$agent" protection apply 9303 <<<'{"mode":"on","pages":["site"]}'
    check "and so is a field that nobody knows" fails "$agent" protection apply 9303 <<<'{"mode":"on","more":1}'

    pages
    if [[ $server == nginx ]]; then
        limits
        arrival
        memory
    else
        echo "Caddy's log"
        same "it belongs to Caddy" "$(stat -c %U "$log")" "caddy"
        # Somebody deletes it. Caddy keeps the old one open, also through a reload, and writes there until 1 MB is
        # full or it starts again. The agent finds that one through the process.
        rm -f "$log"
        answers "without the file a scanner is still refused" "1 404" "$(visitor 17)" prot1 /.env
        sleep 1
        same "and counted" "$(counted 1 secret_files "$(visitor 17)")" "1"
        check "a check by root does not take the file" "$agent" configure
        check "site 2 goes off" protect 2 "$off"
        check "and back to Watch" protect 2 "$(settings watch 3 60)"
        # Root checked Caddy's files for that. A log that root had made would stop Caddy at its next start.
        same "a new file belongs to Caddy" "$(stat -c %U "$log" 2>&1)" "caddy"
        systemctl reload caddy
        answers "after a reload a scanner is refused" "1 404" "$(visitor 17)" prot1 '/.env?again'
        sleep 1
        same "and counted once" "$(counted 1 secret_files "$(visitor 17)")" "2"
    fi
    damaged
    cost

    echo "Off again"
    check "site 1" protect 1 "$off"
    check "site 2 is still in Watch" test -s "$records/9302.protection"
    check "site 2" protect 2 "$off"

    echo "On again after no site had it, and Off"
    check "the agent takes On" protect 1 "$settings1"
    answers "a scanner is refused" "1 404" "$(visitor 18)" prot1 /.env
    sleep 6
    same "and counted" "$(counted 1 secret_files "$(visitor 18)")" "1"
    visit "$(visitor 18)" prot1 '/.env?not-counted-yet' -o /dev/null
    sleep 6
    check "Off" protect 1 "$off"
    if [[ $server == caddy ]]; then check "nothing of the visits stays in the log" log_is_empty; fi
    for number in 1 2 3; do
        check "site $number has its old file, byte by byte" cmp "$(file "prot$number")" "$work/before$number"
        check "and no file of settings" test ! -e "$records/930$number.protection"
    done
    same "no other file of the web server is left" "$(ls /etc/nginx/sites /etc/caddy/sites 2>/dev/null || true)" "$first"
    check "what the sites shared is gone" test ! -e "$shared"
    check "the file system in memory is gone" fails is_mounted
    check "and its unit" test ! -e "/etc/systemd/system/$mount"
    answers "a scanner's page goes to the app" "1 200" "$(visitor 13)" prot1 /wp-login.php
    finish
}

before_reboot() {
    empty_server
    begin 1
    check "the agent takes On" protect 1 "$(settings on 5 60)"
    answers "a scanner is refused" "1 404" "$(visitor 1)" prot1 /.env
    echo "Restart the server now, and then run: $0 $agent after-reboot"
}
after_reboot() {
    local ours web before
    [[ -d $work ]] || { echo "Run before-reboot first." >&2; exit 1; }
    trap clean EXIT
    check "$server runs" wait_for 60 systemctl is-active "$server"
    if [[ $server == nginx ]]; then
        check "the log is in memory" is_mounted
        ours=$(systemctl show "$mount" -p ActiveEnterTimestampMonotonic --value)
        web=$(systemctl show nginx -p ExecMainStartTimestampMonotonic --value)
        check "it was there before Nginx started" test "$ours" -le "$web"
    fi
    # The network of the visitors was only in memory.
    network
    check "the site answers" wait_for 90 is_up 1
    before=$(counted 1 secret_files "$(visitor 1)")
    answers "a scanner is refused" "1 404" "$(visitor 1)" prot1 /.env
    sleep 6
    same "and counted" "$(counted 1 secret_files "$(visitor 1)")" "$((before + 1))"
    finish
}

case ${2:-all} in
all) all ;;
before-reboot) before_reboot ;;
after-reboot) after_reboot ;;
clean) clean ;;
*) usage ;;
esac
