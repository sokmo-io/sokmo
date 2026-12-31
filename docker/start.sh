#!/bin/bash
# Runs PostgreSQL and the panel in one container, and ends the container when one of them ends. With SOKMO_DEMO=true
# it is the demo, otherwise a panel of one's own that keeps its data in /data.
set -euo pipefail

files=/data/postgresql/18
as_database() { gosu postgres "$@"; }
as_panel() { gosu sokmo "$@"; }

if [[ ${1:-} == check ]]; then
    exec 3<>/dev/tcp/127.0.0.1/8000
    printf 'GET /up HTTP/1.0\r\nHost: localhost\r\n\r\n' >&3
    read -r _ status _ <&3
    [[ $status == 200 ]]
    exit
fi

kind=own
[[ ${SOKMO_DEMO:-} != true ]] || kind=demo
# The first images made only demos and wrote no kind.
before=$(cat /data/kind 2>/dev/null || { [[ ! -e /data/key ]] || echo demo; })
if [[ -n $before && $before != "$kind" ]]; then
    if [[ $before == demo ]]; then
        echo 'The data in /data belongs to the demo. Start your own panel with another volume.' >&2
    else
        echo 'The data in /data belongs to a panel of your own. Start the demo without that volume.' >&2
    fi
    exit 64
fi
if [[ $kind == demo ]]; then
    # The example owner has no phone to confirm a sign-in with.
    export SOKMO_REQUIRE_TWO_FACTOR=false
elif ! mountpoint -q /data; then
    cat >&2 <<'EOF'
Your panel needs a place to keep its data. Start it with a volume:
  docker run -d --name sokmo -p 127.0.0.1:8000:8000 -v sokmo-data:/data <image>
Only want to look around? Start the demo with: -e SOKMO_DEMO=true
EOF
    exit 64
