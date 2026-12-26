#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot: that an agent job survives its connection
# and its agent, keeps to its limits and leaves nothing behind. It kills processes and restarts
# PostgreSQL, so run it only on a server you can throw away. Needs root, PostgreSQL 15 or later
# on port 5432, and the sokmo-agent to test at /usr/sbin/sokmo-agent.
#
#   test-agent-jobs.sh all              every check except a reboot and SSH, about 6 minutes
#   test-agent-jobs.sh backup           every check of a real backup and its restore.
#                                       Needs the age program: apt-get install age
#   test-agent-jobs.sh request          print a new job request, to start one over SSH
#   test-agent-jobs.sh hold             keep a table locked for 50 seconds, so the next job waits
#   test-agent-jobs.sh before-reboot    start a job that is still running when you reboot
#   test-agent-jobs.sh after-reboot     check what became of it
#   test-agent-jobs.sh clean            drop the test database and its role
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
jobs=/var/lib/sokmo/jobs
db=sokmo_jobtest
owner=planted-owner-7f3a
saved=/root/sokmo-job-before-reboot
store=/root/sokmo-job-storage
storage_port=9177
failures=0
began=$(date +%s)

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
# The agent reads its input to the end, and an SSH session may leave it open.
exec </dev/null
if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
    echo "This server has sites. Use one you can throw away." >&2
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
new_id() { # [seconds ago]
    local time random
    time=$(printf '%012x' $((($(date +%s) - ${1:-0}) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    echo "${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
}
request() { # <id> [seconds] [memory]
    printf '{"id":"%s","work":{"kind":"measure_dump","database":{"name":"%s","owner":"%s"}},"limits":{"seconds":%s,"memory_mib":%s,"file_mib":1}}\n' \
        "$1" "$db" "$owner" "${2:-3600}" "${3:-512}"
}
start() { request "$@" | "$agent" job start; }
status() { "$agent" job status "$1"; }
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
unit() { echo "sokmo-job-$1.service"; }
main_pid() { systemctl show -p MainPID --value "$(unit "$1")"; }
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
is() { [[ $1 == "$2" ]]; }
fails() { ! "$@"; }
gone() { [[ $(systemctl show -p LoadState --value "$(unit "$1")") == not-found ]]; }
# One that has ended can wait two seconds until runuser, which was stopped with it, takes note. That is no dump.
no_dump() { ! pgrep -r D,R,S,T -x pg_dump && [[ $(sql "select count(*) from pg_stat_activity where application_name = 'pg_dump'" postgres) == 0 ]]; }
starts() {
    journalctl --sync
    journalctl -u "$(unit "$1")" -o cat --no-pager | grep -c '^Started ' || true
}
empty() { [[ -z $(ls -A "$1") ]]; }
holding() { find "$jobs" -type f -newermt "@$began" -exec grep -lE "$1" {} +; } # <words>: of this run, since other jobs have other words

wait_for() { # <id> <seconds> <field> <value>: waits, then prints the last answer
    local answer='' end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        answer=$(status "$1")
        [[ $(field "$3" <<<"$answer") != "$4" ]] || break
        sleep 1
    done
    echo "$answer"
}
ended() { # <id> <seconds>
    local answer='' end=$((SECONDS + $2))
    while ((SECONDS < end)); do
        answer=$(status "$1")
        [[ $(field state <<<"$answer") == running ]] || break
        sleep 1
    done
    echo "$answer"
}
hold() { # <seconds>: a lock that makes the next dump wait
    {
        exec </dev/null >/dev/null 2>&1 # or an SSH session would wait for it
        sql "begin; lock table rows in access exclusive mode; select pg_sleep($1); commit"
    } &
    sleep 1
}
release() { sql "select pg_terminate_backend(pid) from pg_stat_activity where query like '%pg_sleep%' and pid <> pg_backend_pid()" postgres >/dev/null; }

setup() {
    [[ $(sql "select count(*) from pg_database where datname = '$db'" postgres) == 0 ]] || return 0
    sql "create role $db login" postgres
    sql "comment on role $db is 'sokmo:$owner'" postgres
    sql "create database $db owner $db" postgres
    sql "create table rows as select g as id, md5(g::text) || 'planted-row-51c9' as text from generate_series(1, 1500000) g"
}
clean() {
    release 2>/dev/null || true
    sql "drop database if exists ${db}_restored with (force)" postgres
    sql "drop database if exists $db with (force)" postgres
    sql "drop role if exists $db" postgres
    rm -f "$saved"
}
running_job() { # sets $id to a job that waits for the lock
    hold 55
    id=$(new_id)
    start "$id" "$@" >/dev/null
    wait_for "$id" 15 step dumping >/dev/null
    sleep 1
}

all() {
    local id other answer first pid props before
    trap 'release 2>/dev/null || true' EXIT
    setup

    echo "== A whole job"
    id=$(new_id)
    before=$(date +%s%N)
    answer=$(start "$id")
    check "start answers within 3 seconds" test $((($(date +%s%N) - before) / 1000000)) -lt 3000
    check "it is running or done" has "running succeeded" "$(field state <<<"$answer")"
    first=$(ended "$id" 120)
    echo "       $first"
    check "it succeeded" is "$(field state <<<"$first")" succeeded
    check "it has a size" test "$(field bytes <<<"$first")" -gt 1000000
    check "the unit is gone" gone "$id"
    check "the pipe is gone" empty /run/sokmo-jobs
    check "the state file is for root only" is "$(stat -c %a:%U "$jobs/$id.json")" 600:root
    check "the same ID gives the same answer" is "$(start "$id")" "$first"
    check "and did not run again" is "$(starts "$id")" 1
    check "an unknown ID is unknown" is "$(status "$(new_id)" | field answer)" unknown
    check "an ID from two days ago is refused" fails start "$(new_id 172800)"
    check "the work does not run outside its unit" fails "$agent" job run "$id"

    echo "== While it runs"
    running_job
    pid=$(main_pid "$id")
    check "it lives in its own unit, not in this session" grep -q "/system.slice/$(unit "$id")" "/proc/$pid/cgroup"
    props=$(systemctl show "$(unit "$id")")
    for want in RuntimeMaxUSec=1h MemoryMax=536870912 MemorySwapMax=0 LimitFSIZE=1048576 LimitCORE=0 TasksMax=32 \
        ProtectSystem=strict ProtectHome=yes OOMPolicy=continue CPUWeight=20 IOWeight=20 Nice=10; do
        check "limit $want" grep -qx "$want" <<<"$props"
    done
    for other in /var/lib/sokmo/x /tmp/x /root/x /home/x; do
        check "it cannot write $other" fails nsenter -t "$pid" -m touch "$other"
    done
    check "it can write its state" nsenter -t "$pid" -m touch "$jobs/$id.json"
    # The brackets keep grep from finding itself.
    check "the request is in no argument" is "$(grep -lsa '[p]lanted-owner' /proc/[0-9]*/cmdline || true)" ""
    check "nor in the unit" lacks "$props" planted
    other=$(new_id)
    check "a second job is told to wait" is "$(start "$other" | field answer)" busy
    check "and left no trace" is "$(status "$other" | field answer)" unknown
    check "deploys are not blocked" flock -n /run/sokmo-agent.lock true

    echo "== Stop"
    before=$SECONDS
    answer=$("$agent" job stop "$id")
    check "it is stopped" is "$(field state <<<"$answer")" stopped
    check "within 25 seconds" test $((SECONDS - before)) -lt 25
    check "no pg_dump is left" no_dump
    check "a stop does not change a result" is "$("$agent" job stop "$id")" "$answer"
    release

    echo "== Killed: the job itself"
    running_job
    kill -9 "$(main_pid "$id")"
    answer=$(ended "$id" 40)
    check "it says it was cut off" is "$(field problem <<<"$answer")" interrupted
    check "no pg_dump is left" no_dump
    release

    echo "== Killed: pg_dump"
    running_job
    pkill -9 -x pg_dump
    answer=$(ended "$id" 40)
    check "it says it was cut off" is "$(field problem <<<"$answer")" interrupted
    release

    echo "== Killed: the agent, at 25 moments of the start"
    local moment bad=0 twice=0
    for moment in $(seq 0 25); do
        id=$(new_id)
        request "$id" >/run/sokmo-job-test-request
        "$agent" job start </run/sokmo-job-test-request >/dev/null 2>&1 &
        pid=$!
        sleep "$(printf '0.%03d' $((moment * 12)))"
        kill -9 "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
        # What the panel does: send the same request again.
        "$agent" job start </run/sokmo-job-test-request >/dev/null
        answer=$(ended "$id" 90)
        case "$(field state <<<"$answer"):$(field problem <<<"$answer")" in
        succeeded:null | failed:interrupted | failed:not_started) ;;
        *) bad=$((bad + 1)) && echo "       $answer" ;;
        esac
        [[ $(starts "$id") -le 1 ]] || twice=$((twice + 1))
    done
    rm -f /run/sokmo-job-test-request
    check "every one ended with a result" is "$bad" 0
    check "none ran twice" is "$twice" 0
    id=$(new_id)
    start "$id" >/dev/null
    check "no pipe is left" empty /run/sokmo-jobs
    ended "$id" 90 >/dev/null

    echo "== Limits (over a minute each)"
    running_job 60
    pkill -STOP -x pg_dump
    answer=$(ended "$id" 100)
    check "time" is "$(field problem <<<"$answer")" time_limit
    check "no pg_dump is left" no_dump
    release
    hold 90
    id=$(new_id)
    start "$id" >/dev/null
    answer=$(ended "$id" 90)
    check "a locked table" is "$(field problem <<<"$answer")" table_locked
    release
    # One value of 60 MB is 120 MB as text, which pg_dump holds in memory.
    sql "create table wide as select decode(repeat('ab', 60000000), 'hex') as value"
    id=$(new_id)
    start "$id" 3600 64 >/dev/null
    answer=$(ended "$id" 90)
    check "memory" is "$(field problem <<<"$answer")" memory_limit
    sql "drop table wide"

    echo "== PostgreSQL restarts under a job"
    running_job
    systemctl restart postgresql
    sleep 5
    answer=$(ended "$id" 90)
    echo "       $answer"
    check "it failed cleanly" is "$(field state <<<"$answer")" failed
    check "no pg_dump is left" no_dump

    echo "== Afterwards"
    other=$(new_id 691200)
    cp "$jobs/$id.json" "$jobs/$other.json"
    # The agent keeps a job for a week after its end, not after its start.
    sed -i -E "s/(\"finished_at\": *)[0-9]+/\1$(($(date +%s) - 691200))/" "$jobs/$other.json"
    id=$(new_id)
    start "$id" >/dev/null
    check "a file from 8 days ago is removed" test ! -e "$jobs/$other.json"
    check "a new job still works" is "$(ended "$id" 120 | field state)" succeeded
    check "no state file holds the request or data" is "$(holding "planted|http|$db")" ""
    check "nor does the journal" lacks "$(journalctl -u 'sokmo-job-*' -o cat --no-pager)" planted
    # Only a server that Sokmo set up has this file.
    if [[ -e /etc/needrestart/conf.d/50-sokmo.conf ]]; then
        check "needrestart leaves jobs and builds alone" left_alone /etc/needrestart/conf.d/50-sokmo.conf \
            "sokmo-job-$id.service" "sokmo-build-$id.service" sokmo-build-step.service sokmo-changes.service sokmo-updates.service \
            sokmo-refresh-812.service
        check "and only those" fails left_alone /etc/needrestart/conf.d/50-sokmo.conf fwupd.service
    fi
    clean
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

# Whether a rule of needrestart keeps it from restarting each of these units.
left_alone() { # <file> <unit>…
    perl -e '
        our %nrconf;
        my $file = shift;
        defined(do $file) or die "Could not read $file";
        my $rules = $nrconf{override_rc};
        for my $unit (@ARGV) {
            exit 1 unless grep { !$rules->{$_} && $unit =~ /$_/ } keys %$rules;
        }' "$@"
}

# Takes parts like S3 does. The file `mode` says how it behaves.
storage() {
    rm -rf "$store"
    mkdir -m 700 "$store"
    echo works >"$store/mode"
    cat >"$store/server.py" <<'PYTHON'
import base64, hashlib, http.server, pathlib, sys, time
from urllib.parse import parse_qs, urlsplit

store = pathlib.Path(__file__).parent
seen = {}

class Storage(http.server.BaseHTTPRequestHandler):
    def do_PUT(self):
        mode = (store / "mode").read_text().strip()
        part = parse_qs(urlsplit(self.path).query)["partNumber"][0]
        seen[part] = seen.get(part, 0) + 1
        if mode == "hangs":
            (store / "hanging").touch()
            time.sleep(120)
            return
        if mode == "cuts" and seen[part] == 1:
            self.rfile.read(1000)
            self.close_connection = True
            return
        body = self.rfile.read(int(self.headers["Content-Length"]))
        status = 200
        if mode == "refuses":
            status = 403
        elif mode == "busy" and seen[part] < 3:
            status = 503
        elif base64.b64encode(hashlib.md5(body).digest()).decode() != self.headers["Content-MD5"]:
            status = 400
        else:
            (store / f"part-{int(part):05}").write_bytes(body)
        self.send_response(status)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, *args):
        pass

http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Storage).serve_forever()
PYTHON
}
serve() { # <mode>: an empty storage that behaves like this
    echo "$1" >"$store/mode"
    rm -f "$store"/part-* "$store/hanging"
    [[ -z ${server_pid:-} ]] || { kill "$server_pid" && wait "$server_pid"; } 2>/dev/null || true
    python3 "$store/server.py" "$storage_port" &
    server_pid=$!
    local end=$((SECONDS + 10))
    until (exec 3<>"/dev/tcp/127.0.0.1/$storage_port") 2>/dev/null || ((SECONDS > end)); do sleep 0.2; done
}
back_up() { # <id> <part size in MiB> <parts>
    local signatures
    signatures=$(for ((n = 1; n <= $3; n++)); do printf '"%064x",' "$n"; done)
    printf '{"id":"%s","work":{"kind":"back_up","database":{"name":"%s","owner":"%s"},"upload":{"recipient":"%s","url":"http://127.0.0.1:%s/planted-bucket/key?uploadId=planted-upload","part_mib":%s,"signatures":[%s]}},"limits":{"seconds":3600,"memory_mib":512,"file_mib":1}}\n' \
        "$1" "$db" "$owner" "$(age-keygen -y "$store/key.txt")" "$storage_port" "$2" "${signatures%,}" | "$agent" job start
}
uploading() { # sets $id to a backup whose first part hangs
    serve hangs
    id=$(new_id)
    back_up "$id" 5 64 >/dev/null
    local end=$((SECONDS + 30))
    until [[ -e $store/hanging ]] || ((SECONDS > end)); do sleep 0.5; done
}
rows() { sql "select count(*) || ' ' || md5(string_agg(text, '' order by id)) from rows" "$1"; }
no_curl() { ! pgrep -x curl; }

