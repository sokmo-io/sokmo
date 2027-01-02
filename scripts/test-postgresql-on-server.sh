#!/usr/bin/env bash
# Proves on a real server that Sokmo works with one version of PostgreSQL, from the setup to a restore:
# the setup script, the tuning, a site with its database and a login for a person, the numbers in the
# panel, "Restart PostgreSQL", a backup by the agent, its restore into a copy, the switch and the way
# back, the weekly restore test, and the same version on a server for databases only.
#
# CI runs the queries and the restores with every version (test-postgresql-versions.sh). It has no setup,
# no agent as a service and no site. This script has them, so run it with each version before a release.
#
# The PostgreSQL that is on the server is put aside, stopped, and comes back at the end. The cluster, the
# packages and the site of the test go. It restarts databases, kills processes and fills the disk for a
# moment, so run it only on a server you can throw away. Needs root, Ubuntu 24.04 or 26.04 set up by
# Sokmo with its own PostgreSQL and no sites, 10 GB free, the sokmo-agent to test at /usr/sbin/sokmo-agent,
# and: apt-get install age python3-cryptography. Copy the folders scripts, ops and crates/sokmo-engine/src
# to the server, and keep their places. Without a web server it runs Sokmo's step for Caddy, which stays.
#
#   test-postgresql-on-server.sh 19          the whole row for PostgreSQL 19, about 15 minutes
#   test-postgresql-on-server.sh 19 short    without the scripts for one part each, about 2 minutes
#   test-postgresql-on-server.sh clean       put everything back after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
root=$(cd "$(dirname "$0")/.." && pwd)
store=/root/sokmo-postgresql-check
state=/var/lib/sokmo
# The only site. Its account, its database and the owner's mark.
account=pgrow
db=pgrow_db
owner="owner-pgrow"
port=8101
password=OnlyAnExample0123456789abcdefghi
person=${db}_report
person_password=PersonExample0123456789abcdefghi
site="{\"name\":\"$db\",\"owner\":\"$owner\"}"
socket=/var/run/postgresql
storage_port=9179
storage_pid=
failures=0
passed=0
export LC_ALL=C.UTF-8

[[ $(uname) == Linux && $EUID == 0 ]] || { echo "Run as root on a server you can throw away." >&2; exit 1; }
# The agent reads its input to the end, and an SSH session may leave it open.
exec </dev/null

