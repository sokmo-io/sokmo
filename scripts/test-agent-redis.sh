#!/usr/bin/env bash
# Proves on a real server that a site gets a Redis of its own, that the same request again changes nothing, that a
# cut at any moment leaves something that can go on, that jobs outlive a kill, an update and a restart of the
# server, and that nobody else gets in. It installs and purges Valkey many times and restarts the server, so run it
# only on a server you can throw away; it refuses one that has a site, a Valkey or a Redis.
#
# Needs root, Ubuntu 24.04 or 26.04 set up by Sokmo with 2 GB of memory and PHP 8.5, "app" in
# /var/lib/sokmo/role.json, and the agent to test in /usr/sbin/sokmo-agent after `sokmo-agent configure`.
#
#   test-agent-redis.sh all       every check but the restart of the server, about 15 minutes, then it cleans up
#   test-agent-redis.sh restart   leaves a site with jobs and a worker, and restarts the server
#   test-agent-redis.sh after     once it is back: the jobs are there, and the worker ended before Redis. Cleans up
#   test-agent-redis.sh clean     removes what the checks made, also after a run that was cut off
#
# Exit 0 and "Every check passed." is the proof.
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
registry=/var/lib/sokmo/sites
ours=/var/lib/sokmo/redis-packages
work=/var/tmp/sokmo-redis-test
failures=0
answer=
export LC_ALL=C.UTF-8 DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
cd / # The users of the sites may not look into /root.
codename=$(. /etc/os-release && echo "$VERSION_CODENAME")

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
fails() { ! "$@"; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.1
    done
    return 1
}

# Jobs of the agent

new_id() {
    local time random
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    echo "${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
}
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p" <<<"$answer"; }
start() { # <id> <work as JSON>
    printf '{"id":"%s","work":%s,"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' "$1" "$2" |
        "$agent" job start 2>&1 || true
}
ended() { # <id>: sets $answer
    answer=$("$agent" job status "$1" </dev/null | tr -d '\n')
    [[ $(field state) != running ]]
}
run() { # <work as JSON>: sets $answer
    local id
    id=$(new_id)
    answer=$(start "$id" "$1")
    [[ $answer == *'"answer"'* ]] || return 0
    until ended "$id"; do sleep 0.2; done
}
work_of() { # <kind> <site> [limit]
    printf '{"kind":"%s","site":%s,"owner":"owner-%s"%s}' "$1" "$2" "$2" "${3:+,\"limit_mb\":$3}"
}
set_redis() { run "$(work_of set_redis "$@")"; }
remove_redis() { run "$(work_of remove_redis "$@")"; }
succeeded() { # <what>
    same "$1" "$(field state)" succeeded
    [[ $(field state) == succeeded ]] || echo "       $answer"
}
refused() { # <what> <problem>
    same "$1" "$(field problem)" "$2"
}
status() { answer=$("$agent" redis status "$1" </dev/null | tr -d '\n'); }

# Sites: 71 acme with a Redis, 72 blog without

