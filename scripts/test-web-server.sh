#!/usr/bin/env bash
# The behaviour that every web server must give to sites, proven on a real server: HTTPS for every name,
# redirects, HTTP/2, compression, WebSockets, the visitor's real address, security headers, no lost request
# during a restart, a refused configuration that changes nothing, and a removal that leaves nothing.
# docs/decisions/0028-web-servers.md has the list. Run it only on a server you can throw away. Needs root,
# Ubuntu 24.04 or 26.04 with the web server from ops/provision/07-*.sh, the login sokmo, the group
# sokmo-sites, no sites, the sokmo-agent to test at /usr/sbin/sokmo-agent after `sokmo-agent configure`, and
# "app" in /var/lib/sokmo/role.json. PHP sites have test-agent-php-sites.sh.
#
#   test-web-server.sh <caddy|nginx> all                     every check with the web server's own certificates, 4 minutes
#   test-web-server.sh <caddy|nginx> all <domain> <alias>    the same with public certificates: the DNS of both, and of
#                                                      www.<domain>, leads to this server
#   test-web-server.sh <caddy|nginx> files                   print a checksum of every file of the sites and the web
#                                                      server, to compare before and after an update of the agent
#   test-web-server.sh <caddy|nginx> clean                   remove what the checks made
#
# Nginx has no certificates of its own. Without public ones, test-authority.sh beside this script makes them.
set -Eeuo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
server=${1:-}
domain=${3:-shop.internal}
alias=${4:-store.internal}
# 200 characters. A name may have 253.
long=$(printf '%063d.%063d.%063d.internal' 0 0 0)
second=blog.internal
owner=web-server-test
agent=/usr/sbin/sokmo-agent
records=/var/lib/sokmo/sites
work=/var/tmp/sokmo-web-server
base=/home/wstest/ws-shop
failures=0
export LC_ALL=C.UTF-8

usage() {
    sed -n '/^#   test-web-server/,/^set /{/^#/s/^# *//p;}' "$0" >&2
    exit 2
}

# What the checks have to know about each web server. Everything else is the same for all.
case $server in
caddy)
    unit=caddy.service
    folder=/etc/caddy
    nameless=""
    # A panel leaves out the name of Caddy, which older agents do not know as a field.
    field=''
    site_file() { echo "$folder/sites/$1.caddy"; }
    ;;
nginx)
    unit=nginx.service
    folder=/etc/nginx
    # Nginx cannot leave the header out.
    nameless="-"
    field=',"web_server":"nginx"'
    site_file() { echo "$folder/sites/$1.conf"; }
    ;;
*) usage ;;
esac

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

# Sites: 9001 shop, 9002 blog in an account of its own

