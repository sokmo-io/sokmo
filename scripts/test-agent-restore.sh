#!/usr/bin/env bash
# Proves on a real server that a restore only adds a database beside the site's, that a switch and
# the way back work under load, and that whatever goes wrong leaves nothing behind. It kills
# processes, restarts PostgreSQL and fills the disk for a moment, so run it only on a server you
# can throw away. Needs root, PostgreSQL 15 or later on port 5432, the sokmo-agent to test at
# /usr/sbin/sokmo-agent, and: apt-get install age python3-cryptography. The last part needs a
# server for databases only, with its firewall on.
#
#   test-agent-restore.sh all              every check except a reboot, about 10 minutes
#   test-agent-restore.sh test             only the weekly restore test, about 5 minutes
#   test-agent-restore.sh site             only what happens when a site with a copy is deleted
#   test-agent-restore.sh missing          only what happens after somebody deleted the site's database by hand
#   test-agent-restore.sh before-reboot    start a restore that is still running when you reboot;
#                                          "before-reboot test" starts a weekly test instead
#   test-agent-restore.sh after-reboot     check what became of it
#   test-agent-restore.sh clean            drop the test databases, the role and the files
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
jobs=/var/lib/sokmo/jobs
db=sokmo_restoretest
owner=planted-owner-7f3a
password=planted-password-20b8
store=/root/sokmo-restore-storage
saved=$store/before-reboot
# Every job this test sent, so `clean` knows its databases and roles, also after a reboot.
sent=$store/jobs
storage_port=9178
failures=0
server_pid=
app_pid=

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
# The agent reads its input to the end, and an SSH session may leave it open.
exec </dev/null
if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
    echo "This server has sites. Use one you can throw away." >&2
    exit 1
fi
# A database server has no sites, but the databases of sites elsewhere. A site can have the name of the
# test database, so the owner counts too. A file that cannot be read is not safe either.
grants=/var/lib/sokmo/databases.json
only_ours() { # <file>
    python3 -c 'import json, sys
sites = [grant["site"] for grant in json.load(open(sys.argv[1]))]
sys.exit(any([site["name"], site["owner"]] != sys.argv[2:] for site in sites))' "$1" "$db" "$owner"
}
if [[ -e $grants ]] && ! only_ours "$grants"; then
    echo "This server keeps databases for sites. Use one you can throw away." >&2
    exit 1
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

sql() { runuser -u postgres -- psql -XAtqw -p 5432 -v ON_ERROR_STOP=1 -d "${2:-$db}" -c "$1"; }
new_id() {
    local time random
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    echo "${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
}
status() { "$agent" job status "$1" | tr -d '\n' && echo; }
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
is() { [[ $1 == "$2" ]]; }
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
fails() { ! "$@"; }
unit() { echo "sokmo-job-$1.service"; }
kill_job() { # <id>: a job that has ended has the PID 0, and killing that would end this script
    local pid
    pid=$(systemctl show -p MainPID --value "$(unit "$1")")
    ((pid == 0)) || kill -9 "$pid" 2>/dev/null || true
}
crash() { # systemd starts PostgreSQL again, seconds later
    local pid unit
    unit=postgresql@$(pg_lsclusters --no-header | awk '$3 == 5432 { print $1 "-" $2 }').service
    pid=$(systemctl show -p MainPID --value "$unit")
    ((pid > 1)) && kill -9 "$pid"
    sleep 1
    local end=$((SECONDS + 60))
    until sql 'select 1' postgres >/dev/null 2>&1 || ((SECONDS > end)); do sleep 0.2; done
}
exists() { [[ $(sql "select count(*) from pg_database where datname = '$1'" postgres) == 1 ]]; }
no_program() { ! pgrep -x pg_restore && ! pgrep -x curl; }
empty() { [[ -z $(ls -A "$1") ]]; }
copy() { echo "${db}_$1_$(date -u +%Y%m%d_%H%M%S)"; } # <restored|before>
fingerprint() { sql "select count(*) || ' ' || md5(string_agg(text, '' order by id)) from rows" "$1"; }
working() { # what the jobs of this test call their temporary databases and roles, as an array for PostgreSQL
    local names=
    [[ ! -s $sent ]] || names=$(sed -nE 's/^([0-9a-f]{32})$/sokmo_restore_\1/p' "$sent" | paste -sd, -)
    echo "'{$names}'::name[]"
}
databases() { # the test database, its copies and what a restore works in
    sql "select datname from pg_database where datname = '$db' or datname ~ '^${db}_(restored|before)_[0-9]{8}_[0-9]{6}\$'
        or datname = any($(working)) order by 1" postgres
}
# A role and databases with the names of this test that it did not make. `setup` marks the role.
strangers() {
    sql "select rolname from pg_roles where rolname = '$db'
            and shobj_description(oid, 'pg_authid') is distinct from 'sokmo:$owner'
        union all select d.datname from pg_database d join pg_roles r on r.oid = d.datdba
            where d.datname ~ '^$db(_|\$)' and r.rolname <> '$db'" postgres
}
temporary() { sql "select count(*) from (select datname from pg_database union all select rolname from pg_roles) x(name) where name = any($(working))" postgres; }