name() { if [[ $1 == 71 ]]; then echo acme; else echo blog; fi; }
apply() { # <site>
    local name
    name=$(name "$1")
    printf '{"id":%s,"user":"%s","database":"%s_db","owner":"owner-%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":true,"port":81%s,"binary_name":"app","workers":2,"queues":[],"runtime":"php","php":"8.5"}' \
        "$1" "$name" "$name" "$1" "$name" "$name" "$1" | "$agent" site apply
}
release() { # <site>: an app that is well only while its Redis answers
    local name base
    name=$(name "$1")
    base=/home/$name/$name
    runuser -u "$name" -- mkdir -p "$base/releases/aaaaaaa/public" "$base/shared"
    cat >"$base/releases/aaaaaaa/redis.php" <<PHP
<?php
function answers(): bool {
    \$redis = @stream_socket_client('unix:///run/$name-redis/redis.sock', \$code, \$text, 1);
    if (! \$redis) return false;
    fwrite(\$redis, "PING\r\n");
    return trim((string) fgets(\$redis)) === '+PONG';
}
PHP
    cat >"$base/releases/aaaaaaa/public/index.php" <<'PHP'
<?php
require __DIR__.'/../redis.php';
http_response_code(answers() ? 200 : 500);
PHP
    # A worker that needs a second to finish what it does, and says whether Redis was there until the end.
    cat >"$base/releases/aaaaaaa/artisan" <<'PHP'
<?php
require __DIR__.'/redis.php';
if (($argv[1] ?? '') !== 'queue:work') exit(0);
pcntl_async_signals(true);
$stop = false;
pcntl_signal(SIGTERM, function () use (&$stop) { $stop = true; });
echo 'started, Redis '.(answers() ? 'there' : 'away'), PHP_EOL;
while (! $stop) usleep(50_000);
usleep(1_000_000);
echo 'ended, Redis '.(answers() ? 'there' : 'away'), PHP_EOL;
PHP
    chown -R "$name:$name" "$base/releases"
    runuser -u "$name" -- ln -sfn releases/aaaaaaa "$base/current"
}
cli() { runuser -u acme -- valkey-cli -s /run/acme-redis/redis.sock "$@"; }
answers() { [[ $(cli ping) == PONG ]]; } # it says LOADING while it reads its data
property() { systemctl show -p "$1" --value "$2"; }
memory_max() { cat "/sys/fs/cgroup$(property ControlGroup acme-redis.service)/memory.max"; }
put_jobs() { # <count>
    local n
    for ((n = 0; n < $1; n++)); do echo "RPUSH acme-queues:default job-$n"; done | cli >/dev/null
}
files_of() { # <site>: every file of the site but those of its Redis
    find "$units" /etc/caddy /etc/nginx -type f -name "$(name "$1")[-.]*" ! -name '*-redis.service' \
        -exec sha256sum {} + 2>/dev/null | sort -k2 || true # there is one web server only
}
packages() { dpkg-query -W -f '${db:Status-Status} ${Package}\n' | sed -n 's/^installed //p' | sort; }
purge() { # also what came with them
    mapfile -t new < <(comm -13 "$work/packages" <(packages))
    if ((${#new[@]})); then apt-get -qq -o DPkg::Lock::Timeout=600 purge -y "${new[@]}" >/dev/null; fi
    systemctl unmask --quiet valkey-server.service 2>/dev/null
    rm -f "$ours"
}

empty_server() {
    if compgen -G "$registry/*.json" >/dev/null || dpkg-query -W valkey-server redis-server >/dev/null 2>&1; then
        echo "This server has a site, a Valkey or a Redis. Use one you can throw away." >&2
        exit 1
    fi
}
set_up() {
    local id
    mkdir -p "$work"
    packages >"$work/packages"
    for id in 71 72; do
        check "$(name $id) is applied" apply $id
        release $id
    done
    "$agent" unit 71 start all </dev/null >/dev/null
}

# Checks

foreign() {
    echo "== A Valkey that somebody else installed"
    apt-get -qq -o DPkg::Lock::Timeout=600 install -y valkey-server >/dev/null
    check "it runs" systemctl is-active valkey-server.service
    set_redis 71 32
    refused "the agent refuses" foreign_redis
    check "and it still runs" systemctl is-active valkey-server.service
    check "nothing is written" test ! -e "$ours" -a ! -e "$registry/71.redis"
    purge
}
first() {
    local before pool begun
    echo "== The first Redis"
    before=$(files_of 72)
    pool=$(files_of 71)
    status 71
    same "a site without one says so" "$(field running)" false
    set_redis 71 300
    refused "300 MB is too much for 2 GB" server_too_small
    echo $(($(date +%s) + 600)) >"$registry/71.deploying"
    set_redis 71 32
    check "a deploy keeps it away" grep -q "A deploy or another command" <<<"$answer"
    rm "$registry/71.deploying"
    begun=$SECONDS
    set_redis 71 32
    succeeded "set_redis with 32 MB"
    echo "       in $((SECONDS - begun)) s, version $(field version), $(field socket)"
    same "the package's own service is masked" "$(systemctl is-enabled valkey-server.service || true)" masked
    same "and never ran" "$(journalctl -u valkey-server.service --since "-$((SECONDS - begun + 5))s" -q --no-pager | wc -l)" 0
    same "one server runs" "$(pgrep -c -x 'valkey-server.*')" 1
    same "as the user of the site" "$(ps -o user= -p "$(property MainPID acme-redis.service)")" acme
    same "no port is open" "$(ss -ltnpH | grep -c valkey || true)" 0
    status 71
    same "it runs" "$(field running)" true
    same "with its limit" "$(field limit_bytes)" $((32 << 20))
    same "and no jobs" "$(field jobs)" 0
    same "the kernel's limit" "$(memory_max)" $((96 << 20))
    same "the files of the other site are the same" "$(files_of 72)" "$before"
    same "those of the site too" "$(files_of 71)" "$pool"
    same "the web page of the site reaches it" "$("$agent" site answer 71 / </dev/null)" 200
}
twice() {
    local before
    echo "== The same request again"
    before=$(property MainPID acme-redis.service)$(find /etc/sokmo-redis "$units/acme-redis.service" "$registry/71.redis" "$ours" -printf '%T@ %p\n')
    set_redis 71 32
    succeeded "set_redis with 32 MB again"
    same "nothing changed" "$(property MainPID acme-redis.service)$(find /etc/sokmo-redis "$units/acme-redis.service" "$registry/71.redis" "$ours" -printf '%T@ %p\n')" "$before"
}
strangers() {
    local who
    echo "== Somebody else at the socket"
    for who in nobody blog caddy sokmo; do
        if getent passwd "$who" >/dev/null; then
            check "$who does not get in" fails runuser -u "$who" -- valkey-cli -s /run/acme-redis/redis.sock ping
        fi
    done
    check "nor to the data" fails runuser -u blog -- ls /var/lib/sokmo-redis/acme
    check "its own user does" answers
}
fill() { # <keys of 1 MB> [seconds until they end]
    local n big
    big=$(head -c 1000000 /dev/zero | tr '\0' x)
    for ((n = 0; n < $1; n++)); do echo "SET fill:$n $big${2:+ EX $2}"; done | cli >/dev/null
}
limits() {
    local pid
    echo "== Another limit"
    pid=$(property MainPID acme-redis.service)
    set_redis 71 64
    succeeded "64 MB"
    same "the kernel's limit follows" "$(memory_max)" $((160 << 20))
    fill 45
    set_redis 71 32
    refused "32 MB while 45 MB must stay" redis_too_full
    status 71
    same "the old limit stays" "$(field limit_bytes)" $((64 << 20))
    same "every key is there" "$(cli dbsize)" 45
    cli flushall >/dev/null
    fill 45 3600
    put_jobs 100
    set_redis 71 32
    succeeded "32 MB with 45 MB of cache"
    status 71
    same "the new limit" "$(field limit_bytes)" $((32 << 20))
    same "the jobs are still there" "$(field jobs)" 100
    same "the kernel's limit follows" "$(memory_max)" $((96 << 20))
    same "it never ended" "$(property MainPID acme-redis.service)" "$pid"
    cli flushall >/dev/null
}
killed() {
    echo "== kill -9"
    put_jobs 1000
    sleep 1.5
    kill -9 "$(property MainPID acme-redis.service)"
    check "it comes back" wait_for 10 answers
    status 71
    same "with every job" "$(field jobs)" 1000
}
with_jobs() {
    echo "== A Redis with jobs"
    remove_redis 71
    refused "it stays" redis_in_use
    same "and says how many jobs" "$(field redis_jobs)" 1000
    check "it still runs" answers
}
in_order() { # the worker ended before Redis stopped, and started after Redis
    local ended stopped ready started
    ended=$(property InactiveEnterTimestampMonotonic acme-worker@1.service)
    stopped=$(property InactiveEnterTimestampMonotonic acme-redis.service)
    ready=$(property ActiveEnterTimestampMonotonic acme-redis.service)
    started=$(property ExecMainStartTimestampMonotonic acme-worker@1.service)
    ((ended <= stopped && stopped < ready && ready <= started))
}
moved() { [[ $(property MainPID acme-redis.service) != "$1" && $(property ActiveState 'acme-worker@1.service') == active ]]; }
left_alone() { # <unit>: by a rule of needrestart
    perl -e '
        our %nrconf;
        do "/etc/needrestart/conf.d/50-sokmo.conf";
        my $rules = $nrconf{override_rc};
        exit !grep { !$rules->{$_} && $ARGV[0] =~ /$_/ } keys %$rules;' "$1"
}
update() {
    local pid old begun
    echo "== An update"
    wait_for 20 systemctl is-active --quiet 'acme-worker@1.service' || true
    sleep 2
    pid=$(property MainPID acme-redis.service)
    begun=$(date +%s)
    # Otherwise Ubuntu would restart Redis during the installation, and the workers would lose it.
    check "needrestart leaves it to the agent" left_alone acme-redis.service
    if [[ $codename == noble ]]; then
        old=$(apt-cache madison valkey-server | awk -F' *[|] *' '/noble-security/ { print $2; exit }')
        apt-get -qq -o DPkg::Lock::Timeout=600 install -y --allow-downgrades "valkey-server=$old" "valkey-tools=$old" >/dev/null
        check "the older version of noble-security runs" wait_for 90 moved "$pid"
        status 71
        same "it is $old" "$(field version)" "${old%%[+-]*}"
        sleep 5
        pid=$(property MainPID acme-redis.service)
        begun=$(date +%s)
        echo 0 >"$ours"
        "$agent" updates look </dev/null >/dev/null
        check "the daily look raises it" wait_for 180 moved "$pid"
        status 71
        check "it is a newer one: $(field version)" test "$(field version)" != "${old%%[+-]*}"
        check "the next look is a day later" test "$(($(date +%s) - $(<"$ours")))" -lt 600
    else
        apt-get -qq -o DPkg::Lock::Timeout=600 install -y --reinstall valkey-server valkey-tools >/dev/null
        check "the new files run" wait_for 90 moved "$pid"
    fi
    sleep 2
    check "the worker ended first and came last" in_order
    same "the worker had its Redis until the end" \
        "$(journalctl -t acme-worker --since "@$begun" -q --no-pager -o cat | grep -c away || true)" 0
    status 71
    same "every job is there" "$(field jobs)" 1000
    same "still masked" "$(systemctl is-enabled valkey-server.service || true)" masked
}
removal() {
    echo "== Removal"
    cli flushall >/dev/null
    remove_redis 71
    succeeded "remove_redis"
    check "nothing is left" nothing_left
    remove_redis 71
    succeeded "and again"
    set_redis 71 16
    succeeded "a new one"
    put_jobs 3
    "$agent" site remove 71 </dev/null >/dev/null 2>&1
    check "it goes with the site, jobs or not" nothing_left
    apply 71 >/dev/null 2>&1
    release 71
}
nothing_left() {
    ! systemctl is-active --quiet acme-redis.service &&
        [[ ! -e $units/acme-redis.service && ! -e $units/multi-user.target.wants/acme-redis.service ]] &&
        [[ ! -e /etc/sokmo-redis/acme.conf && ! -e /var/lib/sokmo-redis/acme && ! -e /run/acme-redis ]] &&
        [[ ! -e $registry/71.redis && $(property LoadState acme-redis.service) == not-found ]]
}
cut_off() {
    local delay id
    echo "== A job that is killed"
    for delay in 0.3 1.5 3 5 7 9 12 15 19 23; do
        purge
        id=$(new_id)
        start "$id" "$(work_of set_redis 71 32)" >/dev/null
        sleep "$delay"
        systemctl kill -s KILL "sokmo-job-$id.service" 2>/dev/null || true
        until ended "$id"; do sleep 0.2; done
        echo "       after $delay s: $(field state) $(field problem)"
        set_redis 71 32
        succeeded "the next one makes it whole"
        same "dpkg is whole" "$(dpkg --audit | wc -l)" 0
        check "Redis answers" answers
        remove_redis 71
        succeeded "and it goes again"
    done
}

clean() {
    local id
    for id in 71 72; do
        # Only what these checks made: the sites of a panel have other owners.
        if grep -qs "\"owner\":\"owner-$id\"" "$registry/$id".{json,creating}; then
            "$agent" site remove "$id" </dev/null >/dev/null 2>&1 || true
        fi
    done
    if [[ -e $work/packages ]]; then purge; fi
    rmdir /etc/sokmo-redis /var/lib/sokmo-redis 2>/dev/null || true
    rm -rf "$work"
}
result() {
    if ((failures)); then echo "$failures checks failed."; exit 1; fi
    echo "Every check passed."
}

case ${1:-} in
all)
    empty_server
    trap clean EXIT
    set_up
    foreign
    first
    twice
    strangers
    limits
    killed
    with_jobs
    update
    removal
    cut_off
    result
    ;;
restart)
    empty_server
    set_up
    set_redis 71 32
    succeeded "set_redis"
    put_jobs 1000
    # So that a start is seen as one of after the restart.
    "$agent" unit 71 restart workers </dev/null >/dev/null
    sleep 2
    systemctl reboot
    ;;
after)
    trap clean EXIT
    check "Redis runs" wait_for 60 answers
    status 71
    same "every job is there" "$(field jobs)" 1000
    check "the worker runs" wait_for 60 systemctl is-active --quiet 'acme-worker@1.service'
    said=$(journalctl -b -1 -t acme-worker -q --no-pager -o cat | tail -1)
    same "the worker had its Redis until the end" "$said" "ended, Redis there"
    said=$(journalctl -b -t acme-worker -q --no-pager -o cat | head -1)
    same "and from the start" "$said" "started, Redis there"
    result
    ;;
clean) clean ;;
*) sed -n '2,/^set /{/^set /d;s/^# \{0,1\}//;p;}' "$0"; exit 1 ;;
esac