apply() { # <id> <domain> <aliases as a JSON list> <redirect www>
    local slug=ws-shop user=wstest port=8901
    if [[ $1 == 9002 ]]; then slug=ws-blog user=wstest2 port=8902; fi
    printf '{"id":%s,"user":"%s","database":"%s_db","owner":"%s-%s","slug":"%s","domain":"%s","aliases":%s,"www_redirect":%s,"port":%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$user" "$user" "$owner" "$1" "$slug" "$2" "$3" "$4" "$port" "$field" | "$agent" site apply 2>&1
}
as_site() { (cd / && umask 027 && exec runuser -u wstest -- "$@"); }
make_site() {
    apply 9001 "$domain" "[\"$alias\",\"$long\"]" true >&2
    as_site mkdir -p "$base/releases/one" "$base/releases/two" "$base/shared"
    as_site tee "$base/releases/one/app" >/dev/null <<'APP'
#!/usr/bin/python3
"""An app that says what the web server told it, and finishes its requests when it stops."""
import base64
import hashlib
import json
import os
import select
import signal
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

if sys.argv[1:2] == ["queue:work"]:
    signal.pause()
if len(sys.argv) > 1:
    sys.exit(0)
release = os.path.basename(os.getcwd())


class App(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/socket":
            return self.socket()
        headers = {"Content-Type": "text/html"}
        if self.path == "/slow":
            time.sleep(4)
        if self.path == "/slower":
            time.sleep(16)
        if self.path == "/own":
            headers["Strict-Transport-Security"] = "max-age=60"
            headers["Referrer-Policy"] = "no-referrer"
        if self.path == "/room":
            # 24 KB, as an app with many cookies has.
            headers |= {f"X-Room-{n}": "x" * 1200 for n in range(20)}
        if self.path == "/headers":
            names = ["X-Forwarded-For", "X-Forwarded-Proto", "X-Forwarded-Host"]
            body = json.dumps([self.headers.get_all(name) for name in names])
        elif self.path == "/big":
            body = "<p>The same line again and again.</p>\n" * 4000
        else:
            body = f"{release} {self.path}"
        self.answer(body, headers)

    def do_POST(self):
        form = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        with open("../../shared/forms", "ab") as file:
            file.write(form + b"\n")
        self.answer(f"{release} form", {})

    def answer(self, body, headers):
        body = body.encode()
        self.send_response(200)
        for name, value in headers.items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def socket(self):
        """Sends one message back in capitals."""
        key = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        accept = base64.b64encode(hashlib.sha1(key.encode()).digest()).decode()
        self.wfile.write(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
            b"Sec-WebSocket-Accept: " + accept.encode() + b"\r\n\r\n"
        )
        size = self.rfile.read(2)[1] & 127
        mask = self.rfile.read(4)
        text = bytes(byte ^ mask[i % 4] for i, byte in enumerate(self.rfile.read(size)))
        self.wfile.write(bytes([0x81, size]) + text.upper())
        self.close_connection = True

    def log_message(self, *_):
        pass


class Server(ThreadingHTTPServer):
    daemon_threads = False
    request_queue_size = 128


server = Server((os.environ["SERVER_HOST"], int(os.environ["SERVER_PORT"])), App)
signal.signal(signal.SIGTERM, lambda *_: threading.Thread(target=server.shutdown).start())
server.serve_forever()
# It stops without a look at connections that already wait, and a form is never sent twice.
server.timeout = 0
while select.select([server], [], [], 0)[0]:
    server.handle_request()
server.server_close()
APP
    as_site chmod 750 "$base/releases/one/app"
    as_site cp -p "$base/releases/one/app" "$base/releases/two/app"
    as_site ln -sfn "$base/releases/one" "$base/current"
    "$agent" unit 9001 restart all </dev/null
}
deploy() { # <release>: what a deploy does while visitors are there
    as_site ln -sfn "releases/$1" "$base/current.new"
    as_site mv -T "$base/current.new" "$base/current"
    "$agent" unit 9001 restart web </dev/null
}

resolve=()
for name in "$domain" "www.$domain" "$alias" "$long" "$second" nobody.internal; do
    resolve+=(--resolve "$name:443:127.0.0.1" --resolve "$name:80:127.0.0.1")
done
if [[ $domain == *.internal ]]; then resolve+=(-k); fi

get() { # <url> [curl options]
    local url=$1
    shift
    curl -s -m 30 "${resolve[@]}" "$@" "$url"
}
code() { get "$@" -o /dev/null -w '%{http_code}' || true; }
goes_to() { get "$1" -o /dev/null -w '%{http_code} %{redirect_url}' || true; }
header() { # <path> <name> [curl options]
    local path=$1 name=$2
    shift 2
    get "https://$domain$path" -o /dev/null -D - "$@" | tr -d '\r' | sed -nE "s/^$name: //Ip"
}
up() { [[ $(code "https://$1/up") == 200 ]]; }
serves() { [[ $(get "https://$domain/a") == "$1 /a" ]]; } # <release>
has_certificate() { # <name>: one that is valid for it
    [[ $(openssl s_client -connect 127.0.0.1:443 -servername "$1" </dev/null 2>/dev/null |
        openssl x509 -noout -checkhost "$1" 2>/dev/null) == *'does match'* ]]
}
refuses() { # <openssl options>: the web server ends the handshake and shows no certificate
    local said
    said=$(timeout 20 openssl s_client -connect 127.0.0.1:443 "$@" </dev/null 2>&1 || true)
    [[ $said == *' alert '* && $said == *'no peer certificate available'* ]]
}
many_names() { # what Nginx says about 400 more sites with three long names each. It only looks at them
    local n
    mkdir -p "$work/many"
    for n in {1..1200}; do
        printf 'server { listen 443 ssl; server_name %063d.%063d.internal; }\n' "$n" 0
    done >"$work/many/all.conf"
    sed "s|^    include $folder/sites/|&*.conf;\n    include $work/many/|" "$folder/nginx.conf" >"$folder/ws-many.conf"
    if grep -qF "include $work/many/" "$folder/ws-many.conf"; then
        nginx -q -t -c "$folder/ws-many.conf" 2>&1 || echo "Nginx refused them"
    else
        echo "The names are not in the settings"
    fi
    rm -f "$folder/ws-many.conf"
}
web_socket() { # prints what comes back for "hello"
    python3 - "$domain" <<'CLIENT'
import base64, hashlib, os, socket, ssl, sys

context = ssl._create_unverified_context()
context.set_alpn_protocols(["http/1.1"])
connection = context.wrap_socket(socket.create_connection(("127.0.0.1", 443), 10), server_hostname=sys.argv[1])
key = base64.b64encode(os.urandom(16)).decode()
connection.sendall(
    f"GET /socket HTTP/1.1\r\nHost: {sys.argv[1]}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
    f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode()
)
answer = connection.makefile("rb")
status = answer.readline()
headers = {}
while line := answer.readline().strip():
    name, value = line.decode().split(":", 1)
    headers[name.lower()] = value.strip()
expected = hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()
if b" 101 " not in status or headers["sec-websocket-accept"] != base64.b64encode(expected).decode():
    sys.exit(f"No WebSocket: {status}")
mask = os.urandom(4)
connection.sendall(bytes([0x81, 0x85]) + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(b"hello")))
print(answer.read(2 + 5)[2:].decode())
CLIENT
}
files() {
    # Certificates go later. That has a check of its own.
    find "$folder" "$records" /etc/systemd/system -type f -not -path "$folder/certificates/*" \
        \( -path "$folder/*" -o -name '*.json' -o -name '*-web.*' -o -name '*-hold.*' -o -name '*-worker*' -o -name '*-scheduler.*' \) \
        -print0 | sort -z | xargs -0 --no-run-if-empty sha256sum
}

