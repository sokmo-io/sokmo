#!/usr/bin/env bash
# Proves on a real server that Laravel Horizon takes the place of a site's workers and gives it back, and that every
# job runs exactly once meanwhile: in a deploy, after a new environment, a killed Horizon, an update of Redis, a roll
# back to a release without Horizon, and a restart of the server. Run it only on a server you can throw away; it
# refuses one that has a site, a Valkey or a Redis.
#
# Needs root, Ubuntu 24.04 or 26.04 set up by Sokmo with 2 GB of memory and PHP 8.5, "app" in
# /var/lib/sokmo/role.json, and the agent to test in /usr/sbin/sokmo-agent after `sokmo-agent configure`. And the
# folder app/ of a Laravel app in a .tgz, with laravel/horizon in its vendor/.
#
#   test-agent-horizon.sh all app.tgz      every check but the restart of the server, then it cleans up
#   test-agent-horizon.sh restart app.tgz  leaves a site with jobs and Horizon, and restarts the server
#   test-agent-horizon.sh after            once it is back: every job ran once, and Redis ended last. Cleans up
#   test-agent-horizon.sh memory app.tgz   what the usual workers and Horizon hold, with 1 to 10 processes
#   test-agent-horizon.sh keys app.tgz     how long a status takes with a million keys
#   test-agent-horizon.sh clean            removes what the checks made, also after a run that was cut off
#
# Exit 0 and "Every check passed." is the proof.
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
registry=/var/lib/sokmo/sites
work=/var/tmp/sokmo-horizon-test
base=/home/acme/acme
marks=/home/acme/marks
worker=acme-worker@1.service
failures=0
answer=
export LC_ALL=C.UTF-8 DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
cd / # The user of the site may not look into /root.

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
    [[ $2 == "$3" ]] || echo "       found $2, expected $3"
}
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.2
    done
    return 1
}
property() { systemctl show -p "$1" --value "$2"; }
packages() { dpkg-query -W -f '${db:Status-Status} ${Package}\n' | sed -n 's/^installed //p' | sort; }

# The agent

run() { # <work as JSON>: sets $answer to the end of the job
    local id time random
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    id="${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
    answer=$(printf '{"id":"%s","work":%s,"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' "$id" "$1" |
        "$agent" job start 2>&1 || true)
    [[ $answer == *'"answer"'* ]] || return 0
    while [[ $answer != *'"state":"succeeded"'* && $answer != *'"state":"failed"'* ]]; do
        sleep 0.2
        answer=$("$agent" job status "$id" </dev/null | tr -d '\n')
    done
}
redis() { # <set_redis or remove_redis> [limit]
    run "$(printf '{"kind":"%s","site":71,"owner":"owner-71"%s}' "$1" "${2:+,\"limit_mb\":$2}")"
}
status() { answer=$("$agent" redis status 71 | tr -d '\n'); } # what it reads is the question
ask() { status <<<'{"cache_database":1,"horizon_prefix":"acme-71-horizon:"}'; }
runs() { ask && [[ $answer == *"\"runs\":\"$1\""* ]]; }
processes() { ask && sed -nE 's/.*"processes":([0-9]+).*/\1/p' <<<"$answer"; }
has_processes() { [[ $(processes) == "$1" ]]; }
apply() { # <workers> <horizon: true, false or nothing for a panel that does not know it> [queues]
    printf '{"id":71,"user":"acme","database":"acme_db","owner":"owner-71","slug":"acme","domain":"acme.internal","aliases":[],"www_redirect":true,"port":8171,"binary_name":"app","workers":%s,"queues":[%s],"runtime":"php","php":"8.5"%s}' \
        "$1" "${3-\"high\",\"default\",\"mail\"}" "${2:+,\"horizon\":$2}" | "$agent" site apply
}

# The app

