#!/usr/bin/env bash
# Proves on a real server what visitors get who come to it but not to a site: by its address, or by a name
# that no site has. Every answer is tried over IPv4 and IPv6. In between: the sites keep theirs, the questions
# of certificate authorities still get through, a refused answer changes nothing, and a site that goes leaves
# no hole. docs/decisions/0031-visitors-without-a-site.md has the design. Run it only on a server you can throw
# away. Needs root, Ubuntu 24.04 or 26.04 with the web server from ops/provision/07-*.sh, the login sokmo, the
# group sokmo-sites, no sites, the sokmo-agent to test at /usr/sbin/sokmo-agent after `sokmo-agent configure`,
# and "app" in /var/lib/sokmo/role.json. Not for a server that also has the panel.
#
#   test-agent-visitors.sh <caddy|nginx> all            every check, about a minute
#   test-agent-visitors.sh <caddy|nginx> all <domain>   the same, and a public certificate for this name while
#                                                       nobody else gets an answer: its DNS leads to this server
#   test-agent-visitors.sh <caddy|nginx> clean          remove what the checks made
set -Eeuo pipefail

server=${1:-}
domain=${3:-shop.internal}
stranger=nobody.internal
owner=visitors-test
agent=/usr/sbin/sokmo-agent
records=/var/lib/sokmo/sites
pages=/var/lib/sokmo-visitors
state=/var/lib/sokmo/visitors.json
work=/var/tmp/sokmo-visitors-test
base=/home/vstest/vs-shop
challenges=/var/lib/sokmo-certificates/www/.well-known/acme-challenge
failures=0
export LC_ALL=C.UTF-8

usage() {
    sed -n '/^#   test-agent-visitors/,/^set /{/^#/s/^# *//p;}' "$0" >&2
    exit 2
}

case $server in
caddy)
    unit=caddy.service
    # By itself, a server leads every name to https://.
    today=308
    field=''
    file() { echo "/etc/caddy/sites/$1.caddy"; }
    ;;
nginx)
    unit=nginx.service
    today=301
    field=',"web_server":"nginx"'
    file() { echo "/etc/nginx/sites/$1.conf"; }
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

# The site, whose app says which name and path it was asked for