ended() { # <id> <seconds>: waits, then prints the last answer
    local answer='' end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        answer=$(status "$1")
        [[ $(field state <<<"$answer") == running ]] || break
        sleep 1
    done
    echo "$answer"
}
reaches() { # <id> <seconds> <step>
    local end=$((SECONDS + $2))
    until [[ $(status "$1" | field step) == "$3" ]] || ((SECONDS > end)); do sleep 0.5; done
}

setup() {
    command -v age >/dev/null || { echo "Install age first: apt-get install age" >&2; exit 1; }
    python3 -c 'import cryptography' 2>/dev/null || {
        echo "Install it first: apt-get install python3-cryptography" >&2
        exit 1
    }
    clean
    mkdir -m 700 "$store"
    programs
    age-keygen -o "$store/key.txt" 2>/dev/null
    # Both or none, because `clean` drops only a role with the mark.
    sql "create role $db login password '$password'; comment on role $db is 'sokmo:$owner'" postgres
    sql "create database $db owner $db" postgres
    sql "set role $db; create table rows as select g as id, md5(g::text) || 'planted-row-51c9' as text from generate_series(1, 1500000) g;
        alter table rows add primary key (id); create table other (id int references rows)"
    backup good
}
clean() {
    stop_storage
    [[ -z $app_pid ]] || kill "$app_pid" 2>/dev/null || true
    app_pid=
    local found
    found=$(strangers)
    if [[ -n $found ]]; then
        echo "This test did not make $found. Use a server you can throw away." >&2
        exit 1
    fi
    rm -f /var/lib/postgresql/sokmo-restore-fill
    local name
    for name in $(databases); do sql "drop database \"$name\" with (force)" postgres; done
    for name in $(sql "select rolname from pg_roles where rolname = any($(working))" postgres); do
        sql "drop role \"$name\"" postgres
    done
    if [[ -n $(sql "select to_regclass('sokmo.missing_switches')" postgres) ]]; then
        sql "delete from sokmo.missing_switches where owner = '$owner'" postgres
    fi
    sql "drop role if exists $db" postgres
    rm -f "$(extensions)"/sokmo_gone*
    rm -rf "$store"
}
extensions() { # the folder of the PostgreSQL that answers. The packages of another version can be there too
    echo "/usr/share/postgresql/$(sql "select current_setting('server_version_num')::int / 10000" postgres)/extension"
}