as() { runuser -u acme -- "$@"; }
artisan() { (cd "$base/current" && as php8.5 artisan "$@"); }
environment() { # [more lines]: as the panel leaves it
    {
        cat "$work/env"
        printf '%s\n' "$@"
    } >"$base/shared/.env"
    chown acme:acme "$base/shared/.env"
}
app_files() { # <release folder>
    cat >"$1/app/Jobs/Mark.php" <<'PHP'
<?php
namespace App\Jobs;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Queue\Queueable;
class Mark implements ShouldQueue
{
    use Queueable;
    public $tries = 1;
    public function __construct(public int $number, public int $wait) {}
    public function handle(): void
    {
        file_put_contents(env('MARKS'), "start {$this->number}\n", FILE_APPEND | LOCK_EX);
        for ($end = microtime(true) + $this->wait; microtime(true) < $end;) usleep(50_000);
        file_put_contents(env('MARKS'), "done {$this->number}\n", FILE_APPEND | LOCK_EX);
    }
}
PHP
    cat >"$1/routes/console.php" <<'PHP'
<?php
use App\Jobs\Mark;
use Illuminate\Support\Facades\Artisan;
Artisan::command('put {from} {count} {wait} {queue}', function () {
    for ($n = 0; $n < $this->argument('count'); $n++) {
        Mark::dispatch($this->argument('from') + $n, (int) $this->argument('wait'))->onQueue($this->argument('queue'));
    }
});
PHP
    cat >"$1/config/horizon.php" <<'PHP'
<?php
return [
    'path' => 'horizon',
    'use' => 'default',
    'prefix' => env('HORIZON_PREFIX', 'horizon:'),
    'middleware' => ['web'],
    'waits' => ['redis:default' => 60],
    'trim' => ['recent' => 60, 'pending' => 60, 'completed' => 60, 'recent_failed' => 10080, 'failed' => 10080, 'monitored' => 10080],
    'fast_termination' => (bool) env('HORIZON_FAST', false),
    'memory_limit' => 64,
    'defaults' => ['main' => [
        'connection' => 'redis',
        'queue' => ['high', 'default', 'mail'],
        'balance' => 'auto',
        'minProcesses' => 1,
        'maxProcesses' => (int) env('HORIZON_MOST', 3),
        'memory' => 128,
        'tries' => 1,
        'timeout' => 60,
        'nice' => (int) env('HORIZON_NICE', 0),
    ]],
    'environments' => ['production' => ['main' => []]],
];
PHP
}
without_horizon() { # <release folder>: as if nobody had installed it yet
    find "$1/vendor/laravel/horizon" "$1/config/horizon.php" "$1/app/Providers/HorizonServiceProvider.php" -delete
    sed -i '/HorizonServiceProvider/d' "$1/bootstrap/providers.php"
    find "$1/bootstrap/cache" -name '*.php' -delete
    # shellcheck disable=SC2016 # it is PHP
    php8.5 -r '
        $file = $argv[1]; $all = json_decode(file_get_contents($file), true);
        $all["packages"] = array_values(array_filter($all["packages"], fn ($one) => $one["name"] !== "laravel/horizon"));
        file_put_contents($file, json_encode($all));' "$1/vendor/composer/installed.json"
}
releases() { # <app.tgz>: `new` and `next` with Horizon, `old` without
    local name
    as mkdir -p "$base/releases" "$base/shared"
    for name in new next old; do
        mkdir "$base/releases/$name"
        tar -xzf "$1" -C "$base/releases/$name" --strip-components=1 --no-same-owner
        app_files "$base/releases/$name"
        ln -sfn "$base/shared/.env" "$base/releases/$name/.env"
    done
    without_horizon "$base/releases/old"
    chown -R acme:acme "$base/releases"
    cat >"$work/env" <<ENV
APP_NAME=Acme
APP_ENV=production
APP_KEY=base64:$(head -c 32 /dev/urandom | base64)
LOG_CHANNEL=stderr
CACHE_STORE=redis
SESSION_DRIVER=array
QUEUE_CONNECTION=redis
QUEUE_FAILED_DRIVER=null
REDIS_CLIENT=phpredis
REDIS_HOST=/run/acme-redis/redis.sock
REDIS_PORT=0
REDIS_PREFIX=acme-71-
HORIZON_PREFIX=acme-71-horizon:
MARKS=$marks
ENV
    environment
    as ln -sfn releases/new "$base/current"
}
switch() { # <release>: the two steps of a deploy and of a roll back that matter here
    as ln -sfn "releases/$1" "$base/current.new"
    as mv -T "$base/current.new" "$base/current"
    "$agent" unit 71 restart workers </dev/null >/dev/null
}