# Visitors: 8 of them, half of them sending forms that each have their own number.

visit() { # A web server may refuse a connection during a reload. Nothing was sent, so a browser tries again.
    local answer status=0 said=$work/said.$BASHPID
    answer=$(get "$@" -v -o /dev/null -w '%{http_code}' 2>"$said") || status=$?
    # Nginx closes a new HTTP/2 connection with "I handled nothing". The curl of Ubuntu 24.04 stops there.
    if [[ $unit == nginx.service && $status == 55 ]] && grep -q 'received GOAWAY, error=0, last_stream=0' "$said"; then status=7; fi
    if ((status == 7)); then
        echo >>"$work/refused"
        answer=$(code "$@")
    fi
    echo "$answer"
}
load_start() {
    local n
    : >"$work/go"
    : >"$work/refused"
    rm -f "$work"/load.*
    as_site tee "$base/shared/forms" </dev/null
    for n in 1 2 3 4 5 6 7 8; do
        while [[ -e $work/go ]]; do
            if ((n % 2)); then
                visit "https://$domain/visit"
            else
                visit "https://$domain/form" -d "form=$n.$RANDOM.$(date +%N)"
            fi
        done >"$work/load.$n" 2>/dev/null &
    done
    sleep 1
}
load_stop() { # sets $lost and $twice
    sleep 1
    rm -f "$work/go"
    # Not in a subshell, where the visitors would not be its children.
    wait
    cat "$work"/load.* >"$work/answers"
    lost=$(grep -vc '^200$' "$work/answers" || true)
    twice=$(as_site cat "$base/shared/forms" | sort | uniq -d | wc -l)
    echo "       $(wc -l <"$work/answers") requests, $(wc -l <"$work/refused") connected at the second try"
    if ((lost)); then echo "       lost: $(grep -v '^200$' "$work/answers" | sort | uniq -c | xargs)"; fi
}
nothing_lost() {
    # A slow server answers less often, and has lost nothing.
    check "there were enough requests to tell" test "$(wc -l <"$work/answers")" -gt 50
    same "no request was lost" "$lost" 0
    same "no form arrived twice" "$twice" 0
}