backup() { # <name>: what a backup job makes of the database now
    runuser -u postgres -- pg_dump -p 5432 -Fc "$db" | age -r "$(age-keygen -y "$store/key.txt")" >"$store/$1.age"
}
programs() {
    # Finds the key of one file with the team's key, as the panel does.
    cat >"$store/file_key.py" <<'PYTHON'
import base64, sys
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

def decode(text):
    return base64.b64decode(text + "=" * (-len(text) % 4))

secret = next(line for line in open(sys.argv[1]) if line.startswith("AGE-SECRET-KEY-1")).strip()
letters = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
number = 0
digits = secret.lower().rsplit("1", 1)[1][:-6]
for letter in digits:
    number = number << 5 | letters.index(letter)
private = X25519PrivateKey.from_private_bytes((number >> (len(digits) * 5 - 256)).to_bytes(32, "big"))
public = private.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
with open(sys.argv[2], "rb") as file:
    assert file.readline() == b"age-encryption.org/v1\n"
    share = decode(file.readline().decode().split()[2])
    body = decode(file.readline().decode().strip())
shared = private.exchange(X25519PublicKey.from_public_bytes(share))
wrap = HKDF(hashes.SHA256(), 32, share + public, b"age-encryption.org/v1/X25519").derive(shared)
print(ChaCha20Poly1305(wrap).decrypt(bytes(12), body, None).hex())
PYTHON
    # Sends a file like S3 does, also from the middle. The file `mode` says how it behaves.
    cat >"$store/server.py" <<'PYTHON'
import http.server, pathlib, sys, time
from urllib.parse import urlsplit

store = pathlib.Path(__file__).parent
asked = {}

class Storage(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        mode = (store / "mode").read_text().strip()
        name = pathlib.PurePath(urlsplit(self.path).path).name
        asked[name] = asked.get(name, 0) + 1
        if mode == "refuses" or (mode == "busy" and asked[name] < 3):
            self.send_response(403 if mode == "refuses" else 503)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        data = (store / name).read_bytes()
        start = int(self.headers.get("Range", "bytes=0-").removeprefix("bytes=").split("-")[0])
        self.send_response(206 if "Range" in self.headers else 200)
        self.send_header("Content-Length", str(len(data) - start))
        self.send_header("Content-Range", f"bytes {start}-{len(data) - 1}/{len(data)}")
        self.end_headers()
        # "cuts" loses the connection a few times. "slow" takes minutes.
        end = min(len(data), start + len(data) // 3) if mode == "cuts" and asked[name] < 4 else len(data)
        size = 100_000 if mode == "slow" else 1_000_000
        for at in range(start, end, size):
            self.wfile.write(data[at : min(at + size, end)])
            if mode == "slow":
                time.sleep(0.5)
        self.close_connection = True

    def log_message(self, *args):
        pass

http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Storage).serve_forever()
PYTHON
}
stop_storage() {
    [[ -z $server_pid ]] || { kill "$server_pid" && wait "$server_pid"; } 2>/dev/null || true
    server_pid=
}
serve() { # <mode>
    stop_storage
    echo "$1" >"$store/mode"
    python3 "$store/server.py" "$storage_port" >/dev/null 2>&1 &
    server_pid=$!
    local end=$((SECONDS + 10))
    until (exec 3<>"/dev/tcp/127.0.0.1/$storage_port") 2>/dev/null || ((SECONDS > end)); do sleep 0.2; done
}

send() { # <id> <work> <limits>
    echo "${1//-/}" >>"$sent"
    sync "$sent"
    printf '{"id":"%s","work":{"database":{"name":"%s","owner":"%s"},%s},"limits":%s}\n' "$1" "$db" "$owner" "$2" "$3" |
        "$agent" job start
}
restore() { # <file> <name or null> [key] [bytes]: sets $id
    id=$(new_id)
    local keep=null
    [[ $2 == null ]] || keep="\"$2\""
    send "$id" "$(printf '"kind":"restore_database","download":{"url":"http://127.0.0.1:%s/planted-bucket/%s?planted-signature=1","bytes":%s,"file_key":"%s"},"keep_as":%s' \
        "$storage_port" "$1.age" "${4:-$(stat -c %s "$store/$1.age")}" \
        "${3:-$(python3 "$store/file_key.py" "$store/key.txt" "$store/$1.age")}" "$keep")" \
        '{"seconds":43200,"memory_mib":768,"file_mib":32}' >/dev/null
}
switch() { # <copy> <keep as>
    id=$(new_id)
    send "$id" "\"kind\":\"switch_database\",\"copy\":\"$1\",\"keep_as\":\"$2\"" \
        '{"seconds":600,"memory_mib":256,"file_mib":1}' >/dev/null
}
remove() { # <copy>
    id=$(new_id)
    send "$id" "\"kind\":\"remove_copy\",\"copy\":\"$1\"" '{"seconds":600,"memory_mib":256,"file_mib":1}' >/dev/null
}
refused() { # <what> <problem> <seconds>: the restore in $id ended with this, and left nothing
    local answer
    answer=$(ended "$id" "$3")
    check "$1: it says $2" is "$(field problem <<<"$answer")" "$2"
    nothing_left "$1"
}
nothing_left() { # <what>: $before has the databases from before
    check "$1: no database is left" is "$(databases)" "$before"
    check "$1: no temporary login or database" is "$(temporary)" 0
    check "$1: no program is left" no_program
}
app() { # asks the site's database again and again, as an app that connects anew does
    while :; do
        if PGPASSWORD=$password PGCONNECT_TIMEOUT=2 psql -XAtqw -h 127.0.0.1 -U "$db" -d "$db" \
            -c 'select count(*) from rows' >/dev/null 2>&1; then
            echo ok
        else
            echo error
        fi
        sleep 0.1
    done >"$store/app.log"
}