elif [[ $APP_URL == https://* && -z ${SOKMO_TRUSTED_PROXIES:-} ]]; then
    # The container has no HTTPS of its own, so a proxy is in front of it. One on this machine comes in through the
    # gateway of the container, which the kernel writes as eight hex digits from right to left.
    gateway=$(awk '$2 == "00000000" { print $3; exit }' /proc/net/route)
    [[ -z $gateway ]] || printf -v SOKMO_TRUSTED_PROXIES '%d.%d.%d.%d' \
        "0x${gateway:6:2}" "0x${gateway:4:2}" "0x${gateway:2:2}" "0x${gateway:0:2}"
    export SOKMO_TRUSTED_PROXIES=${SOKMO_TRUSTED_PROXIES:-}
fi

database='' step='' panel=()
# Bash answers a signal only between two commands, but at once while it waits for one in the background.
run() {
    "$@" &
    step=$!
    wait "$step"
    step=''
}
# shellcheck disable=SC2317,SC2329 # The trap below calls it.
# The panel first, so that the database has nobody left to wait for.
stop() {
    trap '' TERM INT
    if [[ -n $step ]] && kill -TERM "$step" 2>/dev/null; then
        (sleep 4 && kill -KILL "$step") 2>/dev/null &
        wait "$step" || true
    fi
    if ((${#panel[@]})) && kill -TERM "${panel[@]}" 2>/dev/null; then
        # An open page or a long job keeps the panel for longer than Docker waits. The next start picks up such a job.
        (sleep 4 && kill -KILL "${panel[@]}") 2>/dev/null &
        wait "${panel[@]}" || true
    fi
    if [[ -n $database ]] && kill -INT "$database" 2>/dev/null; then wait "$database" || true; fi
}
trap stop EXIT
trap 'exit 0' TERM INT

mkdir -p /data
echo "$kind" >/data/kind.new
mv /data/kind.new /data/kind
if [[ ! -s /data/key ]]; then
    if [[ $kind == own && -s $files/PG_VERSION ]]; then
        echo 'The file /data/key is missing. Without it nobody can read the keys of your servers. Put it back.' >&2
        exit 1
    fi
    (umask 077 && echo "base64:$(head -c 32 /dev/urandom | base64)" >/data/key.new)
    sync /data/key.new
    mv /data/key.new /data/key
fi
APP_KEY=$(</data/key)
export APP_KEY

if [[ ! -s $files/PG_VERSION ]]; then
    # In a folder beside it, because one that was cut off halfway looks like a database and never starts.
    rm -rf "$files" "$files.new"
    install -d -o postgres -g postgres -m 700 /data/postgresql "$files.new"
    run gosu postgres initdb -D "$files.new" --auth=peer --encoding=UTF8 --locale=C.UTF-8 >/dev/null
    mv "$files.new" "$files"
fi
install -d -o postgres -g postgres -m 755 /run/postgresql
options=(-c listen_addresses= -c shared_buffers=64MB -c log_checkpoints=off)
# The examples can be made again, so nothing waits for the disk. A process that is killed still loses nothing.
[[ $kind == own ]] || options+=(-c fsync=off -c full_page_writes=off)
gosu postgres postgres -D "$files" "${options[@]}" &
database=$!
until as_database pg_isready -q; do
    kill -0 "$database" || exit 1
    sleep 0.1
done

work() {
    gosu sokmo ./sokmo "$@" &
    panel+=("$!")
}
make_demo() {
    if [[ ! -e /data/ready ]]; then
        echo 'Making the examples. This takes a few seconds.'
        # Also after a first start that was cut off halfway.
        PGOPTIONS='-c client_min_messages=warning' as_database psql -q -d postgres \
            -c 'DROP DATABASE IF EXISTS sokmo' -c 'DROP ROLE IF EXISTS sokmo' \
            -c 'CREATE ROLE sokmo LOGIN' -c 'CREATE DATABASE sokmo OWNER sokmo'
        run gosu sokmo ./sokmo migrate --force --quiet
        run gosu sokmo ./sokmo db:seed --force --quiet demo_past
        touch /data/ready
    fi
    fresh
    while sleep 60; do fresh || echo 'The times of the examples were not moved.' >&2; done &
}
fresh() { as_panel psql -q -d sokmo -v ON_ERROR_STOP=1 -f demo/fresh.sql; }
has() { [[ $(as_database psql -d postgres -Atc "SELECT 1 FROM $1") == 1 ]]; }
make_own() {
    has "pg_roles WHERE rolname = 'sokmo'" || as_database psql -q -d postgres -c 'CREATE ROLE sokmo LOGIN'
    has "pg_database WHERE datname = 'sokmo'" ||
        as_database psql -q -d postgres -c 'CREATE DATABASE sokmo OWNER sokmo'
    # At each start, because the image may be newer than the data.
    run gosu sokmo ./sokmo migrate --force --quiet
    # The queues of the units in ops/install.sh.
    work queue:work --queue=high --concurrency=2 --sleep=1
    work queue:work --queue=maintenance --concurrency=4 --sleep=1
    work queue:work --queue=default,background --concurrency=8 --sleep=1
    work schedule:work
}
if [[ $kind == demo ]]; then make_demo; else make_own; fi
work serve --host 0.0.0.0 --port 8000

# Last, so that it is what a person sees.
welcome() {
    until "$0" check 2>/dev/null; do sleep 0.2; done
    local token=''
    [[ $kind == demo ]] || token=$(as_panel ./sokmo sokmo:setup-token)
    if [[ -n $token ]]; then
        echo "Sokmo is ready. Create your account within 24 hours: $APP_URL/login#setup=$token"
    else
        echo "Sokmo is ready. Open $APP_URL"
    fi
}
welcome &

# Whichever ends first. Nobody should look at half a panel.
wait -n "$database" "${panel[@]}" || true
echo 'A part of the panel or its database ended, so the container ends too.' >&2
exit 1