site() { # <domain>
    printf '{"id":9101,"user":"vstest","database":"vstest_db","owner":"%s","slug":"vs-shop","domain":"%s","aliases":[],"www_redirect":false,"port":8911,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$owner" "$1" "$field" | "$agent" site apply 2>&1
}
as_site() { (cd / && umask 027 && exec runuser -u vstest -- "$@"); }
make_site() {
    site "$domain" >"$work/site.log"
    as_site mkdir -p "$base/releases/one" "$base/shared"
    as_site tee "$base/releases/one/app" >/dev/null <<'APP'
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
    def do_GET(self):
        body = f"shop {self.headers['Host']} {self.path}".encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


ThreadingHTTPServer((os.environ["SERVER_HOST"], int(os.environ["SERVER_PORT"])), App).serve_forever()
APP
    as_site chmod 750 "$base/releases/one/app"
    as_site ln -sfn "$base/releases/one" "$base/current"
    "$agent" unit 9101 restart all </dev/null
}
app_is_up() { [[ $(curl -s -m 5 http://127.0.0.1:8911/up) == shop* ]]; }

# Visitors. "address" comes by the server's address, and every other name by that name.

loopback() { if [[ $1 == 4 ]]; then echo 127.0.0.1; else echo '[::1]'; fi; }
ask() { # <4|6> <name> <path> [curl options]
    local family=$1 name=$2 path=$3 ip
    shift 3
    ip=$(loopback "$family")
    if [[ $name == address ]]; then
        curl -gs -m 10 "$@" "http://$ip$path"
    else
        curl -gs -m 10 --resolve "$name:80:$ip" "$@" "http://$name$path"
    fi
}
gets() { # <4|6> <name>: the status and where it leads, or "closed"
    local answer status=0
    answer=$(ask "$1" "$2" '/a/b?c=1' -o /dev/null -w '%{http_code} %{redirect_url}') || status=$?
    # 52: closed without a word. 56: closed with a reset.
    if ((status == 52 || status == 56)); then
        echo closed
    elif ((status)); then
        echo "curl $status"
    else
        echo "${answer% }"
    fi
}
title() { ask "$1" "$2" / | grep -oE '<title>[^<]*' | cut -d'>' -f2; }
header() { ask "$1" "$2" / -o /dev/null -D - | tr -d '\r' | sed -nE "s/^$3: //Ip"; }
named_site() { # <why>: the site has its own name, whatever strangers get
    local family
    for family in 4 6; do
        same "$1, $domain leads to its own https:// over IPv$family" \
            "$(gets "$family" "$domain" | cut -d' ' -f2)" "https://$domain/a/b?c=1"
    done
}

answer() { # <address> <domain>: each an answer as JSON
    printf '{"address":%s,"domain":%s}' "$1" "$2" | "$agent" visitors apply 2>&1
}
both() { answer "$1" "$1"; }
# Nginx may give a visitor to a process from before the reload. The agent waits for that only when it visits.
settle() { sleep 1; }
by_itself() { printf '{}' | "$agent" visitors apply 2>&1; }
each() { # <what> <expected>: the same for both questions and both families
    local family name
    for family in 4 6; do
        for name in address "$stranger"; do
            same "$1, over IPv$family by ${name/$stranger/an unknown name}" "$(gets "$family" "$name")" "$2"
        done
    done
}
files() {
    local path
    for path in "$(file _visitors)" "$pages/address.html" "$pages/domain.html" "$state"; do
        if [[ -e $path ]]; then sha256sum "$path"; else echo "none $path"; fi
    done
}

clean() {
    if [[ -e $work ]]; then
        rm -f "$(file vs-broken)" "$challenges/visitors-test"
        by_itself >/dev/null || true
    fi
    if grep -qs "\"owner\":\"$owner\"" "$records/9101.json" "$records/9101.creating"; then
        "$agent" site remove 9101 </dev/null >/dev/null 2>&1 || true
    fi
    rm -rf "$work"
}

all() {
    local before today_address family name own
    if compgen -G "$records/*.json" >/dev/null || [[ -e $state ]]; then
        echo "This server has sites, or answers for visitors. Use one you can throw away." >&2
        exit 1
    fi
    systemctl is-active --quiet "$unit" || { echo "$unit does not run." >&2; exit 1; }
    trap clean EXIT
    mkdir -p "$work"

    if [[ $domain != *.internal ]]; then
        echo "A certificate while nobody else gets an answer"
        both '{"answer":"nothing"}' >/dev/null
        make_site
        check "$domain gets a public certificate" wait_for 180 curl -s -m 10 -o /dev/null "https://$domain/up"
        by_itself
    else
        make_site
    fi
    check "the app of the site runs" wait_for 60 app_is_up

    echo "Nobody has chosen"
    same "a name leads to its https://" "$(gets 4 "$stranger")" "$today https://$stranger/a/b?c=1"
    today_address=$(gets 6 address)

    echo "The short page"
    check "the agent takes it" both '{"answer":"page"}'
    each "it is there, and not a page that exists" 404
    same "the address has its words" "$(title 4 address)" "There is no site at this address"
    same "a domain has its own" "$(title 6 "$stranger")" "No site here yet"
    for name in address "$stranger"; do
        check "nothing may run in it" grep -q "default-src 'none'" <<<"$(header 4 "$name" Content-Security-Policy)"
        same "nobody keeps it, by $name" "$(header 4 "$name" Cache-Control)" no-store
        check "it names nobody, by $name" fails grep -qiE "sokmo|caddy|nginx|vs-shop|${domain//./\\.}" <<<"$(ask 4 "$name" / -i)"
    done
    named_site "beside it"
    if [[ $server == nginx ]]; then
        # Caddy answers these by itself, before its sites. A public certificate proves that.
        mkdir -p "$challenges"
        echo proof >"$challenges/visitors-test"
        chmod 644 "$challenges/visitors-test"
        same "a certificate authority gets its proof" "$(ask 4 "$stranger" /.well-known/acme-challenge/visitors-test)" proof
    fi

    echo "A page of one's own"
    own='{"answer":"page","own":{"title":"We open soon <b>","text":"First line\nSecond & last"}}'
    check "the agent takes it" both "$own"
    same "its title is text" "$(title 4 "$stranger")" 'We open soon &lt;b&gt;'
    check "so is the rest" grep -q 'Second &amp; last' <<<"$(ask 6 address /)"

    echo "What does not work changes nothing"
    before=$(files)
    check "an address that is not on the web" fails both '{"answer":"send","to":"file:///etc/passwd"}'
    check "a site that is not here" fails both '{"answer":"site","id":9102}'
    echo 'this is no configuration {' >"$(file vs-broken)"
    check "a configuration that the web server refuses" fails both '{"answer":"nothing"}'
    rm -f "$(file vs-broken)"
    same "the files are those of before" "$(files)" "$before"
    each "and so is the answer" 404

    echo "Send visitors on"
    check "the agent takes it" both '{"answer":"send","to":"https://www.example.com/welcome"}'
    each "always to that address, without the path" "302 https://www.example.com/welcome"
    named_site "beside it"
    check "to a name of this server" both "{\"answer\":\"send\",\"to\":\"http://$stranger/\"}"
    same "the address leads there" "$(gets 4 address)" "302 http://$stranger/"
    same "and it goes no further, so there is no circle" "$(gets 4 "$stranger")" closed

    echo "One of the sites"
    check "the agent takes it" both '{"answer":"site","id":9101}'
    for family in 4 6; do
        for name in address "$stranger"; do
            same "the site answers with its own name, over IPv$family by $name" "$(ask "$family" "$name" '/a?b=1')" "shop $domain /a?b=1"
        done
    done
    named_site "beside it"

    echo "Two questions, two answers"
    check "the agent takes them" answer '{"answer":"nothing"}' '{"answer":"site","id":9101}'
    for family in 4 6; do
        same "the address is silent over IPv$family" "$(gets "$family" address)" closed
        same "a domain shows the site over IPv$family" "$(ask "$family" "$stranger" /a)" "shop $domain /a"
    done

    echo "What the server did by itself"
    check "the agent takes it" by_itself
    settle
    same "nothing of ours is left" "$(files | grep -vc '^none ')" 0
    same "a name leads to its https:// again" "$(gets 4 "$stranger")" "$today https://$stranger/a/b?c=1"
    same "the address does what it did" "$(gets 6 address)" "$today_address"
    answer '{"answer":"nothing"}' '{"answer":"site","id":9101}' >/dev/null

    echo "The site changes its name"
    if [[ $domain == *.internal ]]; then
        site store.internal >/dev/null
        settle
        same "visitors without a site still see it, by its new name" "$(ask 4 "$stranger" /a)" "shop store.internal /a"
        site "$domain" >/dev/null
    fi

    echo "The site goes"
    "$agent" site remove 9101 </dev/null >/dev/null
    settle
    same "the short page takes its place" "$(title 4 "$stranger")" "No site here yet"
    same "the other answer stays" "$(gets 4 address)" closed

    echo "No answer"
    check "the agent takes it" both '{"answer":"nothing"}'
    each "the connection closes" closed

    echo "A restart"
    systemctl restart "$unit"
    check "the web server starts with the answers" wait_for 30 systemctl is-active "$unit"
    each "and has not forgotten them" closed

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "All checks passed."
}

case ${2:-} in
all) all ;;
clean) clean ;;
*) usage ;;
esac
