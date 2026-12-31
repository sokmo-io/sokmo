#!/bin/bash
# Runs PostgreSQL and the panel in one container, and ends the container when one of them ends. With SOKMO_DEMO=true
# it is the demo, otherwise a panel of one's own that keeps its data in /data.
set -euo pipefail

as_database() { gosu postgres "$@"; }
as_panel() { gosu sokmo "$@"; }
refuse() {
    printf '%s\n' "$@" >&2
    exit 64
}

if [[ ${1:-} == check ]]; then
    exec 3<>/dev/tcp/127.0.0.1/8000
    printf 'GET /up HTTP/1.0\r\nHost: localhost\r\n\r\n' >&3
    read -r _ status _ <&3
    [[ $status == 200 ]]
    exit
fi

# Two containers with one volume would each make a key or a database. The lock ends with this container.
take_volume() {
    mkdir -p /data
    exec 9>/data/lock
    flock -n 9 || refuse 'Another container uses this volume. Stop it first.'
}
is_new() { [[ ! -e /data/kind && ! -e /data/key && ! -e /data/postgresql && ! -e /data/panel && ! -e /data/restoring ]]; }

case ${1:-} in
    copy)
        mountpoint -q /copy || refuse 'Say in which folder the copy goes, such as: -v /home/me:/copy'
        [[ $(cat /data/kind 2>/dev/null) == own ]] || refuse 'There is no panel of your own in this volume.'
        take_volume
        # The last part keeps the copies of two panels apart that are made in the same second.
        name=sokmo-$(date -u +%Y-%m-%d-%H%M%S)-$(od -An -N3 -tx1 /dev/urandom | tr -d ' ').tar.gz
        (umask 077 && tar -czf "/copy/$name.new" -C /data --exclude=./lock .)
        sync "/copy/$name.new"
        mv "/copy/$name.new" "/copy/$name"
        sync /copy
        echo "The copy is $name. Whoever has it can open your servers."
        exit
        ;;
    restore)
        file=/copy/${2:-}
        [[ -f $file ]] || refuse 'Name a copy that is in the folder, such as: restore sokmo-2027-01-31-120000-3fa9c1.tar.gz'
        take_volume
        is_new || refuse 'This volume has data already. Restore into a new one.'
        # A volume that was filled only halfway never starts.
        touch /data/restoring
        tar -xzf "$file" -C /data
        [[ $(cat /data/kind) == own ]] || refuse 'This is not a copy of a panel.'
        sync
        mv /data/restoring /data/restored
        sync /data
        echo 'The copy is back. Start the panel with this volume.'
        exit
        ;;
esac

# The words that the panel itself takes for yes and no, so that both mean the same.
case ${SOKMO_DEMO:-} in
    [Tt][Rr][Uu][Ee] | 1 | [Yy][Ee][Ss] | [Oo][Nn]) kind=demo SOKMO_DEMO=true ;;
    '' | [Ff][Aa][Ll][Ss][Ee] | 0 | [Nn][Oo] | [Oo][Ff][Ff]) kind=own SOKMO_DEMO=false ;;
    *) refuse 'SOKMO_DEMO is either true or false.' ;;
esac
export SOKMO_DEMO
if [[ $kind == demo ]]; then
    # The example owner has no phone to confirm a sign-in with.
    export SOKMO_REQUIRE_TWO_FACTOR=false
elif ! mountpoint -q /data; then
    refuse 'Your panel needs a place to keep its data. Start it with a volume:' \
        '  docker run -d --name sokmo -p 127.0.0.1:8000:8000 -v sokmo-data:/data <image>' \
        'Only want to look around? Start the demo with: -e SOKMO_DEMO=true'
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

take_volume
[[ ! -e /data/restoring ]] || refuse 'The copy was not put back completely. Restore it into a new volume.'

# Nothing that is there already is ever written over: only an empty volume gets a kind, a key and a database.
if [[ -e /data/kind ]]; then
    before=$(</data/kind)
elif [[ -e /data/ready ]]; then
    # The first images made only demos and wrote no kind.
    before=demo
elif ! is_new; then
    refuse 'Sokmo does not know the data in /data, so it changed nothing. Use another volume.'
else
    before=$kind
    echo "$kind" >/data/kind.new
    sync /data/kind.new
    mv /data/kind.new /data/kind
fi
case $before in
    "$kind") ;;
    demo) refuse 'The data in /data belongs to the demo. Start your own panel with another volume.' ;;
    own) refuse 'The data in /data belongs to a panel of your own. Start the demo without that volume.' ;;
    *) refuse 'The file /data/kind cannot be read, so Sokmo changed nothing. It says own or demo.' ;;
esac
# Not in the folder of the demo: its first images empty a database there without asking whose it is.
files=/data/postgresql/18
[[ $kind == demo ]] || files=/data/panel/18
if [[ -e $files && ! -s $files/PG_VERSION ]]; then
    refuse "The database in $files is not complete, so Sokmo changed nothing. Put your copy back."
fi
if [[ ! -s /data/key ]]; then
    [[ ! -e $files ]] ||
        refuse 'The file /data/key is missing. Without it nobody can read the keys of your servers. Put it back.'
    (umask 077 && echo "base64:$(head -c 32 /dev/urandom | base64)" >/data/key.new)
    sync /data/key.new
    mv /data/key.new /data/key
fi
APP_KEY=$(</data/key)
export APP_KEY

if [[ ! -e $files ]]; then
    # In a folder beside it, because one that was cut off halfway looks like a database and never starts.
    rm -rf "$files.new"
    install -d -o postgres -g postgres -m 700 "${files%/*}" "$files.new"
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
    # In a copy, work still waits or runs that ended long ago. No worker may go on with it, such as buy a server again.
    if [[ -e /data/restored ]]; then
        ended=$(as_panel ./sokmo sokmo:after-restore)
        [[ -z $ended ]] || echo "Work that was unfinished in the copy does not go on (${ended//$'\n'/, })."
        rm /data/restored
    fi
    # Empty when there is an account.
    token=$(as_panel ./sokmo sokmo:setup-token)
    # The queues of the units in ops/install.sh.
    work queue:work --queue=high --concurrency=2 --sleep=1
    work queue:work --queue=maintenance --concurrency=4 --sleep=1
    work queue:work --queue=default,background --concurrency=8 --sleep=1
    work schedule:work
}
token=''
if [[ $kind == demo ]]; then make_demo; else make_own; fi
work serve --host 0.0.0.0 --port 8000

# Last, so that it is what a person sees.
welcome() {
    until "$0" check 2>/dev/null; do sleep 0.2; done
    if [[ -n $token ]]; then
        echo "Sokmo is ready. Create your account within 24 hours: $APP_URL/login#setup=$token"
        echo 'The next start prints a new link, and this one ends.'
    else
        echo "Sokmo is ready. Open $APP_URL"
    fi
}
welcome &

# Whichever ends first. Nobody should look at half a panel.
wait -n "$database" "${panel[@]}" || true
echo 'A part of the panel or its database ended, so the container ends too.' >&2
exit 1