check() { # <what> <command…>
    local what=$1 said
    shift
    if said=$("$@" 2>&1); then
        echo "[ok]   $what"
        passed=$((passed + 1))
    else
        echo "[FAIL] $what"
        [[ -z $said ]] || printf '       it said:  %.300s\n' "${said##*$'\n'}"
        failures=$((failures + 1))
    fi
}
same() { # <what> <found> <expected>
    check "$1" test "$2" = "$3"
    [[ $2 == "$3" ]] || printf '       found:    %.300s\n       expected: %.300s\n' "$2" "$3"
}
has() { [[ $1 == *"$2"* ]]; }
fails() { ! "$@"; }
part() { # <what> <command…>: another script of this folder, with its own checks
    local what=$1 log=$store/part.log bad
    shift
    echo "== $what"
    if "$@" >"$log" 2>&1; then bad=0; else bad=1; fi
    # On a server where somebody copied the agent by hand, its package is not there.
    grep -v 'no packages found matching sokmo-agent' "$log" | sed 's/^/   /'
    passed=$((passed + $(grep -c '^\[ok\]' "$log" || true)))
    same "$what: nothing failed" "$bad $(grep -c '^\[FAIL\]' "$log" || true)" "0 0"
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
sql() { runuser -u postgres -- psql -XAtqw -p 5432 -v ON_ERROR_STOP=1 -d "${2:-postgres}" -c "$1"; }
value() { # <expression>: from the JSON of the input, which is `d`. Nothing when that is no JSON
    python3 -I 2>/dev/null -c 'import json, sys
d = json.loads(sys.stdin.read().replace("\n", ""))
v = eval(sys.argv[1])
print(json.dumps(v) if isinstance(v, (bool, list, dict)) or v is None else v)' "$1"
}
cluster() { pg_lsclusters --no-header | awk -v v="$1" -v n="$2" '$1 == v && $2 == n { print $3, $4 }'; } # <version> <name>
on_port() { pg_lsclusters --no-header | awk '$3 == 5432 { print $1, $2 }'; }
facts() { "$agent" version 2>/dev/null; }
pid() { systemctl show -p MainPID --value "postgresql@$version-main.service"; }

# The server as it was

packages() { dpkg-query -W -f='${db:Status-Abbrev} ${Package}\n' 'postgresql-*' 2>/dev/null | awk '$1 == "ii" { print $2 }' | sort; }
put_aside() {
    local old name
    read -r old name <<<"$(on_port)"
    [[ $name == main ]] || { echo "Expected one PostgreSQL named main on port 5432." >&2; exit 1; }
    [[ -z $(sql "select datname from pg_database where datname not in ('postgres', 'template0', 'template1')") ]] ||
        { echo "This server has databases. Use one you can throw away." >&2; exit 1; }
    [[ -z $(cluster "$version" main) || $version == "$old" ]] ||
        { echo "PostgreSQL $version is here too, and this test would drop it." >&2; exit 1; }
    packages >"$store/packages"
    cp -a "/etc/postgresql/$old/main" "$store/config"
    for name in role.json web_server.json; do
        if [[ -e $state/$name ]]; then cp -a "$state/$name" "$store/$name"; fi
    done
    echo "$old" >"$store/old"
    pg_ctlcluster "$old" main stop
    pg_renamecluster "$old" main aside
    # pg_createcluster takes the first port that no cluster has in its settings.
    pg_conftool "$old" aside set port 5499
    echo manual >"/etc/postgresql/$old/aside/start.conf"
    systemctl daemon-reload
    echo "$version" >"$store/made"
}
put_back() {
    [[ -d $store ]] || return 0
    trap - EXIT
    set +e
    local old made extra
    stop_storage
    if [[ -e $store/app-network ]]; then ip netns delete sokmo-pgrow; fi
    if [[ -e $state/sites/1.json && $(<"$state/sites/1.json") == *"$owner"* ]]; then remove_site >/dev/null 2>&1; fi
    old=$(cat "$store/old" 2>/dev/null)
    made=$(cat "$store/made" 2>/dev/null)
    if [[ -n $old && -n $(cluster "$old" aside) ]]; then
        # Only now is it sure that `main` is the cluster of this test.
        if [[ -n $made ]]; then
            [[ -z $(cluster "$made" main) ]] || pg_dropcluster --stop "$made" main
            # pg_dropcluster leaves the files that Sokmo added to the settings.
            if [[ -z $(cluster "$made" main) ]]; then
                rm -rf "/etc/postgresql/$made/main"
                rmdir "/etc/postgresql/$made" 2>/dev/null
            fi
        fi
        pg_renamecluster "$old" aside main
    fi
    if [[ -n $old && -n $(cluster "$old" main) ]]; then
        cp -a "$store/config/." "/etc/postgresql/$old/main/"
        systemctl daemon-reload
        systemctl reset-failed "postgresql@$old-main.service" 2>/dev/null
        [[ $(cluster "$old" main) == *online* ]] || pg_ctlcluster "$old" main start
    fi
    for name in role.json web_server.json; do
        if [[ -e $store/$name ]]; then cp -a "$store/$name" "$state/$name"; else rm -f "$state/$name"; fi
    done
    # What this run installed, and nothing else of apt.
    if [[ -n $made ]]; then
        extra=$(comm -13 "$store/packages" <(packages) | grep -E "^postgresql-(client-)?$made(-jit)?\$")
        # shellcheck disable=SC2086 # one name for each word
        [[ -z $extra ]] || DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l apt-get purge -y -q $extra >/dev/null
    fi
    "$agent" configure >/dev/null
    if [[ -n $old && $(on_port) == "$old main" && $(cluster "$old" main) == *online* ]]; then
        rm -rf "$store"
        echo "PostgreSQL $old of this server is back."
    else
        echo "PostgreSQL $old did not come back. What was saved is in $store." >&2
        failures=$((failures + 1))
    fi
    set -e
}

# The setup, as the panel runs it. The steps for packages, the firewall and SSH know no PostgreSQL.

setup() { # <role> [private address]
    SOKMO_POSTGRES_VERSION=$version SOKMO_SERVER_ROLE=$1 SOKMO_PRIVATE_IPV4=${2:-} \
        bash "$root/ops/provision/05-postgresql.sh"
}
becomes() { # <role>
    printf '"%s"\n' "$1" >"$state/role.json"
    "$agent" configure
}
tuned() { # what Sokmo wrote is what PostgreSQL uses
    local file=/etc/postgresql/$version/main/conf.d/50-sokmo.conf
    same "PostgreSQL reads every file without a mistake" \
        "$(sql "select count(*) from pg_file_settings where error is not null")" 0
    same "every setting of Sokmo is in force" \
        "$(sql "select count(*) from pg_settings where sourcefile = '$file' and not pending_restart")" \
        "$(grep -c ' = ' "$file")"
    check "with pg_stat_statements" has "$(sql 'show shared_preload_libraries')" pg_stat_statements
    echo "       $(sql "select string_agg(name || ' ' || current_setting(name), ', ' order by name) from pg_settings
        where name in ('shared_buffers', 'effective_cache_size', 'work_mem', 'max_connections', 'effective_io_concurrency')")"
}

# The site

app() { # answers with what its database has now
    cat <<PYTHON
#!/usr/bin/python3
import os, subprocess
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
shared = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.realpath(__file__)))), "shared")
def ask():
    lines = open(os.path.join(shared, ".env")).read().splitlines()
    address = next(line.split("=", 1)[1] for line in lines if line.startswith("DATABASE_URL="))
    said = subprocess.run(["/usr/bin/psql", "-XAtqw", address, "-c", "SELECT count(*) FROM orders"], capture_output=True, text=True)
    return (said.stdout or said.stderr).strip()
