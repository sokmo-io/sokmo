#!/usr/bin/env bash
# Proves on a real server that PostgreSQL waits for the network, and that Sokmo notices when it started
# before the private address of the server was there. It makes a database, takes an address away and
# restarts PostgreSQL, so run it only on a database server you can throw away. Needs root, Ubuntu 24.04
# or 26.04, no sites elsewhere, and the sokmo-agent to test at /usr/sbin/sokmo-agent.
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
here=10.199.8.1
app=10.199.8.2
password=OnlyAnExample0123456789abcdefghi
site='{"name":"address_1","owner":"address-owner","kind":"postgresql"}'
failures=0

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
[[ $(cat /var/lib/sokmo/role.json 2>/dev/null) == '"database"' ]] || { echo "This is no database server." >&2; exit 1; }
[[ $(cat /var/lib/sokmo/databases.json 2>/dev/null || echo '[]') == '[]' ]] || { echo "Sites use this server." >&2; exit 1; }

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
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
is() { [[ $1 == "$2" ]]; }
fails() { ! "$@"; }
listens() { has "$(ss -Hltn 'sport = :5432')" "$here:5432"; }
main_pid() { systemctl show -p MainPID --value "$unit"; }
remote() { printf '%s' "$1" | "$agent" db remote; }
grant() {
    remote "{\"operation\":\"grant\",\"site\":$site,\"password\":\"$password\",\"source\":\"$app\",\"address\":\"$here\",\"public\":false}"
}

unit=postgresql@$(pg_lsclusters --no-header | awk '$3 == 5432 { print $1; exit }')-main.service
clean() {
    remote "{\"operation\":\"revoke\",\"site\":$site,\"drop_database\":true,\"copies\":[]}" >/dev/null 2>&1 || true
    ip link delete sokmo-late 2>/dev/null || true
    if [[ -n ${before:-} ]]; then
        runuser -u postgres -- psql -qXp 5432 -d postgres -v addresses="$before" <<<"ALTER SYSTEM SET listen_addresses = :'addresses'" || true
        systemctl restart "$unit" || true
    fi
}
trap clean EXIT

echo "== The unit"
check "configure" "$agent" configure
check "every step worked: $("$agent" tuning status)" is "$("$agent" tuning status)" ''
check "PostgreSQL waits for the network" has "$(systemctl show -p After --value "$unit")" network-online.target
check "and asks for it" has "$(systemctl show -p Wants --value "$unit")" network-online.target
check "systemd finds nothing wrong" lacks "$(systemd-analyze verify "$unit" 2>&1)" cycle

echo "== A site on another server"
before=$(runuser -u postgres -- psql -XAtp 5432 -d postgres -c 'SHOW listen_addresses')
ip link add sokmo-late type dummy
ip link set sokmo-late up
ip address add "$here/24" dev sokmo-late
runuser -u postgres -- psql -qXp 5432 -d postgres -v addresses="$before,$here" <<<"ALTER SYSTEM SET listen_addresses = :'addresses'"
systemctl restart "$unit"
check "PostgreSQL listens on the address" listens
check "a database for a site elsewhere" grant
check "nothing waits" has "$("$agent" version)" postgres_restart_pending=false
check "nothing is out of reach" lacks "$("$agent" version)" database_unreachable

echo "== A start without the address"
ip address delete "$here/24" dev sokmo-late
check "PostgreSQL starts" systemctl restart "$unit"
check "without the address" fails listens
check "a restart would not help yet" has "$("$agent" version)" postgres_restart_pending=false
ip address add "$here/24" dev sokmo-late
pid=$(main_pid)
check "the address is back: it waits for a restart" has "$("$agent" version)" postgres_restart_pending=true
check "and says where nobody reaches it" has "$("$agent" version)" "database_unreachable=postgresql $here"
check "it does not restart by itself" is "$(main_pid)" "$pid"
check "a person restarts it" "$agent" postgres restart
check "it listens there again" listens
check "nothing waits any more" has "$("$agent" version)" postgres_restart_pending=false
check "and nothing is out of reach" lacks "$("$agent" version)" database_unreachable

echo
if ((failures)); then
    echo "$failures checks failed."
    exit 1
fi
echo "Every check passed."
