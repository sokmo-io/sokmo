#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about apps that reach PostgreSQL over its socket:
# that the web unit, the workers, the scheduler and a deploy all get in, that each site gets into its own
# database and no other, that a wrong password goes unnoticed there and not at the network address, and
# that the agent reads both forms of the address. It makes three small sites and restarts PostgreSQL
# twice, so run it only on a server you can throw away. Needs root, python3, Ubuntu 24.04 or 26.04 set up
# by the panel for apps and databases, no sites, and the sokmo-agent to test at /usr/sbin/sokmo-agent
# after `sokmo-agent configure`.
#
#   test-agent-database-socket.sh all             every check, about a minute
#   test-agent-database-socket.sh all old-agent   the same for an agent before 0.16.0, which reads no option
#   test-agent-database-socket.sh clean           remove the sites after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
socket=/var/run/postgresql
first=OnlyAnExample0123456789abcdefghi
second=AnotherExample0123456789abcdefgh
unit=postgresql@$(pg_lsclusters --no-header 2>/dev/null | awk '$3 == 5432 { print $1; exit }')-main.service
failures=0
export LC_ALL=C.UTF-8

[[ $(uname) == Linux && $EUID == 0 ]] || { echo "Run as root on a server you can throw away." >&2; exit 1; }
# The agent reads its input to the end, and an SSH session may leave it open.
exec </dev/null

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
    [[ $2 == "$3" ]] || printf '       found:    %.300s\n       expected: %.300s\n' "$2" "$3"
}
matches() { grep -qE -- "$2" <<<"$1"; }
lacks() { [[ $1 != *"$2"* ]]; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.5
    done
    return 1
}
sql() { runuser -u postgres -- psql -XAtqw -p 5432 -v ON_ERROR_STOP=1 -d "${2:-postgres}" -c "$1"; }

# Sites: 1 shop and 2 wiki with an account each, 3 news in the account of shop

name() { case $1 in 1) echo socketshop ;; 2) echo socketwiki ;; 3) echo socketnews ;; esac; }
user() { if [[ $1 == 3 ]]; then name 1; else name "$1"; fi; }
base() { echo "/home/$(user "$1")/$(name "$1")"; }
web_field=''
if grep -qs nginx /var/lib/sokmo/web_server.json; then web_field=',"web_server":"nginx"'; fi
if grep -qs pitu /var/lib/sokmo/web_server.json; then web_field=',"web_server":"pitu"'; fi
spec() { # <site>
    local share=''
    if [[ $1 == 3 ]]; then share='"share_with":"owner-1",'; fi
    printf '{"id":%s,"user":"%s","database":"%s_db",%s"owner":"owner-%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":false,"port":%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$(user "$1")" "$(name "$1")" "$share" "$1" "$(name "$1")" "$(name "$1")" "$((8100 + $1))" "$web_field"
}
set_password() { # <site> <password>
    printf '{"password":"%s"}' "$2" | "$agent" db create "$1"
}
network() { # <site> <password>
    local db
    db=$(name "$1")_db
    echo "postgres://$db:$2@127.0.0.1:5432/$db"
}
over_socket() { echo "$(network "$@")?host=$socket"; }
as_panel() { # <site> <command for dash>: the way the panel runs a deploy and the commands of a person
    runuser -u sokmo -- sudo -n -u "$(user "$1")" /usr/bin/dash -c "cd /; $2"
}
env_is() { # <site> <address>
    printf 'APP_ENV=production\nDATABASE_URL=%s\n' "$2" >"$(base "$1")/shared/.env"
}

# What each unit runs. It asks the database for who it is and how it came, and writes that down.
app() { # <port>
    cat <<PYTHON
#!/usr/bin/python3
import os, signal, subprocess, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
shared = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.realpath(__file__)))), "shared")
QUESTION = "SELECT current_user || ' ' || coalesce(host(inet_client_addr()), 'socket')"
def ask():
    lines = open(os.path.join(shared, ".env")).read().splitlines()
    address = next(line.split("=", 1)[1] for line in lines if line.startswith("DATABASE_URL="))
    said = subprocess.run(["/usr/bin/psql", "-XAtqw", address, "-c", QUESTION], capture_output=True, text=True)
    return (said.stdout or said.stderr).strip()
