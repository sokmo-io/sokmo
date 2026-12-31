#!/bin/bash
# Runs PostgreSQL and the panel in one container, and ends the container when one of them ends.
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

if [[ ${SOKMO_DEMO:-} != true ]]; then
    echo 'This image shows the demo. Start it with: -e SOKMO_DEMO=true' >&2
    exit 64
fi
# The example owner has no phone to confirm a sign-in with.
export SOKMO_REQUIRE_TWO_FACTOR=false

database='' panel=''
# shellcheck disable=SC2329 # The trap below calls it.
# The panel first, so that the database has nobody left to wait for.
stop() {
    trap '' TERM INT
    if [[ -n $panel ]] && kill -TERM "$panel" 2>/dev/null; then
        # A page that is open keeps the panel for longer than Docker waits.
        (sleep 4 && kill -KILL "$panel") 2>/dev/null &
        wait "$panel" || true
    fi
    if [[ -n $database ]] && kill -INT "$database" 2>/dev/null; then wait "$database" || true; fi
}
trap stop EXIT
trap 'exit 0' TERM INT

if [[ ! -s $files/PG_VERSION ]]; then
    install -d -o postgres -g postgres -m 700 /data/postgresql "$files"
    as_database initdb -D "$files" --auth=peer --encoding=UTF8 --locale=C.UTF-8 >/dev/null
fi
install -d -o postgres -g postgres -m 755 /run/postgresql
# The examples can be made again, so nothing waits for the disk. A process that is killed still loses nothing.
gosu postgres postgres -D "$files" -c listen_addresses= -c shared_buffers=64MB -c log_checkpoints=off \
    -c fsync=off -c full_page_writes=off -c synchronous_commit=off &
database=$!
until as_database pg_isready -q; do
    kill -0 "$database" || exit 1
    sleep 0.1
done

if [[ ! -s /data/key ]]; then
    (umask 077 && echo "base64:$(head -c 32 /dev/urandom | base64)" >/data/key.new && mv /data/key.new /data/key)
fi
APP_KEY=$(</data/key)
export APP_KEY

if [[ ! -e /data/ready ]]; then
    echo 'Making the examples. This takes a few seconds.'
    # Also after a first start that was cut off halfway.
    as_database psql -q -d postgres -c 'DROP DATABASE IF EXISTS sokmo' -c 'DROP ROLE IF EXISTS sokmo' \
        -c 'CREATE ROLE sokmo LOGIN' -c 'CREATE DATABASE sokmo OWNER sokmo' 2>/dev/null
    as_panel ./sokmo migrate --force --quiet
    as_panel ./sokmo db:seed --force --quiet demo_past
    touch /data/ready
fi

fresh() { as_panel psql -q -d sokmo -v ON_ERROR_STOP=1 -f demo/fresh.sql; }
fresh
while sleep 60; do fresh || echo 'The times of the examples were not moved.' >&2; done &

gosu sokmo ./sokmo serve --host 0.0.0.0 --port 8000 &
panel=$!
# Last, so that it is what a person sees.
(until "$0" check 2>/dev/null; do sleep 0.2; done && echo "Sokmo is ready. Open $APP_URL") &

# Whichever ends first. Nobody should look at half a panel.
wait -n "$database" "$panel" || true
echo 'The panel or its database ended, so the container ends too.' >&2
exit 1