revoke_with() { # <site> <the copies, as the end of the request>
    printf '{"operation":"revoke","site":%s,"drop_database":true%s}' "$1" "$2" | "$agent" db remote
}
site_goes_away() { # needs the storage that works
    echo "== The site goes away"
    # Only a server for databases alone takes these commands without a whole site.
    if ! grep -qsx '"database"' /var/lib/sokmo/role.json; then
        echo "[skip] Not a database-only server: delete a site that has a copy from the panel, and look at \\l."
        return
    fi
    local name address site answer
    address=$(sql 'show listen_addresses' postgres | tr -d ' ' | tr , '\n' | grep -E '^(10|192\.168|172)\.' | head -1)
    [[ -n $address ]] || { echo "[skip] PostgreSQL listens on no private address."; return; }
    site=$(printf '{"name":"%s","owner":"%s"}' "$db" "$owner")
    # The agent only takes a role that it made itself, so it makes this one.
    sql "drop database $db with (force)" postgres
    sql "drop role $db" postgres
    check "the site is let in" "$agent" db remote <<<"$(printf '{"operation":"grant","site":%s,"password":"%s","source":"%s","address":"%s","public":false}' \
        "$site" "$(printf 'a%.0s' {1..32})" "${address%.*}.$((${address##*.} % 250 + 1))" "$address")"
    name=$(copy restored)
    restore good "$name"
    ended "$id" 300 >/dev/null
    check "it has a copy" exists "$name"
    # Nobody agreed to delete the copy, or somebody agreed to another one that had its name.
    check "a removal without a list of the copies is refused" fails revoke_with "$site" ''
    check "and one that says there is none" fails revoke_with "$site" ',"copies":[]'
    check "and one that names another job" fails revoke_with "$site" ",\"copies\":[{\"name\":\"$name\",\"job\":\"$(new_id)\"}]"
    check "nothing changed: the copy is there" exists "$name"
    check "and so is the database" exists "$db"
    answer=$(revoke_with "$site" ",\"copies\":[{\"name\":\"$name\",\"job\":\"$id\"}]" || true)
    check "its removal works, and says what went" has "$answer" "$name"
    check "the copy went with it" is "$(databases)" ""
}

missing() { # needs the storage that works
    echo "== Somebody deleted the site's database by hand"
    local live copy old allow=',"allow_missing":true' file_key bytes
    # The parts before this one changed the database after its first backup.
    backup deleted
    live=$(fingerprint "$db")
    sql "drop database $db with (force)" postgres
    before=
    restore deleted "$(copy restored)"
    refused "a usual restore" database_missing 60

    copy=$(copy restored) old=$(copy before)
    bytes=$(stat -c %s "$store/deleted.age")
    file_key=$(python3 "$store/file_key.py" "$store/key.txt" "$store/deleted.age")
    id=$(new_id)
    send "$id" "$(printf '"kind":"restore_database","download":{"url":"http://127.0.0.1:%s/planted-bucket/deleted.age?planted-signature=1","bytes":%s,"file_key":"%s"},"keep_as":"%s"%s' \
        "$storage_port" "$bytes" "$file_key" "$copy" "$allow")" '{"seconds":43200,"memory_mib":768,"file_mib":32}' >/dev/null
    check "one that allows it works" is "$(ended "$id" 300 | field state)" succeeded
    check "only the copy is there" is "$(databases)" "$copy"
    check "with every row" is "$(fingerprint "$copy")" "$live"

    sql "create database $db owner $db" postgres
    promote "$copy" "$old"
    check "a database that came back meanwhile is never replaced" is "$(ended "$id" 60 | field problem)" database_appeared
    check "and the copy stays" exists "$copy"
    sql "drop database $db with (force)" postgres

    check "a usual switch is refused" fails switch "$copy" "$old"
    check "the copy stays then too" is "$(databases)" "$copy"
    promote "$copy" "$old"
    check "the copy becomes the site's database" is "$(ended "$id" 60 | field state)" succeeded
    check "and nothing else is left" is "$(databases)" "$db"
    check "with every row again" is "$(fingerprint "$db")" "$live"
    check "the app gets in with its own login" is \
        "$(PGPASSWORD=$password psql -XAtqw -h 127.0.0.1 -U "$db" -d "$db" -c 'select count(*) from rows')" "${live%% *}"
    check "nobody else may connect" is \
        "$(sql "select count(*) from pg_database, aclexplode(datacl) a where datname = '$db' and a.grantee = 0" postgres)" 0
    before=$db
    restore deleted null
    check "a usual restore works again" is "$(ended "$id" 300 | field state)" succeeded
}
promote() { # <copy> <keep as>: as a switch, for a site whose database is gone
    id=$(new_id)
    send "$id" "\"kind\":\"switch_database\",\"copy\":\"$1\",\"keep_as\":\"$2\",\"allow_missing\":true" \
        '{"seconds":600,"memory_mib":256,"file_mib":1}' >/dev/null
}

tells() { # <what> <problem> <step>: how the test in $id ended. The panel judges the backup by these two words
    local answer
    answer=$(ended "$id" 300)
    echo "       $answer"
    check "$1: it says $2" is "$(field problem <<<"$answer")" "$2"
    check "$1: while $3" is "$(field step <<<"$answer")" "$3"
    nothing_left "$1"
}
weekly_test() { # needs the storage that works. It sets $before and $id
    local answer live kept victim first
    echo "== The weekly test"
    kept=$(copy restored)
    restore good "$kept"
    ended "$id" 300 >/dev/null
    before=$(databases)
    live=$(fingerprint "$db")
    restore good null
    answer=$(ended "$id" 300)
    echo "       $answer"
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "it counted the tables and rows" has "$answer" '"tables":2,"rows":1500000'
    nothing_left "a test that passed"
    check "the copy that a person keeps is still there" exists "$kept"
    remove "$kept"
    ended "$id" 60 >/dev/null
    before=$(databases)

    head -c $(($(stat -c %s "$store/good.age") / 2)) "$store/good.age" >"$store/half.age"
    restore half null
    refused "a test of half a file" backup_damaged 300
    restore good null "$(printf '0a%.0s' {1..16})"
    refused "a test with another key" backup_key 60
    fallocate -l $(($(df -B1 --output=avail /var/lib/postgresql | tail -1) - 300000000)) /var/lib/postgresql/sokmo-restore-fill
    restore good null
    refused "a test on a full disk" disk_space 60
    rm -f /var/lib/postgresql/sokmo-restore-fill

    # The server keeps a record that says why, so the panel can tell it from a damaged backup.
    systemctl stop postgresql
    restore good null || true
    systemctl start postgresql
    until sql 'select 1' postgres >/dev/null 2>&1; do sleep 1; done
    refused "a test without PostgreSQL" database_unavailable 60

    serve slow
    restore good null
    reaches "$id" 60 restoring_data
    first=$id
    check "a test can be stopped" is "$("$agent" job stop "$first" | field state)" stopped
    nothing_left "a stopped test"
    # A deploy or a person's restore stops a test and goes on at once.
    serve works
    restore good null
    check "the next job starts right after a stop" is "$(ended "$id" 300 | field state)" succeeded
    serve slow
    for victim in job pg_restore postgres crash; do
        restore good null
        reaches "$id" 60 restoring_data
        sleep 2
        case $victim in
        job) kill_job "$id" ;;
        pg_restore) pkill -9 -x pg_restore ;;
        postgres) systemctl restart postgresql ;;
        crash) crash ;;
        esac
        case $victim in
        job) tells "a killed test" interrupted restoring_data ;;
        # Nothing can be removed while PostgreSQL is away, so the job ends without an answer of its own.
        crash) tells "a test without its $victim" interrupted restoring_data ;;
        # The same when PostgreSQL needs longer to start than the job waits.
        postgres)
            case $(ended "$id" 300 | field problem) in
            interrupted) tells "a test over a restart of PostgreSQL" interrupted restoring_data ;;
            *) tells "a test over a restart of PostgreSQL" restore_failed restoring_data ;;
            esac
            ;;
        # Looks like a backup that PostgreSQL refuses, so the panel tests such a one twice.
        *) tells "a test without its $victim" restore_failed restoring_data ;;
        esac
    done
    check "the site's database is as it was" is "$(fingerprint "$db")" "$live"
}