class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        body = ask().encode()
        self.send_response(200)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *_):
        pass
ThreadingHTTPServer(("127.0.0.1", $port), Site).serve_forever()
PYTHON
}
make_site() {
    local base=/home/$account/$account group web=''
    if [[ -e $state/web_server.json ]]; then web=",\"web_server\":$(tr -d '\n' <"$state/web_server.json")"; fi
    printf '{"id":1,"user":"%s","database":"%s","owner":"%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":false,"port":%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$account" "$db" "$owner" "$account" "$account" "$port" "$web" | "$agent" site apply || return
    printf '{"password":"%s"}' "$password" | "$agent" db create 1 || return
    group=$(id -gn "$account")
    runuser -u "$account" -- mkdir -p "$base/releases/one" "$base/shared"
    app | install -m 750 -o "$account" -g "$group" /dev/stdin "$base/releases/one/app"
    printf 'APP_ENV=production\nDATABASE_URL=postgres://%s:%s@127.0.0.1:5432/%s\n' "$db" "$password" "$db" |
        install -m 600 -o "$account" -g "$group" /dev/stdin "$base/shared/.env"
    runuser -u "$account" -- ln -sfn "$base/releases/one" "$base/current"
}
copies() { printf '{"database":%s}' "$site" | "$agent" db copies; }
remove_site() { # with the copies that are there. One that was never finished has none
    local agreed
    agreed=$(copies | value '{"copies": [{"name": c["name"], "job": c["job"]} for c in d["copies"] or []]}') || agreed='{"copies":[]}'
    "$agent" site remove 1 --drop-database <<<"$agreed"
}
as_site() { # psql as the panel runs it for a site, with the questions from the input
    runuser -u sokmo -- sudo -n -u "$account" /usr/bin/dash -c \
        "cd / && exec /usr/bin/timeout 15 /usr/bin/psql -XAtqw -v ON_ERROR_STOP=1 -h $socket -p 5432 -U $db -d $db"
}
as_app() { PGPASSWORD=$password psql -XAtqw -h 127.0.0.1 -U "$db" -d "$db" -v ON_ERROR_STOP=1 "$@"; }
as_person() { PGPASSWORD=$person_password psql -XAtqw -h 127.0.0.1 -U "$person" -d "$db" -v ON_ERROR_STOP=1 -c "$1"; }
page() { curl -s -m 10 "http://127.0.0.1:$port/"; }
shows() { [[ $(page) == "$1" ]]; }
question() { # <name>: the SQL that the panel sends, from its source
    awk -v start="pub const $1: &str = " '
        index($0, start) == 1 { on = 1; sub(/^[^"]*"/, "") }
        on && /^"#?;$/ { exit }
        on' "$root/crates/sokmo-engine/src/database.rs"
}
# A bit of everything that a dump has to carry.
fill() {
    as_app <<'SQL'
CREATE EXTENSION citext;
CREATE EXTENSION pgcrypto;
CREATE TYPE state AS ENUM ('open', 'paid');
CREATE TABLE customers (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, email citext UNIQUE NOT NULL, extra jsonb DEFAULT '{}');
CREATE TABLE orders (id bigserial PRIMARY KEY, customer_id bigint NOT NULL REFERENCES customers, state state NOT NULL DEFAULT 'open',
    cents int NOT NULL CHECK (cents >= 0), euro numeric GENERATED ALWAYS AS (cents / 100.0) STORED, made timestamptz NOT NULL DEFAULT now());
CREATE INDEX orders_open ON orders (made) WHERE state = 'open';
CREATE TABLE visits (day date NOT NULL, path text COLLATE "C") PARTITION BY RANGE (day);
CREATE TABLE visits_2026 PARTITION OF visits FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
CREATE VIEW paid AS SELECT * FROM orders WHERE state = 'paid';
CREATE MATERIALIZED VIEW per_customer AS SELECT customer_id, sum(cents) AS cents FROM orders GROUP BY 1;
CREATE FUNCTION touch() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.made := now(); RETURN NEW; END $$;
CREATE TRIGGER touch BEFORE UPDATE ON orders FOR EACH ROW EXECUTE FUNCTION touch();
CREATE TABLE jobs (id bigserial PRIMARY KEY, queue varchar(255) NOT NULL, payload text NOT NULL, attempts smallint NOT NULL,
    reserved_at int, available_at int NOT NULL, created_at int NOT NULL);
CREATE TABLE failed_jobs (id bigserial PRIMARY KEY, uuid varchar(255) UNIQUE NOT NULL, connection text NOT NULL, queue text NOT NULL,
    payload text NOT NULL, exception text NOT NULL, failed_at timestamp(0) NOT NULL DEFAULT now());
INSERT INTO customers (email, extra) SELECT 'Person' || g || '@example.com', jsonb_build_object('n', g, 'ü', 'é"\') FROM generate_series(1, 2000) g;
INSERT INTO orders (customer_id, state, cents) SELECT 1 + g % 2000, (ARRAY['open', 'paid'])[1 + g % 2]::state, g FROM generate_series(1, 50000) g;
INSERT INTO visits SELECT date '2026-01-01' + g % 365, '/' || encode(digest(g::text, 'sha256'), 'hex') FROM generate_series(1, 100000) g;
INSERT INTO jobs (queue, payload, attempts, available_at, created_at)
    SELECT 'mail', '{"displayName":"App\\Jobs\\SendMail"}', 0, 0, extract(epoch FROM now())::int - 60 FROM generate_series(1, 3);
INSERT INTO failed_jobs (uuid, connection, queue, payload, exception)
    VALUES ('0193f0e0-0000-7000-8000-000000000001', 'database', 'mail', '{"displayName":"App\\Jobs\\SendMail"}', 'Example');
REFRESH MATERIALIZED VIEW per_customer;
ANALYZE customers, orders, visits, jobs, failed_jobs;
SQL
}
content() { # <database>: everything in it, as text. Newer pg_dump writes a random word into its first line.
    runuser -u postgres -- pg_dump -p 5432 --no-owner --no-privileges --exclude-table-data=orders "$1" |
        grep -vE '^\\(un)?restrict ' | md5sum
}

# Jobs of the agent, with storage that behaves like S3

programs() {
    age-keygen -o "$store/key.txt" 2>/dev/null
    # The same program as in the test of restores: finds the key of one file with the team's key.
    sed -n "/file_key.py\" <<'PYTHON'/,/^PYTHON\$/p" "$root/scripts/test-agent-restore.sh" | sed '1d;$d' >"$store/file_key.py"
    cat >"$store/storage.py" <<'PYTHON'
import http.server, pathlib, sys
from urllib.parse import parse_qs, urlsplit

store = pathlib.Path(__file__).parent

class Storage(http.server.BaseHTTPRequestHandler):
    def do_PUT(self):
        number = int(parse_qs(urlsplit(self.path).query)["partNumber"][0])
        (store / f"part-{number:05}").write_bytes(self.rfile.read(int(self.headers["Content-Length"])))
        self.send_response(200)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        data = (store / "backup.age").read_bytes()
        start = int(self.headers.get("Range", "bytes=0-").removeprefix("bytes=").split("-")[0])
        self.send_response(206 if "Range" in self.headers else 200)
        self.send_header("Content-Length", str(len(data) - start))
        self.send_header("Content-Range", f"bytes {start}-{len(data) - 1}/{len(data)}")
        self.end_headers()
        self.wfile.write(data[start:])

    def log_message(self, *args):
        pass

http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Storage).serve_forever()
PYTHON
    python3 "$store/storage.py" "$storage_port" >/dev/null 2>&1 &
    storage_pid=$!
    wait_for 10 curl -s -o /dev/null "http://127.0.0.1:$storage_port/" || true
}
stop_storage() {
    [[ -z $storage_pid ]] || { kill "$storage_pid" && wait "$storage_pid"; } 2>/dev/null || true
    storage_pid=
}
new_id() {
    local time random
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    echo "${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
}
job() { # <work, without the database> <limits>: runs it to its end. Sets $id and $answer
    local end=$((SECONDS + 600))
    id=$(new_id)
    printf '{"id":"%s","work":{"database":%s,%s},"limits":{%s,"seconds":3600}}\n' "$id" "$site" "$1" "$2" |
        "$agent" job start >/dev/null || true
    while :; do
        answer=$("$agent" job status "$id")
        if [[ $(value 'd.get("state")' <<<"$answer") != running ]] || ((SECONDS > end)); then break; fi
        sleep 1
    done
    echo "       $(tr -d '\n' <<<"$answer")"
}
succeeded() { [[ $(value 'd.get("state")' <<<"$answer") == succeeded ]]; }
back_up() {
    local signatures
    signatures=$(for ((n = 1; n <= 64; n++)); do printf '"%064x",' "$n"; done)
    job "$(printf '"kind":"back_up","upload":{"recipient":"%s","url":"http://127.0.0.1:%s/bucket/key?uploadId=one","part_mib":5,"signatures":[%s]}' \
        "$(age-keygen -y "$store/key.txt")" "$storage_port" "${signatures%,}")" '"memory_mib":512,"file_mib":1'
    cat "$store"/part-* >"$store/backup.age" 2>/dev/null || true
}
restore() { # <name or null>
    local keep=null
    [[ $1 == null ]] || keep="\"$1\""
    job "$(printf '"kind":"restore_database","download":{"url":"http://127.0.0.1:%s/bucket/backup.age?signature=1","bytes":%s,"file_key":"%s"},"keep_as":%s' \
        "$storage_port" "$(stat -c %s "$store/backup.age")" \
        "$(python3 "$store/file_key.py" "$store/key.txt" "$store/backup.age")" "$keep")" '"memory_mib":768,"file_mib":32'
}
switch() { job "\"kind\":\"switch_database\",\"copy\":\"$1\",\"keep_as\":\"$2\"" '"memory_mib":256,"file_mib":1'; } # <copy> <keep as>
copy() { echo "${db}_$1_$(date -u +%Y%m%d_%H%M%S)"; }                                                             # <restored|before>