backup() {
    local id answer props parts bytes
    command -v age >/dev/null || { echo "Install age first: apt-get install age" >&2; exit 1; }
    trap 'kill "${server_pid:-}" 2>/dev/null || true; rm -rf "$store"' EXIT
    setup
    storage
    age-keygen -o "$store/key.txt" 2>/dev/null

    echo "== A whole backup"
    serve works
    id=$(new_id)
    back_up "$id" 5 64 >/dev/null
    answer=$(ended "$id" 180)
    echo "       $answer"
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    check "it says which PostgreSQL" test "$(field postgres <<<"$answer")" -ge 15
    parts=("$store"/part-*)
    cat "${parts[@]}" >"$store/backup.age"
    bytes=$(stat -c %s "$store/backup.age")
    check "it came in several parts" test "${#parts[@]}" -gt 3
    check "its size is what storage has" is "$(field bytes <<<"$answer")" "$bytes"
    check "it is encrypted" is "$(head -c 21 "$store/backup.age")" "age-encryption.org/v1"
    check "and shows no data" fails grep -qa "planted-row" "$store/backup.age"
    check "age opens it" age --decrypt -i "$store/key.txt" -o "$store/restore.dump" "$store/backup.age"
    sql "create database ${db}_restored template template0" postgres
    check "pg_restore restores it" runuser -u postgres -- pg_restore -p 5432 --no-owner --no-privileges \
        --exit-on-error -d "${db}_restored" <"$store/restore.dump"
    check "every row is the same" is "$(rows "${db}_restored")" "$(rows "$db")"
    sql "drop database ${db}_restored" postgres
    rm -f "$store/restore.dump" "$store/backup.age"

    echo "== While it sends"
    uploading
    check "curl is at work" pgrep -x curl
    # The brackets keep grep from finding itself.
    check "the URL is in no argument" is "$(grep -lsa '[p]lanted' /proc/[0-9]*/cmdline || true)" ""
    props=$(systemctl show "$(unit "$id")")
    check "nor in the unit" lacks "$props" planted
    check "deploys are not blocked" flock -n /run/sokmo-agent.lock true
    answer=$("$agent" job stop "$id")
    check "it can be stopped" is "$(field state <<<"$answer")" stopped
    check "no curl is left" no_curl
    check "no pg_dump is left" no_dump

    echo "== Trouble with storage"
    uploading
    echo works >"$store/mode"
    pkill -9 -x curl
    check "a killed curl is tried again" is "$(ended "$id" 180 | field state)" succeeded
    local mode
    for mode in busy cuts; do
        serve "$mode"
        id=$(new_id)
        back_up "$id" 16 64 >/dev/null
        check "storage that $mode at first gets it after all" is "$(ended "$id" 180 | field state)" succeeded
    done
    serve refuses
    id=$(new_id)
    back_up "$id" 5 64 >/dev/null
    check "a refusal ends it" is "$(ended "$id" 60 | field problem)" upload_refused
    check "no pg_dump is left" no_dump
    serve works
    id=$(new_id)
    back_up "$id" 5 2 >/dev/null
    check "more data than signed parts ends it" is "$(ended "$id" 60 | field problem)" too_large
    check "no pg_dump is left" no_dump

    echo "== The largest parts, in the memory the panel allows"
    sql "create table big as select md5(random()::text) || md5(random()::text) as text from generate_series(1, 9000000)"
    serve works
    id=$(new_id)
    back_up "$id" 128 64 >/dev/null
    answer=$(ended "$id" 600)
    echo "       $answer"
    check "it succeeded" is "$(field state <<<"$answer")" succeeded
    parts=("$store"/part-*)
    check "in more than two parts" test "${#parts[@]}" -gt 2
    sql "drop table big"

    echo "== Afterwards"
    check "no state file holds the request or data" is "$(holding "planted|http|age1|$db")" ""
    check "nor does the journal" lacks "$(journalctl -u 'sokmo-job-*' -o cat --no-pager)" planted
    check "the pipe is gone" empty /run/sokmo-jobs
    clean
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all) all ;;
backup) backup ;;
request)
    setup >&2
    request "$(new_id)"
    ;;
hold)
    setup
    hold 50
    ;;
before-reboot)
    setup
    running_job
    echo "$id" >"$saved"
    status "$id"
    echo "Now reboot within 40 seconds."
    ;;
after-reboot)
    answer=$(status "$(<"$saved")")
    echo "$answer"
    check "the job ended with a result" is "$(field state <<<"$answer")" failed
    check "it says it was cut off" is "$(field problem <<<"$answer")" interrupted
    id=$(new_id)
    start "$id" >/dev/null
    check "a new job works" is "$(ended "$id" 120 | field state)" succeeded
    exit $((failures > 0))
    ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