long_request() { # <release>: deploys it. Each second one visitor looks at a page and one sends a form
    local n slow
    : >"$work/answers"
    : >"$work/refused"
    as_site tee "$base/shared/forms" </dev/null
    get "https://$domain/slower" -w ' %{http_code}' >"$work/slow" &
    slow=$!
    sleep 1
    deploy "$1" &
    for n in {1..18}; do
        visit "https://$domain/visit" >>"$work/answers" &
        visit "https://$domain/form" -d "form=long.$n" >>"$work/answers" &
        sleep 1
    done
    wait "$slow" || true
    wait
    same "the old release finishes it" "$(cut -d' ' -f2- "$work/slow")" "/slower 200"
    same "every visitor waits and gets an answer" "$(sort "$work/answers" | uniq -c | xargs)" "36 200"
    same "each form arrived once" "$(as_site sort "$base/shared/forms" | uniq -c | awk '{print $1}' | sort | uniq -c | xargs)" "18 1"
    check "the new release serves" wait_for 30 serves "$1"
}

clean() {
    local id
    rm -f "$work/go" "$folder/ws-many.conf"
    if [[ -e $work/broken ]]; then
        rm -f "$(site_file ws-broken)" "$work/broken"
    fi
    for id in 9002 9001; do
        if grep -qs "\"owner\":\"$owner-$id\"" "$records/$id.json" "$records/$id.creating"; then
            "$agent" site remove "$id" </dev/null 2>/dev/null || true
        fi
    done
    if [[ -e $work/authority ]]; then "$here/test-authority.sh" stop; fi
    rm -rf "$work"
}