# The row

app_server() {
    local said before wanted conf copied old
    echo "== Setup of PostgreSQL $version, for apps with their database"
    check "the setup script" setup app_database
    [[ $(on_port) == "$version main" ]] || { echo "PostgreSQL $version is not there, so nothing else can be tried." >&2; exit 1; }
    echo "       $(sql 'select version()')"
    same "it listens to this server only" "$(sql 'show listen_addresses')" localhost
    before=$(pid)
    check "the setup script once more" setup app_database
    same "changes nothing" "$(pid)" "$before"
    if ! command -v caddy >/dev/null && [[ ! -e $state/web_server.json ]]; then
        check "a web server for the site" bash "$root/ops/provision/07-caddy.sh"
    fi
    check "the agent sets the server up" becomes app_database
    same "every step worked" "$("$agent" tuning status)" ''
    check "nothing waits for a restart" has "$(facts)" postgres_restart_pending=false
    tuned

    if [[ $length == whole ]]; then
        part "Sites and their logins" bash "$root/scripts/test-agent-database-socket.sh" all
    fi

    echo "== A site"
    local bad=$failures
    check "the agent makes it, with a database and a login" make_site
    ((failures == bad)) || { echo "Without a site, nothing else can be tried." >&2; exit 1; }
    check "the app fills its database" fill
    check "the site starts" "$agent" unit 1 start web
    check "and shows what is in its database" wait_for 20 shows 50000
    same "the app's login works, says the agent" \
        "$("$agent" site look 1 / "$(($(date +%s) - 60))" | value 'd["login"]')" ok
    check "a login for a person" "$agent" db login 1 add \
        <<<"{\"name\":\"$person\",\"access\":\"read\",\"password\":\"$person_password\"}"
    same "reads" "$(as_person 'select count(*) from orders')" 50000
    check "and changes nothing" fails as_person 'delete from orders'

    echo "== The numbers in the panel"
    said=$(question DATABASE | as_site || true)
    echo "       $said"
    # Five tables, the one that has its rows in a part, and the materialized view.
    same "the Database page: version and tables" "$(value '[d["version"], d["tables"], len(d["largest"])]' <<<"$said" || true)" "[$version, 7, 5]"
    said=$(question QUEUE | as_site || true)
    same "the Queue page: what waits, what failed and its name" \
        "$(value '[d["state"], d["queues"][0]["pending"], d["queues"][0]["failed"], d["failed"][0]["name"]]' <<<"$said" || true)" \
        '["ready", 3, 1, "App\\Jobs\\SendMail"]'
    said=$(as_site <<<'SELECT pg_catalog.pg_database_size(pg_catalog.current_database())' || true)
    check "the Storage page: $said bytes of the database" test "$said" -gt 10000000
    said=$(bash "$root/ops/provision/health/disk.sh" || true)
    check "and the disk" has "$said" root_free_bytes=
    said=$("$agent" site diagnose 1 | value 'd["postgres"]["max_connections"]' || true)
    same "the health page: the most connections" "$said" "$(sql 'show max_connections')"
    said=$("$agent" database answers | value '[p["answers"] for p in d["programs"] if p["kind"] == "postgresql"]' || true)
    same "PostgreSQL answers, says the agent" "$said" '[true]'

    echo "== Restart PostgreSQL"
    check "without a reason it is refused" fails "$agent" postgres restart
    wanted=$(sql 'show max_connections')
    conf=/etc/postgresql/$version/main/conf.d/50-sokmo.conf
    runuser -u postgres -- sed -i 's/^max_connections = .*/max_connections = 90/' "$conf"
    systemctl restart "postgresql@$version-main.service"
    same "a server with other settings" "$(sql 'show max_connections')" 90
    before=$(pid)
    check "gets those of Sokmo" "$agent" configure
    check "they wait for a restart" has "$(facts)" postgres_restart_pending=true
    same "which the agent leaves to a person, because there is a site" "$(pid)" "$before"
    check "the button" "$agent" postgres restart
    same "the settings are in force" "$(sql 'show max_connections')" "$wanted"
    check "PostgreSQL has started again" fails test "$(pid)" = "$before"
    check "nothing waits any more" has "$(facts)" postgres_restart_pending=false
    check "the site is back" wait_for 20 shows 50000

    echo "== A backup of the site, and its restore"
    programs
    back_up
    check "the backup" succeeded
    same "says which PostgreSQL" "$(value 'd.get("postgres")' <<<"$answer")" "$version"
    before=$(content "$db")
    as_app -c 'insert into orders (customer_id, cents) values (1, 1)'
    check "the site goes on" wait_for 20 shows 50001
    copied=$(copy restored)
    restore "$copied"
    check "the restore into a copy" succeeded
    same "the copy has the same tables, views, functions and rows" "$(content "$copied")" "$before"
    same "and the orders from the time of the backup" "$(sql 'select count(*) from orders' "$copied")" 50000
    check "the site did not notice" shows 50001
    same "the panel hears of the copy and its size" \
        "$(copies | value '[[c["name"], (c["bytes"] or 0) > 10000000] for c in d["copies"]]')" "[[\"$copied\", true]]"
    old=$(copy before)
    switch "$copied" "$old"
    check "the switch" succeeded
    check "the site shows the backup" wait_for 20 shows 50000
    same "and the person's login still reads" "$(as_person 'select count(*) from orders')" 50000
    copied=$(copy restored)
    switch "$old" "$copied"
    check "the way back" succeeded
    check "the site shows its own orders again" wait_for 20 shows 50001
    restore null
    check "the weekly restore test" succeeded
    # Without the materialized view, whose rows are counted from the others.
    same "it looked at every table and row" "$(value '[d["restored"]["tables"], d["restored"]["rows"]]' <<<"$answer" || true)" "[6, 152004]"
    same "and leaves one copy, the one a person keeps" "$(copies | value 'len(d["copies"])')" 1

    echo "== The site goes away"
    check "with its database, its copy and its login" remove_site
    same "nothing of it is left" \
        "$(sql "select count(*) from (select datname from pg_database union all select rolname from pg_roles) x(name) where name like 'pgrow%'")" 0
}
from_app() { # <login> <database> <sql>
    local secret=$person_password
    [[ $1 != "$db" ]] || secret=$password
    PGPASSWORD=$secret PGCONNECT_TIMEOUT=5 ip netns exec sokmo-pgrow psql -XAtqw -h "$address" -U "$1" -d "$2" -v ON_ERROR_STOP=1 -c "$3"
}
check_copy() { # <database> <orders>
    check "the app cannot open $1" fails from_app "$db" "$1" 'select 1'
    if ((version < 16)); then
        check "on PostgreSQL 15 the copy stays out of reach" fails from_app "$person" "$1" 'select 1'
    else
        same "a person reads $1" "$(from_app "$person" "$1" 'select count(*) from orders')" "$2"
        check "even a writer cannot change it" fails from_app "$person" "$1" 'delete from orders where false'
    fi
}
database_server() {
    local address=10.199.9.1 source=10.199.9.2 said copied old
    # The app needs a different source address to exercise the managed rules.
    ip netns add sokmo-pgrow
    touch "$store/app-network"
    ip link add pgrow-db type veth peer name pgrow-app netns sokmo-pgrow
    ip address add "$address/30" dev pgrow-db
    ip link set pgrow-db up
    ip -n sokmo-pgrow address add "$source/30" dev pgrow-app
    ip -n sokmo-pgrow link set pgrow-app up
    echo "== Setup of PostgreSQL $version, for databases only"
    check "the setup script" setup database "$address"
    same "it listens to the private network too" "$(sql 'show listen_addresses')" "localhost,$address"
    check "the agent sets the server up" becomes database
    same "every step worked" "$("$agent" tuning status)" ''
    check "nothing waits for a restart" has "$(facts)" postgres_restart_pending=false
    tuned

    echo "== The database of a site on another server"
    remote() { printf '{"operation":"%s"%s}' "$1" "${2:-}" | "$agent" db remote; }
    check "it is let in" remote grant ",\"site\":$site,\"password\":\"$password\",\"source\":\"$source\",\"address\":\"$address\",\"public\":false"
    as_app -c 'create table orders as select generate_series(1, 1000) as id' -c 'analyze orders'
    said=$(remote status ",\"site\":$site,\"queue\":false" || true)
    same "the Database page" "$(value '[d["version"], d["tables"]]' <<<"$said" || true)" "[$version, 1]"
    said=$(remote status ",\"site\":$site,\"queue\":true" || true)
    same "the Queue page of an app without queues" "$(value 'd["state"]' <<<"$said" || true)" missing
    check "the Storage page" has "$(remote sizes || true)" "$db|"
    check "a login for a person" remote add_login ",\"site\":$site,\"login\":{\"name\":\"$person\",\"access\":\"write\",\"password\":\"$person_password\"}"
    same "the writer reads live orders" "$(from_app "$person" "$db" 'select count(*) from orders')" 1000
    check "the setup script once more accepts the site's rules" setup database "$address"
    copied=$(copy restored)
    restore "$copied"
    check "the backup opens on the database server" succeeded
    stop_storage
    check_copy "$copied" 50000
    old=$(copy before)
    switch "$copied" "$old"
    check "the switch on the database server" succeeded
    same "the app reads the restored orders" "$(from_app "$db" "$db" 'select count(*) from orders')" 50000
    check_copy "$old" 1000
    copied=$(copy restored)
    switch "$old" "$copied"
    check "the way back on the database server" succeeded
    check_copy "$copied" 50000
    job "\"kind\":\"remove_copy\",\"copy\":\"$copied\",\"job\":\"$id\"" '"memory_mib":256,"file_mib":1'
    check "the copy goes away" succeeded
    check "the person can no longer open it" fails from_app "$person" "$copied" 'select 1'
    same "live access still works" "$(from_app "$person" "$db" 'select count(*) from orders')" 1000
    check "it goes away" remote revoke ",\"site\":$site,\"drop_database\":true,\"copies\":[]"
    same "the site's rules are gone" "$(sql "select count(*) from pg_hba_file_rules where '$person' = any(user_name)")" 0
    same "nothing of it is left" \
        "$(sql "select count(*) from (select datname from pg_database union all select rolname from pg_roles) x(name) where name like 'pgrow%'")" 0

    if [[ $length == whole ]]; then
        part "The private address" bash "$root/scripts/test-agent-postgresql-address.sh"
        part "Backups" bash "$root/scripts/test-agent-jobs.sh" backup
        part "Restores, switches and the weekly test" bash "$root/scripts/test-agent-restore.sh" all
    fi
}

