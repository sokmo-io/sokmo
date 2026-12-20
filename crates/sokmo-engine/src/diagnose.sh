#!/bin/sh
set -eu
export LC_ALL=C
role=$1
uid=$2
since=$3
shift 3
web=$1
if [ -z "$uid" ]; then uid=$(id -u "$role"); fi

for unit do
    properties=$(systemctl show -p Id,ActiveState,SubState,Result,NRestarts,ExecMainStatus -- "$unit")
    printf '%s\n' "$properties"
    # A failed restart can leave an older process and its restart counter in place.
    if [ -n "$since" ] && printf '%s\n' "$properties" | grep -q '^NRestarts=[1-9]'; then
        started=$(systemctl show -p ExecMainStartTimestamp --value -- "$unit" || true)
        if [ -n "$started" ] && seconds=$(date -d "$started" +%s 2>/dev/null); then
            if [ "$seconds" -lt "$since" ]; then echo 'RestartedSince=false'; fi
        fi
    fi
    echo
done
echo '[memory]'
awk '/^(MemAvailable|MemTotal|SwapTotal|SwapFree):/ {print $1, $2}' /proc/meminfo
slice=/sys/fs/cgroup/sokmo.slice/sokmo-sites.slice
for group in "$slice" "$slice/$web"; do
    count=$(awk '$1 == "oom_kill" {print $2}' "$group/memory.events" 2>/dev/null || true)
    echo "oom_kill: ${count:-0}"
done

echo '[postgres]'
# The umbrella service can stay active when the main cluster has stopped.
cluster=$(pg_lsclusters --no-header | awk '$2=="main" && $3==5432 && $5=="postgres" {print $1, $6; exit}')
service=postgresql.service
data=/var/lib/postgresql
if [ -n "$cluster" ]; then
    service="postgresql@${cluster%% *}-main.service"
    data=${cluster#* }
fi
state=$(systemctl is-active "$service" || true)
echo "$state"
if [ "$state" = active ]; then
    printf '%s\n' "SELECT current_setting('max_connections'), count(*), count(*) FILTER (WHERE usename = :'role') FROM pg_stat_activity;" |
        runuser -u postgres -- /usr/bin/psql -XAtq -v ON_ERROR_STOP=1 -v "role=$role" -p 5432 -d postgres || true
fi

echo '[disks]'
df -B1 --output=avail,pcent,target -- / /home "$data" || true

# Keep untrusted messages last so they cannot supply another measurement.
echo '[journal]'
set -- --no-pager -q -o cat -n 40 "_UID=$uid" "_SYSTEMD_UNIT=$web"
if [ -n "$since" ]; then set -- "--since=@$since" "$@"; fi
journalctl "$@" | tail -n 40
