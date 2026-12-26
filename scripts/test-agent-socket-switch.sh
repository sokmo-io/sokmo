#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about the page Tuning: that a live Laravel site goes
# from the network to the socket of PostgreSQL and back without losing a request, that its web pages, its
# worker and `migrate:status` really come the new way and not the one in the cache, that an address that
# does not work is noticed and the old one comes back, and that a .env that somebody changed on the server
# stays. Every visit asks the database.
#
# It sends the commands that the panel sends, in the same order (src/actions/tuning.rs). What the panel
# does around them, such as one site after the other, is in tests/servers/tuning.rs.
#
# How to run it, on a server you can throw away: Ubuntu 24.04 or 26.04, set up by the panel for apps and
# databases, with no sites. It also needs what scripts/test-agent-php-sites.sh asks for in its first lines:
# the sokmo-agent to test at /usr/sbin/sokmo-agent after `sokmo-agent configure`, and the engine's example
# deploy_site at /usr/local/bin/sokmo-deploy-site. Copy test-agent-php-sites.sh and test-authority.sh
# beside this file.
#
#   test-agent-socket-switch.sh all [nginx]     every check, about 6 minutes
#   test-agent-socket-switch.sh clean [nginx]   remove what the checks made, after a run that was cut off:
#                                               only the sites acme and blog of this script, never another one
#
# Exit 0 and "Every check passed." is the proof. Keep the whole output: it has the numbers of requests.
set -Eeuo pipefail

here=$(cd "$(dirname "$0")" && pwd)
helpers=$here/test-agent-php-sites.sh
[[ -s $helpers ]] || { echo "Copy scripts/test-agent-php-sites.sh beside this file first." >&2; exit 1; }
# Everything before its own checks: check, same, has, fails, wait_for, spec, apply, deploy, load_start…
# shellcheck source=/dev/null
source <(sed '/^all() {$/,$d' "$helpers") "${2:-caddy}"
here=$(cd "$(dirname "$0")" && pwd)
: "${agent:?}" "${work:?}" "${deployer:?}" "${artifacts:?}"
failures=0
lost=''
password=OnlyAnExample0123456789abcdefghi
nowhere=/var/run/no-such-folder

# The helpers clean the numbers 1 to 9, whoever made them. This removes only what this script noted before it
# made it, and only while the site there still is the one of this script.
made=$work/socket-switch
is_ours() { # <site>
    [[ -e $made/$1 ]] && grep -qs "\"$(name "$1")\.internal\"" "/var/lib/sokmo/sites/$1.json" "/var/lib/sokmo/sites/$1.creating"
}
remove() { "$agent" site remove "$1" --drop-database <<<'{"copies":[]}' >/dev/null 2>&1; }
clean() {
    local id left=''
    if [[ ! -d $made ]]; then
        echo "There is nothing of this script here."
        return
    fi
    for id in 2 1; do
        if is_ours "$id"; then remove "$id" || true; fi
        if is_ours "$id"; then left+=" $(name "$id")"; fi
    done
    if [[ -e $artifacts ]]; then stop_artifacts; fi
    if [[ -n $left ]]; then
        echo "Could not remove$left. Run clean again." >&2
        return 1
    fi
    rm -rf "$work"
}

network() { echo "postgres://$(name "$1")_db:$password@127.0.0.1:5432/$(name "$1")_db"; } # <site>
over_socket() { echo "$(network "$1")?host=${2:-/var/run/postgresql}"; }                   # <site> [folder]
environment() { # <site> <address>: as the panel writes it for a site with PHP and its own PostgreSQL
    cat <<ENV
APP_ENV=production
APP_NAME=Proof
APP_KEY=
LOG_CHANNEL=stderr
SESSION_DRIVER=array
CACHE_STORE=file
DATABASE_URL=$2
DB_CONNECTION=pgsql
DB_URL="\${DATABASE_URL}"
QUEUE_CONNECTION=database
ENV
}
# The visitors of the helpers ask /who. Here it opens the database and says how it came.
asks_the_database() {
    cat >>routes/web.php <<'PHP'
Route::any('/who', fn () => Illuminate\Support\Facades\DB::selectOne(
    "SELECT current_user || ' ' || coalesce(host(inet_client_addr()), 'socket') AS way"
)->way)->withoutMiddleware($free);
PHP
}

# What the panel sends, step by step

signs_in() { # <site> <host>: as the Linux user of the site, before anything is written
    local db
    db=$(name "$1")_db
    [[ $(as "$1" env PGPASSWORD="$password" psql -XAtqw -h "$2" -p 5432 -U "$db" -d "$db" -c 'SELECT 1' 2>/dev/null) == 1 ]]
}
write() { environment "$1" "$2" >"$work/env" && engine write-env "$1" <"$work/env"; } # <site> <address>
replace() { # <site> <old address> <new address>: only over the .env that the panel knows
    environment "$1" "$2" >"$work/old" && chmod 644 "$work/old" && environment "$1" "$3" >"$work/env" &&
        engine replace-env "$1" "$work/old" <"$work/env"
}
env_file() { echo "$(base "$1")/shared/.env"; } # <site>
bring_into_use() { # <site>
    "$agent" site release "$1" current optimize </dev/null &&
        "$agent" unit "$1" reload web </dev/null &&
        "$agent" unit "$1" restart workers </dev/null
}
opens() { # <site>
    (cd / && runuser -u sokmo -- sudo -n -u "$(owner_of "$1")" /usr/bin/dash -c \
        "set -eu; cd $(base "$1")/current; exec php$(version_of "$1") artisan migrate:status </dev/null")
}
turn() { write "$1" "$2" && bring_into_use "$1" && wait_for 30 up "$1" && opens "$1"; } # <site> <address>