row() {
    local needed started=$SECONDS
    command -v age >/dev/null || { echo "Install age first: apt-get install age" >&2; exit 1; }
    python3 -c 'import cryptography' 2>/dev/null || { echo "Install it first: apt-get install python3-cryptography" >&2; exit 1; }
    for needed in ops/provision/05-postgresql.sh crates/sokmo-engine/src/database.rs scripts/test-agent-restore.sh; do
        [[ -e $root/$needed ]] || { echo "Missing $root/$needed. Copy the folders that the top of this file names." >&2; exit 1; }
    done
    [[ ! -e $store ]] || { echo "An earlier run was cut off. Run clean first." >&2; exit 1; }
    getent group sokmo-sites >/dev/null || { echo "Sokmo did not set this server up: step 8 makes the group sokmo-sites." >&2; exit 1; }
    if compgen -G "$state/sites/*" >/dev/null || [[ $(cat "$state/databases.json" 2>/dev/null || echo '[]') != '[]' ]]; then
        echo "This server has sites or their databases. Use one you can throw away." >&2
        exit 1
    fi
    mkdir -m 700 "$store"
    trap put_back EXIT
    put_aside
    app_server
    database_server
    echo "== At the end"
    echo "       What PostgreSQL warned about: $(grep -hoE 'WARNING: .*' "/var/log/postgresql/postgresql-$version-main.log" | sort | uniq -c | sort -rn | head -5 | paste -sd ';' || true)"
    put_back
    # shellcheck source=/dev/null
    . /etc/os-release
    echo
    echo "PostgreSQL $version on Ubuntu $VERSION_ID: $passed checks passed, $failures failed, $(((SECONDS - started) / 60)) minutes."
    ((failures == 0))
}

case ${1:-} in
15 | 16 | 17 | 18 | 19)
    version=$1
    length=${2:-whole}
    [[ $length == whole || $length == short ]] || { echo "Say short, or nothing." >&2; exit 2; }
    row
    ;;
clean)
    put_back
    exit $((failures > 0))
    ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 2
    ;;
esac
