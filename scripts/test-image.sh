#!/usr/bin/env bash
# Starts the demo from an image as a visitor would, and looks at what matters:
#
#   [PORT=18851] bash scripts/test-image.sh <image>
#
# It opens without a sign-in, changes nothing, stops without harm, starts again, and does not stay up without its
# database. Needs Docker and curl.
set -euo pipefail

image=${1:?Usage: scripts/test-image.sh <image>}
name=''
port=${PORT:-18851}
address="http://localhost:$port"
trap '[[ -z $name ]] || docker rm --force --volumes "$name" >/dev/null' EXIT

fail() {
    echo "FAILED: $1" >&2
    docker logs --tail 40 "$name" >&2 || true
    exit 1
}
status() { curl --silent --max-time 5 --output /dev/null --write-out '%{http_code}' "$@" || true; }
until_open() {
    for _ in $(seq 120); do
        [[ $(status "$address/servers") == 200 ]] && return
        sleep 0.5
    done
    fail 'The demo did not open within a minute.'
}
state() { docker inspect --format "$1" "$name"; }
until_ended() {
    for _ in $(seq 20); do
        [[ $(state '{{.State.Running}}') == false ]] && return
        sleep 0.5
    done
    fail 'The container did not end.'
}

name=$(docker run --detach "$image")
until_ended
[[ $(state '{{.State.ExitCode}}') == 64 ]] || fail 'It did not ask for SOKMO_DEMO.'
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