def note(name):
    with open(os.path.join(shared, "said-" + name), "w") as file:
        file.write(ask())
if sys.argv[1:] == ["schedule:run"]:
    sys.exit(note("scheduler"))
if sys.argv[1:] == ["migrate"]:
    sys.exit(note("deploy"))
if sys.argv[1:]:
    note("worker")
    signal.pause()
class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        body = ask().encode()
        self.send_response(200)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *_):
        pass
ThreadingHTTPServer(("127.0.0.1", $1), Site).serve_forever()
PYTHON
}
make_site() { # <site>
    local user release shared
    user=$(user "$1")
    release=$(base "$1")/releases/one
    shared=$(base "$1")/shared
    spec "$1" | "$agent" site apply >/dev/null 2>&1
    set_password "$1" "$first" >/dev/null
    runuser -u "$user" -- mkdir -p "$release" "$shared"
    app "$((8100 + $1))" | install -m 750 -o "$user" -g "$(id -gn "$user")" /dev/stdin "$release/app"
    install -m 600 -o "$user" -g "$(id -gn "$user")" /dev/null "$shared/.env"
    runuser -u "$user" -- ln -sfn "$release" "$(base "$1")/current"
}
page() { curl -s -m 10 "http://127.0.0.1:$((8100 + $1))/"; } # <site>
answers() { [[ $(page "$1") == "$(name "$1")_db $2" ]]; }     # <site> <how>
said() { cat "$(base "$1")/shared/said-$2" 2>/dev/null || true; } # <site> <unit>
look() { "$agent" site look "$1" / "$(($(date +%s) - 60))" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["login"])'; }
counted() { "$agent" site diagnose "$1" | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["postgres"]["max_connections"])'; }
try() { # <account> <address>: what PostgreSQL says to a person of this account
    (cd / && runuser -u "$1" -- psql -XAtqw "$2" -c 'SELECT current_user' 2>&1) || true
}

clean() {
    local id
    for id in 3 2 1; do
        if [[ -e /var/lib/sokmo/sites/$id.json || -e /var/lib/sokmo/sites/$id.creating ]] &&
            [[ $(cat "/var/lib/sokmo/sites/$id".* 2>/dev/null) == *"$(name "$id")"* ]]; then
            "$agent" site remove "$id" --drop-database <<<'{"copies":[]}' >/dev/null 2>&1 || echo "Could not remove site $id." >&2
        fi
    done
}