all() {
    local before before_change lost twice pid name slow start
    if compgen -G "$records/*.json" >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    systemctl is-active --quiet "$unit" || { echo "$unit does not run." >&2; exit 1; }
    trap clean EXIT
    mkdir -p "$work"
    if [[ $server == nginx && $domain == *.internal ]]; then
        : >"$work/authority"
        "$here/test-authority.sh" start "$domain" "www.$domain" "$alias" "$long" "$second" "www.$second"
    fi
    before=$(files)
    make_site
    check "the site answers" wait_for 120 up "$domain"

    echo "Names"
    for name in "$domain" "$alias" "www.$domain"; do
        check "$name has its certificate" wait_for 120 has_certificate "$name"
    done
    same "the domain serves the app" "$(get "https://$domain/a")" "one /a"
    same "the alias serves the app" "$(get "https://$alias/a")" "one /a"
    same "www redirects, with its path and query" "$(goes_to "https://www.$domain/a/b?c=1&d=2")" "301 https://$domain/a/b?c=1&d=2"
    check "HTTP redirects to HTTPS, with its path and query" \
        grep -qxF -e "301 https://$domain/a/b?c=1" -e "308 https://$domain/a/b?c=1" <<<"$(goes_to "http://$domain/a/b?c=1")"
    check "a name that no site has does not show one" fails grep -q '^one ' <<<"$(get https://nobody.internal/a -k || true)"
    check "and gets no certificate" refuses -servername nobody.internal
    check "nor does a visitor who gives no name" refuses -noservername
    # No public authority knows it.
    if [[ $domain == *.internal ]]; then
        check "a name of ${#long} characters has its certificate" wait_for 120 has_certificate "$long"
        same "and serves the app" "$(get "https://$long/a")" "one /a"
    fi
    if [[ $server == nginx ]]; then same "and hundreds more fit beside it" "$(many_names)" ""; fi

    echo "Protocols"
    same "HTTP/2" "$(get "https://$domain/up" --http2 -o /dev/null -w '%{http_version}')" 2
    same "gzip for those who ask" "$(header /big content-encoding -H 'Accept-Encoding: gzip')" gzip
    same "and the same page inside" "$(get "https://$domain/big" --compressed | sha256sum)" "$(get "https://$domain/big" | sha256sum)"
    same "plain for the others" "$(header /big content-encoding)" ""
    same "WebSockets" "$(web_socket 2>&1 || true)" HELLO

    same "an answer with 24 KB of headers" "$(code "https://$domain/room") $(header /room 'x-room-[0-9]*' | wc -c)" "200 24020"

    echo "What the app sees"
    same "the visitor's address, scheme and host" "$(get "https://$domain/headers" --interface 127.0.0.2)" \
        "[[\"127.0.0.2\"], [\"https\"], [\"$domain\"]]"
    same "and nobody can invent them" \
        "$(get "https://$domain/headers" --interface 127.0.0.2 -H 'X-Forwarded-For: 198.51.100.9' -H 'X-Forwarded-Proto: http' -H 'X-Forwarded-Host: other.example')" \
        "[[\"127.0.0.2\"], [\"https\"], [\"$domain\"]]"

    echo "Security headers"
    same "HTTPS only from now on" "$(header /up strict-transport-security)" "max-age=31536000"
    same "a short referrer" "$(header /up referrer-policy)" strict-origin-when-cross-origin
    same "the app's own value wins" "$(header /own strict-transport-security) $(header /own referrer-policy)" "max-age=60 no-referrer"
    same "the web server keeps its name to itself" "$(header /up server)" "$nameless"

    echo "A deploy under load"
    load_start
    get "https://$domain/slow" -w ' %{http_code}' >"$work/slow" &
    slow=$!
    sleep 1
    deploy two
    check "the new release serves" wait_for 30 serves two
    load_stop
    nothing_lost
    wait "$slow" 2>/dev/null || true
    same "a slow request that had begun is finished by the old release" "$(<"$work/slow")" "one /slow 200"

    echo "A deploy while the old release still works on a request for 16 seconds"
    long_request one

    echo "A site that is away for 5 seconds"
    "$agent" unit 9001 stop web </dev/null
    (sleep 5 && "$agent" unit 9001 start web </dev/null) &
    start=$SECONDS
    same "a visitor waits for it" "$(code "https://$domain/up")" 200
    check "and not in vain" test $((SECONDS - start)) -ge 4
    wait

    echo "Another site under load"
    load_start
    apply 9002 "$second" '[]' false >&2
    check "it has its certificate" wait_for 60 has_certificate "$second"
    apply 9002 "$second" '["www.blog.internal"]' false >&2
    check "it can be removed" "$agent" site remove 9002 </dev/null
    load_stop
    nothing_lost
    check "nothing of it stays" fails test -e "$(site_file ws-blog)"

    echo "A configuration that the web server refuses"
    before_change=$(files)
    pid=$(systemctl show -p MainPID --value "$unit")
    : >"$work/broken"
    echo '} this is not a site {' >"$(site_file ws-broken)"
    check "a change of the site fails" fails apply 9001 "$domain" '[]' true
    rm -f "$(site_file ws-broken)" "$work/broken"
    same "its files are the ones from before" "$(files)" "$before_change"
    same "the web server never stopped" "$(systemctl show -p MainPID --value "$unit")" "$pid"
    same "the old names still work" "$(code "https://$domain/up") $(code "https://$alias/up")" "200 200"
    apply 9001 "$domain" '[]' true >&2
    check "without the bad file the change works" wait_for 30 fails up "$alias"
    apply 9001 "$domain" "[\"$alias\"]" true >&2
    check "and can be taken back" wait_for 60 up "$alias"

    echo "The agent again"
    before_change=$(files)
    "$agent" configure </dev/null >/dev/null
    same "it changes no file" "$(files)" "$before_change"
    same "and has no complaint" "$("$agent" tuning status </dev/null)" ""

    echo "The checks notice a loss"
    load_start
    "$agent" unit 9001 stop web </dev/null
    sleep 33
    "$agent" unit 9001 start web </dev/null
    load_stop
    check "a site that is away for 33 seconds loses requests" test "$lost" -gt 0

    echo "Removal"
    check "the site can be removed" "$agent" site remove 9001 </dev/null
    same "the files are the ones from before the site" "$(files)" "$before"
    check "the domain shows nothing" fails up "$domain"
    if [[ $server == nginx ]]; then
        systemctl start sokmo-certificates.service
        check "its certificate stays for an hour" test -e "$folder/certificates/$domain.pem"
        check "but nobody gets it" refuses -servername "$domain"
        find /var/lib/sokmo-certificates/gone -type f -exec touch -d '61 minutes ago' {} +
        systemctl start sokmo-certificates.service
        same "and then goes" "$(find "$folder/certificates" /etc/letsencrypt/{live,archive,renewal} -name "*$domain*" -o -name "$alias*")" ""
    fi

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "All checks passed."
}

case ${2:-} in
all) all ;;
files) files ;;
clean) clean ;;
*) usage ;;
esac