# How it comes

who() { get "$1" /who; }
comes() { [[ $(who "$1") == "$(name "$1")_db $2" ]]; } # <site> <socket or 127.0.0.1>
connections() {                                        # <site> <over the network: true or false>
    runuser -u postgres -- psql -XAtqw -p 5432 -c \
        "SELECT count(*) FROM pg_stat_activity WHERE usename = '$(name "$1")_db' AND (client_addr IS NOT NULL) = $2"
}
only_comes() { # <site> <over the network: true or false>: the worker keeps its connection open
    local other=true
    if [[ $2 == true ]]; then other=false; fi
    [[ $(connections "$1" "$2") -gt 0 && $(connections "$1" "$other") == 0 ]]
}

all() {
    local id before
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
    [[ -S /var/run/postgresql/.s.PGSQL.5432 ]] || { echo "This server has no PostgreSQL on port 5432." >&2; exit 1; }
    if [[ -e $work || -e $artifacts ]]; then
        echo "An earlier run left $work or $artifacts. Run the clean of the script that made it first." >&2
        exit 1
    fi
    exec 3>&1
    mkdir -p "$made"
    trap clean EXIT

    echo "== Two Laravel sites that come over the network, as before"
    for id in 8.4 8.5; do
        same "PHP $id is installed" "$(job install "$id" | field state)" succeeded
    done
    make_app
    serve_artifacts
    pack aaaaaaa asks_the_database
    for id in 1 2; do
        touch "$made/$id"
        check "$(name "$id") is applied" apply "$id" "$(version_of "$id")"
        check "its database has a password" \
            "$agent" db create "$id" < <(printf '{"password":"%s"}' "$password")
        check "its environment is saved" write "$id" "$(network "$id")"
        check "$(name "$id") is deployed" deploy "$id" aaaaaaa
        check "$(name "$id") answers" wait_for 30 up "$id"
        same "and comes over the network" "$(who "$id")" "$(name "$id")_db 127.0.0.1"
    done
    check "the worker too" wait_for 30 only_comes 1 true

    echo "== The new address is not in use before the cache is written again"
    check "PostgreSQL lets acme in over the socket" signs_in 1 /var/run/postgresql
    check "the new address is written" write 1 "$(over_socket 1)"
    same "the site still comes the old way" "$(who 1)" 'acme_db 127.0.0.1'
    check "the old address is written again" write 1 "$(network 1)"

    echo "== A .env that somebody changed on the server"
    before=$(sha256sum "$(env_file 1)")
    check "it takes the new address over the one that the panel knows" \
        replace 1 "$(network 1)" "$(over_socket 1)"
    check "the app key of the server is still there" grep -q '^APP_KEY=base64:' "$(env_file 1)"
    check "and the old address over the new one" replace 1 "$(over_socket 1)" "$(network 1)"
    same "the file is as it was" "$(sha256sum "$(env_file 1)")" "$before"
    echo 'MAIL_HOST=own.example.com' >>"$(env_file 1)"
    before=$(sha256sum "$(env_file 1)")
    check "with a line more, nothing is written" fails replace 1 "$(network 1)" "$(over_socket 1)"
    same "and the line stays" "$(sha256sum "$(env_file 1)")" "$before"
    check "the panel's own is written again" write 1 "$(network 1)"

    echo "== The switch, while people visit"
    under_load "acme gets the new address and answers" turn 1 "$(over_socket 1)"
    same "its pages come over the socket" "$(who 1)" 'acme_db socket'
    check "its worker too, and nothing over the network" wait_for 30 only_comes 1 false
    same "blog is as it was" "$(who 2)" 'blog_db 127.0.0.1'

    echo "== The way back, while people visit"
    check "PostgreSQL takes the password over the network" signs_in 1 127.0.0.1
    under_load "acme gets its old address and answers" turn 1 "$(network 1)"
    same "its pages come over the network" "$(who 1)" 'acme_db 127.0.0.1'
    check "its worker too" wait_for 30 only_comes 1 true

    echo "== An address that does not work"
    load_start
    sleep 1
    check "it is written" write 1 "$(over_socket 1 "$nowhere")"
    check "the app takes it" bring_into_use 1
    check "/up answers all the same, so it does not prove the database" wait_for 30 up 1
    check "but migrate:status notices" fails opens 1
    check "the old address comes back, and the app works with it" turn 1 "$(network 1)"
    sleep 1
    load_stop
    echo "       $lost requests failed until the old address was back"
    same "acme comes the old way" "$(who 1)" 'acme_db 127.0.0.1'
    check "its worker too" wait_for 30 only_comes 1 true

    trap - EXIT
    check "everything of the checks goes" clean
    echo "== At the end"
    same "no database is left" \
        "$(runuser -u postgres -- psql -XAtqw -p 5432 -c "SELECT count(*) FROM pg_database WHERE datname IN ('acme_db', 'blog_db')")" 0
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all) all ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