# Jobs. Each has a number and writes when it starts and when it is done.

all=0
put() { # <count> <seconds> <queue…>
    local count=$1 seconds=$2 queue
    shift 2
    for queue in "$@"; do
        artisan put $((all + 1)) "$count" "$seconds" "$queue"
        all=$((all + count))
    done
    echo "$all" >"$work/all"
}
lines() { grep -c "^$1 " "$marks" 2>/dev/null || true; }
finished() { [[ $(lines "done") -ge ${1:-$all} ]]; }
working() { (($(lines start) > $(lines "done"))); }
once() { # <what>: all are done, and none started twice
    wait_for 120 finished || true
    same "$1: all $all jobs are done" "$(lines "done")" "$all"
    same "$1: each one once" "$(lines start) $(sort -u "$marks" | wc -l)" "$all $((2 * all))"
}
under_load() { # 30 jobs in three queues, and some of them run now
    put 10 2 high default mail
    check "jobs run" wait_for 20 working
}
watch() { # notes each moment with both kinds of worker, until it is killed
    local kinds
    while sleep 0.1; do
        kinds=$(pgrep -u acme -af artisan | grep -oE 'artisan (horizon|queue:work)( |$)' | sort -u | wc -l) || true
        if ((kinds > 1)); then date >>"$work/both"; fi
    done
}

# Checks

