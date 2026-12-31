#!/bin/sh
set -eu
export LC_ALL=C
user=$1
role=$2
uid=$3
since=$4
database=$5
shift 5
web=$1
if [ -z "$uid" ]; then uid=$(id -u "$user"); fi

for unit do
    systemctl show -p Id,ActiveState,SubState,Result,NRestarts,ExecMainStatus -- "$unit"
    echo
done
echo '[memory]'
awk '/^(MemAvailable|MemTotal|SwapTotal|SwapFree):/ {print $1, $2}' /proc/meminfo
slice=/sys/fs/cgroup/sokmo.slice/sokmo-sites.slice
for group in "$slice" "$slice/$web"; do
    count=$(awk '$1 == "oom_kill" {print $2}' "$group/memory.events" 2>/dev/null || true)
    echo "oom_kill: ${count:-0}"
done

if [ "$database" = no-postgresql ]; then
    printf '[postgres]\nelsewhere\n'
    data=/
elif [ "$database" = postgresql ]; then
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
        # Without the processes of PostgreSQL itself and this question. PostgreSQL 15 has no reserved_connections.
        printf '%s\n' "SELECT current_setting('max_connections'), count(*) FILTER (WHERE backend_type = 'client backend' AND pid <> pg_backend_pid()), count(*) FILTER (WHERE usename = :'role'), current_setting('superuser_reserved_connections')::int + COALESCE(current_setting('reserved_connections', true)::int, 0) FROM pg_stat_activity;" |
            runuser -u postgres -- /usr/bin/psql -XAtq -v ON_ERROR_STOP=1 -v "role=$role" -p 5432 -d postgres || true
    fi
else
    client=mysql
    case "$database" in mariadb*) client=mariadb ;; esac
    echo "[$client]"
    data=/
    state=elsewhere
    if [ "$database" = "$client" ]; then
        data=/var/lib/mysql
        state=$(systemctl is-active "$client.service" || true)
    fi
    echo "$state"
    if [ "$state" = active ]; then
        printf '%s\n' "SELECT CONCAT_WS('|', @@max_connections, COUNT(*) - 1, COALESCE(SUM(user = '$role'), 0)) FROM information_schema.processlist WHERE user NOT IN ('event_scheduler', 'system user');" |
            timeout 5 "/usr/bin/$client" --no-defaults --protocol=socket --user=root --batch --skip-column-names || true
    fi
fi

echo '[disks]'
df -B1 --output=avail,pcent,target -- / /home "$data" || true
# A disk can have space and no free place for one more file. Some file systems have no such limit and say 0 of 0.
echo '[files]'
df --output=itotal,iavail,target -- / /home "$data" || true

# Keep untrusted messages last so they cannot supply another measurement.
echo '[journal]'
set -- --no-pager -q -o cat -n 40 "_UID=$uid" "_SYSTEMD_UNIT=$web"
if [ -n "$since" ]; then set -- "--since=@$since" "$@"; fi
journalctl "$@" | tail -n 40