all() {
    local id before answer live name old
    trap 'clean' EXIT
    setup
    live=$(fingerprint "$db")

    echo "== A whole restore"
    # What the app writes after the backup must stay where it is.
    sql "insert into rows values (0, 'after the backup')"
    before=$(databases)
    serve works
    name=$(copy restored)
    restore good "$name"
    answer=$(ended "$id" 300)
    echo "       $answer"
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "every row is there" is "$(fingerprint "$name")" "$live"
    check "it counted them" has "$answer" '"tables":2,"rows":1500000'
    check "the site's database has the new row" is "$(sql 'select count(*) from rows')" 1500001
    check "the site's role owns every table" is "$(sql "select count(*) from pg_tables where schemaname = 'public' and tableowner <> '$db'" "$name")" 0
    check "others may not connect" is "$(sql "select has_database_privilege('public', '$name', 'connect')" postgres)" f
    check "the temporary login is gone" is "$(temporary)" 0

    echo "== The switch, with an app that keeps asking"
    app &
    app_pid=$!
    sleep 2
    old=$(copy before)
    switch "$name" "$old"
    answer=$(ended "$id" 60)
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "the site has the backup's rows" is "$(sql 'select count(*) from rows')" 1500000
    check "the old database has the new row" is "$(sql 'select count(*) from rows' "$old")" 1500001
    check "the restored name is free" fails exists "$name"
    sleep 3
    check "the app is back" is "$(tail -1 "$store/app.log")" ok
    echo "       The app met $(grep -c error "$store/app.log" || true) errors."
    name=$(copy restored)
    switch "$old" "$name"
    check "the way back succeeded" is "$(ended "$id" 60 | field state)" succeeded
    check "the new row is back" is "$(sql 'select count(*) from rows')" 1500001
    sleep 3
    check "the app is back again" is "$(tail -1 "$store/app.log")" ok
    kill "$app_pid"
    app_pid=
    remove "$name"
    check "the copy can be removed" is "$(ended "$id" 60 | field state)" succeeded
    check "only the site's database is left" is "$(databases)" "$before"
    remove "$(copy before)"
    check "a copy that is not there is no surprise" has "succeeded failed" "$(ended "$id" 60 | field state)"
    sql "create database ${db}_restored_20200101_000000 owner $db" postgres
    remove "${db}_restored_20200101_000000"
    ended "$id" 60 >/dev/null
    check "a database that Sokmo did not make stays" exists "${db}_restored_20200101_000000"
    sql "drop database ${db}_restored_20200101_000000" postgres

    weekly_test
    serve works

    echo "== Files that are not good"
    head -c $(($(stat -c %s "$store/good.age") / 2)) "$store/good.age" >"$store/cut.age"
    restore cut "$(copy restored)"
    refused "cut off" backup_damaged 300
    restore good "$(copy restored)" "$(printf '0a%.0s' {1..16})"
    refused "another key" backup_key 60
    cp "$store/good.age" "$store/changed.age"
    # The opposite of what is there: a fixed letter would be the same byte once in 256 backups.
    local at byte
    at=$(($(stat -c %s "$store/good.age") - 100000))
    byte=$(od -An -tu1 -j "$at" -N 1 "$store/good.age")
    printf '%b' "\\0$(printf '%o' $((byte ^ 255)))" | dd of="$store/changed.age" bs=1 seek="$at" conv=notrunc status=none
    check "one byte is another one now" fails cmp -s "$store/good.age" "$store/changed.age"
    restore changed "$(copy restored)"
    refused "one byte changed near the end" backup_damaged 300

    echo "== Storage"
    serve refuses
    restore good "$(copy restored)"
    refused "a refused link" download_refused 60
    local mode
    for mode in busy cuts; do
        serve "$mode"
        restore good null
        check "storage that $mode at first is read after all" is "$(ended "$id" 300 | field state)" succeeded
    done
    serve works

    echo "== Extensions"
    local folder
    folder=$(extensions)
    printf "default_version = '1.0'\nrelocatable = true\n" >"$folder/sokmo_gone.control"
    echo "create function sokmo_gone() returns int language sql as 'select 1';" >"$folder/sokmo_gone--1.0.sql"
    sql "create extension sokmo_gone"
    backup gone
    sql "drop extension sokmo_gone"
    rm -f "$folder"/sokmo_gone*
    restore gone "$(copy restored)"
    answer=$(ended "$id" 60)
    check "a missing one is named" has "$answer" '"missing":["sokmo_gone"]'
    refused "a missing one" missing_database_extensions 5
    sql "create extension pageinspect"
    backup special
    restore special null
    check "one that only a superuser may add works when the site has it" is "$(ended "$id" 300 | field state)" succeeded
    sql "drop extension pageinspect"
    restore special "$(copy restored)"
    refused "one that the site does not have" extensions_not_allowed 60

    echo "== Too little disk"
    fallocate -l $(($(df -B1 --output=avail /var/lib/postgresql | tail -1) - 300000000)) /var/lib/postgresql/sokmo-restore-fill
    restore good "$(copy restored)"
    answer=$(ended "$id" 60)
    rm -f /var/lib/postgresql/sokmo-restore-fill
    echo "       $answer"
    check "it says how much it needs" has "$answer" '"space":{"needed":'
    refused "a full disk" disk_space 5

    echo "== While it runs"
    serve slow
    restore good "$(copy restored)"
    reaches "$id" 60 restoring_data
    # The brackets keep grep from finding itself.
    check "the link and the names are in no argument" is "$(grep -lsa '[p]lanted' /proc/[0-9]*/cmdline || true)" ""
    check "nor in the unit" lacks "$(systemctl show "$(unit "$id")")" planted
    check "deploys are not blocked" flock -n /run/sokmo-agent.lock true
    answer=$("$agent" job stop "$id")
    check "it can be stopped" is "$(field state <<<"$answer")" stopped
    nothing_left "stopped"

    echo "== Killed"
    local victim
    for victim in job pg_restore postgres crash; do
        restore good "$(copy restored)"
        reaches "$id" 60 restoring_data
        sleep 2
        case $victim in
        job) kill_job "$id" ;;
        pg_restore) pkill -9 -x pg_restore ;;
        postgres) systemctl restart postgresql ;;
        crash) crash ;;
        esac
        answer=$(ended "$id" 90)
        check "$victim: it failed" is "$(field state <<<"$answer")" failed
        nothing_left "$victim"
    done
    serve works

    echo "== A switch that is killed, at 15 moments"
    local moment pid bad=0 busy=0 cut=0
    for moment in $(seq 1 15); do
        name=$(copy restored)
        restore good "$name"
        ended "$id" 300 >/dev/null
        old=$(copy before)
        switch "$name" "$old"
        sleep "$(printf '0.%03d' $((moment * 30)))"
        pid=$(systemctl show -p MainPID --value "$(unit "$id")")
        # Killed while it talked to PostgreSQL: not after its end, and not before it began.
        if ((pid)) && pgrep -P "$pid" >/dev/null && kill -9 "$pid" 2>/dev/null; then cut=$((cut + 1)); else kill_job "$id"; fi
        answer=$(ended "$id" 60 | field state)
        [[ $(sql "select count(*) from pg_stat_activity where application_name like 'sokmo\_restore\_%'" postgres) == 0 ]] || busy=$((busy + 1))
        # Either both names changed or neither did, and the answer says which.
        if exists "$old"; then
            [[ $answer == succeeded ]] && exists "$db" && ! exists "$name" || bad=$((bad + 1))
            switch "$old" "$name"
            ended "$id" 60 >/dev/null
        else
            [[ $answer == failed ]] && exists "$db" && exists "$name" || bad=$((bad + 1))
        fi
        remove "$name"
        ended "$id" 60 >/dev/null
    done
    echo "       $cut of 15 were cut off at work."
    check "some were cut off at work" test "$cut" -gt 0
    check "it happened or it did not, and it said which" is "$bad" 0
    check "and PostgreSQL did nothing more for it" is "$busy" 0
    check "only the site's database is left" is "$(databases)" "$before"

    missing
    site_goes_away

    echo "== Afterwards"
    check "no state file holds the request or data" fails grep -rqE "planted|:$storage_port|$db" "$jobs"
    check "nor does the journal" lacks "$(journalctl -u 'sokmo-job-*' -o cat --no-pager)" planted
    check "the pipe is gone" empty /run/sokmo-jobs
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

case "${1:-}" in
all) all ;;
test)
    trap 'clean' EXIT
    setup
    serve works
    weekly_test
    finish
    ;;
site)
    trap 'clean' EXIT
    setup
    serve works
    site_goes_away
    finish
    ;;
missing)
    trap 'clean' EXIT
    setup
    serve works
    missing
    finish
    ;;
before-reboot)
    setup
    serve slow
    if [[ ${2:-} == test ]]; then restore good null; else restore good "$(copy restored)"; fi
    reaches "$id" 60 restoring_data
    echo "$id" >"$saved"
    status "$id"
    echo "Now reboot within 40 seconds."
    ;;
after-reboot)
    answer=$(status "$(<"$saved")")
    echo "$answer"
    before=$db
    check "it says it was cut off" is "$(field problem <<<"$answer")" interrupted
    nothing_left "after the reboot"
    serve works
    restore good null
    check "a new restore works" is "$(ended "$id" 300 | field state)" succeeded
    stop_storage
    finish
    ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
