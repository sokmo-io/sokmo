#!/usr/bin/env bash
# Starts the demo and a panel of one's own from an image, as a person would, and looks at what matters:
#
#   [PORT=18851] bash scripts/test-image.sh <image>
#
# The demo opens without a sign-in, changes nothing, stops without harm, starts again, and does not stay up without its
# database. A panel of one's own keeps its data when its container is removed. Needs Docker and curl.
set -euo pipefail

image=${1:?Usage: scripts/test-image.sh <image>}
name=''
port=${PORT:-18851}
address="http://localhost:$port"
data=sokmo-test-$$
clean() {
    [[ -z $name ]] || docker rm --force --volumes "$name" >/dev/null
    docker volume rm --force "$data" >/dev/null
}
trap clean EXIT

fail() {
    echo "FAILED: $1" >&2
    docker logs --tail 40 "$name" >&2 || true
    exit 1
}
status() { curl --silent --max-time 5 --output /dev/null --write-out '%{http_code}' "$@" || true; }
state() { docker inspect --format "$1" "$name"; }
until_open() {
    for _ in $(seq 120); do
        [[ $(status "$address/servers") == 200 ]] && return
        [[ $(state '{{.State.Running}}') == true ]] || fail 'It ended while it started.'
        sleep 0.5
    done
    fail 'The demo did not open within a minute.'
}
until_ended() {
    for _ in $(seq 20); do
        [[ $(state '{{.State.Running}}') == false ]] && return
        sleep 0.5
    done
    fail 'The container did not end.'
}

name=$(docker run --detach "$image")
until_ended
[[ $(state '{{.State.ExitCode}}') == 64 ]] || fail 'It did not ask for a volume.'
docker rm --volumes "$name" >/dev/null
name=''

name=$(docker run --detach --publish "127.0.0.1:$port:8000" --env APP_URL="$address" --env SOKMO_DEMO=true \
    "$image")
until_open
[[ $(curl --silent --max-time 5 "$address/servers") == *sg-prod-1* ]] || fail 'The example servers are missing.'
[[ $(curl --silent --max-time 5 --request POST --header 'Accept: application/json' --header 'Sec-Fetch-Site: same-origin' \
    "$address/servers") == *'off in the demo'* ]] ||
    fail 'A change was not refused.'
for _ in $(seq 20); do [[ $(state '{{.State.Health.Status}}') == healthy ]] && break; sleep 1; done
[[ $(state '{{.State.Health.Status}}') == healthy ]] || fail 'Docker does not see that the panel answers.'
[[ $(docker exec "$name" ps -o user= -C sokmo) == sokmo ]] || fail 'The panel does not run as its own user.'
echo 'ok  opens, refuses changes, is healthy'

docker stop "$name" >/dev/null
[[ $(state '{{.State.ExitCode}}') == 0 ]] || fail 'It did not stop by itself.'
[[ $(docker logs "$name" 2>&1) == *'database system is shut down'* ]] || fail 'PostgreSQL was cut off.'
docker start "$name" >/dev/null
until_open
if [[ $(docker logs "$name" 2>&1) == *'not properly shut down'* ]]; then fail 'PostgreSQL had to repair itself.'; fi
echo 'ok  stops and starts again'

docker exec "$name" pkill -KILL -o -x postgres
until_ended
[[ $(state '{{.State.ExitCode}}') == 1 ]] || fail 'It did not say that its database ended.'
echo 'ok  ends when the database ends'
docker rm --volumes "$name" >/dev/null
name=''

own() {
    name=$(docker run --detach --publish "127.0.0.1:$port:8000" --env APP_URL="$1" --volume "$data:/data" "$image")
    for _ in $(seq 120); do
        [[ $(docker logs "$name" 2>&1) == *'Sokmo is ready'* ]] && return
        [[ $(state '{{.State.Running}}') == true ]] || fail 'It ended while it started.'
        sleep 0.5
    done
    fail 'The panel did not open within a minute.'
}
sql() { docker exec "$name" gosu sokmo psql -d sokmo -Atc "$1"; }
own "$address"
[[ $(docker logs "$name" 2>&1) == *"$address/login#setup="* ]] || fail 'It did not show the link for the first account.'
[[ $(status "$address/servers") == 302 ]] || fail 'It opened without a sign-in.'
[[ $(sql 'SELECT count(*) FROM servers') == 0 ]] || fail 'It has example servers.'
[[ $(docker exec "$name" pgrep -c -f 'sokmo (queue|schedule):work') == 4 ]] || fail 'A worker or the scheduler is missing.'
sql 'CREATE TABLE kept (id int)' >/dev/null
docker stop "$name" >/dev/null
docker rm "$name" >/dev/null
own https://panel.example.com
[[ $(sql 'SELECT count(*) FROM kept') == 0 ]] || fail 'The data is gone.'
[[ $(curl --silent --max-time 5 --output /dev/null --write-out '%{redirect_url}' --header 'Host: panel.example.com' \
    --header 'X-Forwarded-Proto: https' "$address/servers") == https://panel.example.com/* ]] ||
    fail 'It does not believe the proxy on this machine.'
docker rm --force "$name" >/dev/null
name=$(docker run --detach --env SOKMO_DEMO=true --volume "$data:/data" "$image")
until_ended
[[ $(state '{{.State.ExitCode}}') == 64 ]] || fail 'The demo took the data of a panel.'
echo 'ok  keeps the data of a panel of one'"'"'s own'