all() {
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away, or run clean first." >&2
        exit 1
    fi
    trap clean EXIT
    echo "== The rules of PostgreSQL"
    check "the socket is there" test -S "$socket/.s.PGSQL.5432"
    local rules
    rules=$(sql "SELECT DISTINCT type, auth_method, options FROM pg_hba_file_rules WHERE type = 'local'")
    same "over the socket the Linux user counts, by the list of Sokmo" "$rules" 'local|peer|{map=sokmo}'
    same "nobody comes in without a check" "$(sql "SELECT count(*) FROM pg_hba_file_rules WHERE auth_method = 'trust'")" 0

    for id in 1 2 3; do make_site "$id"; done
    same "making sites changed no rule" \
        "$(sql "SELECT DISTINCT type, auth_method, options FROM pg_hba_file_rules WHERE type = 'local'")" "$rules"

    echo "== Each site gets into its own database"
    local shop wiki news found
    shop=$(over_socket 1 "$first")
    wiki=$(over_socket 2 "$first")
    news=$(over_socket 3 "$first")
    same "shop into its own" "$(try socketshop "$shop")" socketshop_db
    same "wiki into its own" "$(try socketwiki "$wiki")" socketwiki_db
    same "two sites of one account, each into its own" \
        "$(try socketshop "$news")" socketnews_db
    check "shop is not let in as wiki, even with the password" \
        matches "$(try socketshop "$wiki")" 'Peer authentication failed'
    check "wiki is not let in as shop" matches "$(try socketwiki "$shop")" 'Peer authentication failed'
    check "wiki is not let in as news" matches "$(try socketwiki "$news")" 'Peer authentication failed'
    check "shop does not get into the database of wiki as itself" \
        matches "$(try socketshop "${shop/5432\/socketshop_db/5432\/socketwiki_db}")" 'permission denied for database'
    check "nor is a site let in as postgres" \
        matches "$(try socketshop "postgres://postgres:x@127.0.0.1:5432/postgres?host=$socket")" 'Peer authentication failed'
    check "another account of the server gets in nowhere" matches "$(try nobody "$shop")" 'Peer authentication failed'

    echo "== The password"
    same "a wrong one goes unnoticed over the socket" "$(try socketshop "$(over_socket 1 "$second")")" socketshop_db
    check "and is refused at the network address" \
        matches "$(try socketshop "$(network 1 "$second")")" 'password authentication failed'
    same "the right one works at the network address" "$(try socketshop "$(network 1 "$first")")" socketshop_db

    echo "== Every part of an app, inside its unit"
    env_is 1 "$shop"
    env_is 2 "$wiki"
    env_is 3 "$news"
    for id in 1 2 3; do
        "$agent" unit "$id" start web
        check "$(name "$id"): the web unit" wait_for 15 answers "$id" socket
    done
    "$agent" unit 1 start workers
    check "a worker" wait_for 15 test -s "$(base 1)/shared/said-worker"
    same "comes over the socket too" "$(said 1 worker)" 'socketshop_db socket'
    systemctl start socketshop-scheduler.service || true
    same "the scheduler" "$(said 1 scheduler)" 'socketshop_db socket'
    as_panel 1 "cd $(base 1)/current && ./app migrate" || true
    same "a deploy, the way the panel runs it" "$(said 1 deploy)" 'socketshop_db socket'

    echo "== After a restart of PostgreSQL"
    check "PostgreSQL restarts" systemctl restart "$unit"
    check "the app that ran on gets in again" wait_for 15 answers 1 socket

    echo "== What the agent says"
    same "the login works" "$(look 1)" ok
    check "the diagnosis counts the connections" matches "$(counted 1)" '^[0-9]+$'
    env_is 1 "$(network 1 "$first")"
    same "the same with the network address" "$(look 1)" ok
    check "the app follows its address" answers 1 127.0.0.1
    check "and the diagnosis too" matches "$(counted 1)" '^[0-9]+$'
    env_is 1 "$(network 1 "$second")"
    same "a wrong password there is seen" "$(look 1)" refused_password
    env_is 1 "$(over_socket 1 "$first" | sed 's/socketshop_db/socketwiki_db/g')"
    found=$(look 1)
    if [[ $old_agent == yes ]]; then
        same "an old agent tries the network address, where wiki has the same password" "$found" ok
    else
        same "a login that the socket does not let in is seen" "$found" refused_password
    fi

    echo "== A new password"
    env_is 1 "$shop"
    check "the agent sets it" set_password 1 "$second"
    same "the network address takes it" "$(try socketshop "$(network 1 "$second")")" socketshop_db
    check "and not the old one" matches "$(try socketshop "$(network 1 "$first")")" 'password authentication failed'
    check "the app on the socket does not notice" answers 1 socket

    echo "== After a site is removed"
    check "news goes" "$agent" site remove 3 --drop-database <<<'{"copies":[]}'
    check "its account is not let in as news any more" matches "$(try socketshop "$news")" 'Peer authentication failed'
    check "shop, with the same account, still works" answers 1 socket
    check "PostgreSQL restarts once more" systemctl restart "$unit"
    check "wiki works" wait_for 15 answers 2 socket

    clean
    trap - EXIT
    echo "== At the end"
    same "no site is left in the list of PostgreSQL" \
        "$(sql "SELECT count(*) FROM pg_ident_file_mappings WHERE pg_username LIKE 'socket%'")" 0
    same "and no database" "$(sql "SELECT count(*) FROM pg_database WHERE datname LIKE 'socket%'")" 0
    same "the rules are as they were" \
        "$(sql "SELECT DISTINCT type, auth_method, options FROM pg_hba_file_rules WHERE type = 'local'")" "$rules"
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

old_agent=no
case $* in
all) all ;;
'all old-agent')
    old_agent=yes
    all
    ;;
clean) clean ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