set_up() { # <app.tgz>
    [[ -f ${1:-} ]] || { echo "Which app.tgz?" >&2; exit 1; }
    if compgen -G "$registry/*.json" >/dev/null || packages | grep -qE '^(valkey|redis)-'; then
        echo "This server has a site, a Valkey or a Redis. Use one you can throw away." >&2
        exit 1
    fi
    mkdir -p "$work"
    packages >"$work/packages"
    check "the site is applied" apply 3 "" ""
    releases "$1"
    redis set_redis "${2:-64}"
    check "it has a Redis" grep -q '"state":"succeeded"' <<<"$answer"
}
usual() {
    echo "== The usual workers look at one queue"
    cp "$units/acme-worker@.service" "$work/before.service"
    "$agent" unit 71 start all </dev/null >/dev/null
    put 2 0 default high mail
    check "default is done" wait_for 20 finished 2
    sleep 5
    same "the others wait" "$(lines "done")" 2
    status </dev/null
    same "and an older question names them" "$(grep -oE '"name":"[a-z]*","waiting":[0-9]' <<<"$answer" | sort | tr '\n' ' ')" \
        '"name":"high","waiting":2 "name":"mail","waiting":2 '
    check "without the new parts" test "$answer" = "${answer/others/}" -a "$answer" = "${answer/horizon/}"
}
to_horizon() {
    echo "== Horizon in their place"
    put 5 2 default
    check "a job runs" wait_for 20 working
    check "the site is applied" apply 3 true
    check "Horizon runs" wait_for 20 runs horizon
    same "the other two workers are off" "$(systemctl is-active 'acme-worker@2.service' 'acme-worker@3.service' | tr '\n' ' ')" "inactive inactive "
    same "and stay off" "$(systemctl is-enabled 'acme-worker@2.service' 'acme-worker@3.service' | tr '\n' ' ')" "disabled disabled "
    once "the change"
    check "three processes" wait_for 20 has_processes 3
    ask
    check "for every queue" grep -q '"queues":\["default","high","mail"\]' <<<"$answer"
}
deploys() {
    local fast release=next
    for fast in false true; do
        echo "== A deploy while jobs run, fast_termination $fast"
        environment "HORIZON_FAST=$fast"
        "$agent" unit 71 restart workers </dev/null >/dev/null
        under_load
        switch $release
        check "Horizon runs" wait_for 20 runs horizon
        check "from the new release" test "$(readlink "/proc/$(property MainPID $worker)/cwd")" = "$base/releases/$release"
        once "the deploy"
        release=new
    done
    environment
}
new_environment() {
    echo "== A new environment while jobs run"
    under_load
    environment HORIZON_MOST=5
    "$agent" unit 71 restart environment </dev/null >/dev/null
    once "the change"
    put 40 1 high
    check "five processes now" wait_for 30 has_processes 5
    once "with them"
    environment
}
killed() {
    local pid
    echo "== Horizon is killed while jobs run"
    under_load
    pid=$(property MainPID $worker)
    kill -9 "$pid"
    check "it is back" wait_for 60 back "$pid"
    once "the kill"
}
back() { runs horizon && [[ $(property MainPID $worker) != "$1" ]]; }
redis_again() {
    local pid
    echo "== Redis starts again while jobs run, as after an update"
    under_load
    pid=$(property MainPID acme-redis.service)
    systemctl --no-block try-restart $worker acme-redis.service
    check "Redis is a new one" wait_for 60 other_redis "$pid"
    check "Horizon runs" wait_for 60 runs horizon
    once "the update"
}
other_redis() { [[ $(property MainPID acme-redis.service) != "$1" && $(property ActiveState acme-redis.service) == active ]]; }
rolled_back() {
    echo "== A roll back to a release without Horizon, while jobs run"
    under_load
    switch old
    check "the usual worker runs" wait_for 20 runs usual_worker
    same "one of them" "$(pgrep -u acme -cf 'artisan queue:work')" 1
    once "the roll back"
    echo "== And forward again"
    under_load
    switch new
    check "Horizon runs" wait_for 20 runs horizon
    once "the deploy"
}
settings() {
    echo "== Settings of Horizon"
    environment HORIZON_NICE=10
    "$agent" unit 71 restart workers </dev/null >/dev/null
    put 2 0 high mail
    once "nice"
    same "its processes wait for others" "$(ps -o ni= -p "$(pgrep -u acme -f horizon:work | head -1)" | tr -d ' ')" 10
    environment APP_ENV=staging
    "$agent" unit 71 restart workers </dev/null >/dev/null
    check "an APP_ENV without a part in config/horizon.php: Horizon runs" wait_for 20 runs horizon
    sleep 5
    same "with no process, and the status says so" "$(processes)" 0
    environment
    "$agent" unit 71 restart workers </dev/null >/dev/null
}
others() {
    echo "== Other keys"
    cli mset acme-71-cart:1 x acme-71-cart:2 y >/dev/null
    ask
    check "two" grep -q '"others":{"count":2,"whole":true}' <<<"$answer"
    check "without their names" test "$answer" = "${answer/cart/}"
    cli del acme-71-cart:1 acme-71-cart:2 >/dev/null
}
to_usual() {
    echo "== The usual workers again, while jobs run"
    under_load
    check "a panel that does not know Horizon" apply 3 "" ""
    same "three workers" "$(systemctl is-active 'acme-worker@1.service' 'acme-worker@2.service' 'acme-worker@3.service' | tr '\n' ' ')" "active active active "
    check "the unit is as before" cmp "$units/acme-worker@.service" "$work/before.service"
    check "a panel that knows it" apply 3 false
    once "the change"
}
clean() {
    # Only what these checks made: the sites of a panel have other owners.
    if grep -qs '"owner":"owner-71"' "$registry/71".{json,creating}; then
        "$agent" site remove 71 </dev/null >/dev/null 2>&1 || true
    fi
    if [[ -e $work/packages ]]; then # also what came with Valkey
        mapfile -t new < <(comm -13 "$work/packages" <(packages))
        if ((${#new[@]})); then apt-get -qq -o DPkg::Lock::Timeout=600 purge -y "${new[@]}" >/dev/null; fi
        systemctl unmask --quiet valkey-server.service 2>/dev/null || true
        rm -f /var/lib/sokmo/redis-packages
    fi
    rmdir /etc/sokmo-redis /var/lib/sokmo-redis 2>/dev/null || true
    rm -rf "$work"
}
verdict() {
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

# What it holds

held() { # MB of all processes in the unit; what they share counts once
    local pid total=0 one
    while read -r pid; do
        one=$(awk '/^Pss:/ { print $2 }' "/proc/$pid/smaps_rollup" 2>/dev/null || echo 0)
        total=$((total + one))
    done < <(cat /sys/fs/cgroup/sokmo.slice/sokmo-sites.slice/acme-worker@*.service/cgroup.procs)
    echo $((total / 1024))
}
memory() {
    local count most
    "$agent" unit 71 start all </dev/null >/dev/null
    for count in 1 3; do
        apply $count false
        put 100 0 high default mail
        once "$count usual workers"
        sleep 3
        echo "usual workers: $count, $(held) MB"
    done
    for most in 3 5 10; do
        environment "HORIZON_MOST=$most"
        apply 1 true
        wait_for 20 runs horizon || true
        sleep 5
        echo "Horizon at rest, $(processes) processes, $(held) MB"
        put 100 0 high default mail
        put 60 1 high
        sleep 20
        echo "Horizon at work, $(processes) processes, $(held) MB"
        once "Horizon with $most processes"
    done
}
keys() {
    local count
    apply 1 true
    "$agent" unit 71 start all </dev/null >/dev/null
    for count in 1000 100000 1000000; do
        many $count 0
        echo "$count keys of the app: $(seconds status </dev/null) without a question, $(seconds ask) with it"
        ask
        echo "       $answer"
        cli config resetstat >/dev/null
        as timeout 5 valkey-cli -s /run/acme-redis/redis.sock --latency >"$work/latency" 2>/dev/null &
        ask
        wait || true
        echo "       waits of the app meanwhile (min max avg ms, samples): $(tail -c 60 "$work/latency" | tr '\r' '\n' | tail -1)"
    done
    cli flushall >/dev/null
    many 1000000 1
    echo "1000000 keys in the cache: $(seconds status </dev/null) without a question, $(seconds ask) with it"
    ask
    echo "       $answer"
}
cli() { as valkey-cli -s /run/acme-redis/redis.sock "$@"; }
many() { # <keys> <database>
    awk -v n="$1" 'BEGIN { for (i = 0; i < n; i++) printf "SET acme-71-thing:%d x\n", i }' | cli -n "$2" --pipe >/dev/null
}
seconds() { # <command…>
    local TIMEFORMAT='%R s'
    { time "$@"; } 2>&1
}

case ${1:-} in
all)
    trap 'kill "${watcher:-0}" 2>/dev/null || true' EXIT
    set_up "${2:-}"
    watch &
    watcher=$!
    usual
    to_horizon
    deploys
    new_environment
    killed
    redis_again
    rolled_back
    settings
    others
    to_usual
    same "never both kinds of worker at once" "$(wc -l 2>/dev/null <"$work/both" || echo 0)" 0
    kill "$watcher"
    clean
    verdict
    ;;
restart)
    set_up "${2:-}"
    apply 3 true
    "$agent" unit 71 start all </dev/null >/dev/null
    check "Horizon runs" wait_for 20 runs horizon
    under_load
    put 5 5 high default mail
    ((failures == 0)) || verdict
    systemctl reboot
    ;;
after)
    all=$(<"$work/all")
    check "Horizon runs" wait_for 60 runs horizon
    once "the restart of the server"
    last=$(journalctl -b -1 -o short-monotonic --no-pager -u $worker -u acme-redis.service | grep -E 'systemd\[1\]: Stopped' | tail -2 | sed -E 's/.*(acme-[a-z]*).*/\1/' | tr '\n' ' ')
    same "Redis ended last" "$last" "acme-worker acme-redis "
    clean
    verdict
    ;;
memory | keys)
    set_up "${2:-}" 256
    "$1"
    clean
    verdict
    ;;
clean) clean ;;
*) sed -n '2,/^set /p' "$0" | sed -n 's/^# \{0,1\}//p' ;;
esac
