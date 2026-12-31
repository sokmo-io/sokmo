#!/usr/bin/env bash
# Sokmo provision step 1/8: connect.
# Checks that this server can be provisioned and prints what it is. Changes nothing.
#
# Input:  SOKMO_WEB_SERVER     optional; caddy (default) or nginx
#         SOKMO_POSTGRES_VERSION  optional; 15 and 16 need a newer agent than the others
#         SOKMO_WITHOUT_AGENT  optional; 1 on the panel's own server, which gets no agent
#         SOKMO_AGREED_PROGRAMS  optional; names of programs that run here already and that a person has
#                              seen in the panel. With any other one the setup does not begin,
#                              and the message names all of them
#         SOKMO_AGREED_KEYS    optional; fingerprints of agent keys that may be on this server: the one of an
#                              earlier Sokmo that a person agreed to replace, and the panel's own. With any other
#                              one the setup does not begin
# Run as root: ssh root@<ip> 'bash -s' < 01-connect.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 server not supported (rerunning will not help)
#             3 check failed · 75 temporary failure, such as no network (rerun later)
set -Eeuo pipefail
umask 022

info() { printf '[info] %s\n' "$*"; }
ok() { printf '[ok] %s\n' "$*"; }
warn() { printf '[warn] %s\n' "$*"; }
fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] 01-connect: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

# BEGIN CONNECT CHECKS
# Also embedded in the panel's connect script. Keep this block POSIX sh.
# BEGIN UBUNTU CHECK
check_ubuntu() {
    unset ID VERSION_ID VERSION_CODENAME PRETTY_NAME
    if [ -r /etc/os-release ]; then
        # shellcheck source=/dev/null
        . /etc/os-release
    fi
    os_name=${PRETTY_NAME:-${ID:-an unknown OS}${VERSION_ID:+ $VERSION_ID}}
    case "${ID:-}:${VERSION_ID:-}" in
        ubuntu:24.04|ubuntu:26.04) return 0 ;;
    esac
    printf '[err] Sokmo supports Ubuntu 24.04 and 26.04 LTS. This server runs %s.\n' "$os_name" >&2
    return 2
}
# END UBUNTU CHECK

apt_mirrors() {
    for file in /etc/apt/sources.list.d/ubuntu.sources /etc/apt/sources.list; do
        if [ -r "$file" ]; then
            cat "$file"
            printf '\n\n'
        fi
    done | awk -v codename="$VERSION_CODENAME" '
        function emit(uri, suite) {
            if (suite != codename && (index(suite, codename "-") != 1 || suite !~ /^[a-z0-9-]+$/)) return
            if (uri !~ /^https?:\/\//) return
            sub(/\/+$/, "", uri)
            if (!seen[uri,suite]++) print uri, suite
        }
        function finish(    i,j) {
            if (!disabled) for (i=1; i<=n; i++)
                for (j=1; j<=m; j++) emit(uris[i], suites[j])
            n=m=disabled=continuation=0
        }
        /^[[:space:]]*#/ { next }
        /^[[:space:]]*$/ { finish(); next }
        {
            sub(/#.*/, "")
            if ($0 !~ /^[[:space:]]/) continuation=0
            if ($1=="deb" || $1=="deb-src") {
                for (i=2; i<=NF; i++) if ($i ~ /^https?:\/\//) { emit($i, $(i+1)); break }
            } else if (tolower($1)=="enabled:") {
                disabled=(tolower($2) ~ /^(no|false|0)$/)
            } else {
                field=continuation ? continuation : tolower($1)
                for (i=continuation ? 1 : 2; i<=NF; i++) {
                    if (field=="uris:") uris[++n]=$i
                    if (field=="suites:") suites[++m]=$i
                }
                continuation=field
            }
        }
        END { finish() }
    '
}

fetch_release() {
    if command -v curl >/dev/null; then
        curl -q -gfsL --max-time 10 --proto '=http,https' -o /dev/null "$1"
    else
        # Step 2 installs curl on minimal images.
        timeout 10 wget -q -t 1 -O /dev/null "$1"
    fi
}

check_apt_mirrors() {
    failed_mirrors=
    case "${VERSION_CODENAME:-}" in
        '' | *[!a-z]*)
            echo '[fail] Missing or invalid VERSION_CODENAME in /etc/os-release.'
            return 1 ;;
    esac
    uris=$(apt_mirrors)
    if [ -z "$uris" ]; then
        echo '[fail] No HTTP or HTTPS Ubuntu mirrors configured for apt.'
        return 1
    fi
    if ! command -v curl >/dev/null && ! command -v wget >/dev/null; then
        echo '[fail] Install curl or wget to check the Ubuntu mirrors.'
        return 1
    fi
    while read -r uri suite; do
        if ! fetch_release "$uri/dists/$suite/Release"; then
            # Omit credentials and query strings from logs and the JSON report.
            mirror=$(printf '%s\n' "$uri" | sed -E 's|^(https?://)[^/]*@|\1|; s/[?#].*//; s/[[:cntrl:]"\\]//g')
            printf '[fail] Cannot reach apt mirror %s (dists/%s/Release).\n' "$mirror" "$suite"
            case "$failed_mirrors" in
                *\""$mirror"\"*) ;;
                *) failed_mirrors="$failed_mirrors${failed_mirrors:+,}\"$mirror\"" ;;
            esac
        fi
    done <<MIRRORS
$uris
MIRRORS
    [ -z "$failed_mirrors" ]
}

# Agents before 0.15.0 know only Caddy. Step 8 installs the agent, which is too late to find out.
# Sets agent_offer to ok, too_old or unreachable. The package itself is checked in step 8.
check_agent_offer() {
    index=https://apt.sokmo.io/dists/stable/main/binary-amd64/Packages
    if command -v curl >/dev/null; then
        packages=$(curl -q -gfsS --max-time 15 --proto '=https' "$index") || packages=
    else
        packages=$(timeout 15 wget -q -t 1 -O - "$index") || packages=
    fi
    agent_offer=$(printf '%s\n' "$packages" | awk '
        $1 == "Package:" { agent = $2 == "sokmo-agent" }
        agent && $1 == "Version:" && $2 ~ /^[0-9]+\.[0-9]+\.[0-9]+$/ {
            seen = 1
            split($2, n, ".")
            if (n[1] * 1000000 + n[2] * 1000 + n[3] >= 15000) ok = 1
        }
        END { print ok ? "ok" : seen ? "too_old" : "unreachable" }')
    [ "$agent_offer" = ok ]
}

# Who serves the network here, one on a line: "port", the program and a port that others can reach. PostgreSQL needs
# port 5432 also when only this server reaches it, so that one is a "local" line.
open_ports() {
    # `ss` can end with 0 when it could not ask, and then it says only why.
    sockets=$(ss -Hltnp 2>&1) || return 1
    case "$sockets" in '' | *LISTEN*) ;; *) return 1 ;; esac
    printf '%s\n' "$sockets" | awk '
        {
            port = $4
            sub(/.*:/, "", port)
            if ($1 != "LISTEN" || port !~ /^[0-9]+$/) next
            reach = $4 ~ /^(127\.|\[::1\]|\[::ffff:127\.)/ ? "local" : "port"
            if (reach == "local" && port != 5432) next
            name = "unknown"
            if (match($0, /users:\(\("[^"]+"/)) {
                name = substr($0, RSTART + 9, RLENGTH - 10)
                gsub(/[^A-Za-z0-9._-]/, "", name)
            }
            if (name != "") print reach, name, port
        }' | sort -u
}

# Programs that were here before Sokmo and that a setup could disturb, one on a line: the name, "web",
# "database" or "other", "running" or "stopped", the ports that others can reach, or "-", and 5432 when it has that one
# for this server only. What Sokmo set up itself in an earlier run is left out.
# Returns 1 with a sentence when the server did not answer: that is not the same as an empty one.
find_programs() {
    open=$(open_ports) || {
        echo 'Sokmo could not see which programs have an open port here. See why with: ss -ltnp'
        return 1
    }
    line_end='
'
    processes=$(ps -eo comm= 2>/dev/null) || {
        echo 'Sokmo could not see which programs run here. See why with: ps -e'
        return 1
    }
    processes="$line_end$processes$line_end"
    # 1 is "no such package".
    packages=$(dpkg-query -W -f='${db:Status-Status} ${Package}\n' 'postgresql-*' 2>/dev/null) || [ $? = 1 ] || {
        echo "Sokmo could not read the list of installed packages. See why with: dpkg --audit"
        return 1
    }
    packages=$(printf '%s\n' "$packages" | grep -E ' postgresql-[0-9]+$' | grep -vE '^(not-installed|config-files) ' || :)
    {
        for program in nginx:web:nginx apache2:web:apache2 caddy:web:caddy \
            mysql:database:mysqld mariadb:database:mariadbd postgresql:database:postgres; do
            name=${program%%:*}
            process=${program##*:}
            kind=${program#*:}
            kind=${kind%:*}
            by_sokmo=''
            state=''
            case "$processes" in
                *"$line_end$process$line_end"*) state=running ;;
                *)
                    if [ "$name" = postgresql ] &&
                        { [ -n "$packages" ] || ls /etc/postgresql/*/*/postgresql.conf >/dev/null 2>&1; }; then
                        state=stopped
                    fi ;;
            esac
            case "$name" in
                nginx) by_sokmo='/etc/nginx/nginx.conf /etc/apt/sources.list.d/nginx.list' ;;
                caddy) by_sokmo='/etc/caddy/Caddyfile /etc/apt/sources.list.d/caddy-stable.list' ;;
                mysql) by_sokmo=/etc/apt/sources.list.d/sokmo-mysql.sources ;;
                postgresql) by_sokmo=/etc/apt/sources.list.d/pgdg.sources ;;
            esac
            # With -q one of two files is enough. Two are named here, so they are not quoted.
            # shellcheck disable=SC2086
            if [ -n "$by_sokmo" ] &&
                grep -q '^# Managed by \(Sokmo\|the sokmo-agent package\)\.' $by_sokmo 2>/dev/null; then
                printf 'skip %s\n' "$process"
            # The other sign of step 5, for a server whose package source is gone.
            elif [ "$name" = postgresql ] && grep -Eqs '^[[:space:]]*sokmo[[:space:]]+postgres[[:space:]]+postgres' \
                /etc/postgresql/*/*/pg_ident.conf; then
                printf 'skip %s\n' "$process"
            elif [ -n "$state" ]; then
                printf 'program %s %s %s %s\n' "$name" "$kind" "$state" "$process"
            fi
        done
        printf '%s\n' "$open"
    } | awk '
        # Every Ubuntu server can have these, and a setup does not disturb them.
        BEGIN {
            n = split("sshd sshd-session systemd systemd-resolve systemd-network init rpcbind chronyd ntpd " \
                "snmpd tailscaled sokmo-agent", known, " ")
            for (i = 1; i <= n; i++) skip[known[i]] = 1
        }
        $1 == "skip" { skip[$2] = 1; next }
        $1 == "program" { order[++count] = $5; line[$5] = $2 " " $3 " " $4; next }
        # A PostgreSQL that runs has its line from above.
        skip[$2] || $1 !~ /^(port|local)$/ || ($1 == "local" && $2 == "postgres") { next }
        {
            if (!($2 in line)) { order[++count] = $2; line[$2] = $2 " other running" }
            if ($1 == "local") { inside[$2] = " " $3; next }
            if (!seen[$2, $3]++ && ++many[$2] <= 20) ports[$2] = ports[$2] (ports[$2] == "" ? "" : ",") $3
        }
        END {
            for (i = 1; i <= count && i <= 20; i++) {
                name = order[i]
                print line[name], (ports[name] == "" ? "-" : ports[name]) inside[name]
            }
        }'
}

# The key that lets a Sokmo panel manage this server, when an earlier setup left one: its fingerprint, the ID of the
# server it was made for, the role, the web server and the number of sites, with "-" for what is not known. Says nothing
# without a key, and returns 1 with a sentence when there is one that it cannot read. Only the public half is here.
find_old_agent() {
    old_key=/etc/ssh/sokmo/authorized_keys/sokmo
    if [ ! -e "$old_key" ] && [ ! -L "$old_key" ]; then return 0; fi
    old_line=
    if [ -f "$old_key" ] && [ ! -L "$old_key" ]; then
        old_line=$(awk '$1 == "restrict" && $2 == "ssh-ed25519" {line = $2 " " $3 " " $4}
            END {if (NR == 1) print line}' "$old_key" 2>/dev/null) || old_line=
    fi
    old_print=$(printf '%s\n' "$old_line" | ssh-keygen -lf - -E sha256 2>/dev/null | awk '$2 ~ /^SHA256:/ {print $2}') || old_print=
    if [ -z "$old_print" ]; then
        echo "Sokmo could not read who manages this server now. Look at $old_key"
        return 1
    fi
    old_id=$(printf '%s\n' "$old_line" | sed -n 's/^.* sokmo@\([0-9a-f-]\{36\}\)$/\1/p')
    # Without a file the agent takes it for both, with Caddy. A file with anything else is for a newer Sokmo.
    old_role=app_database
    if [ -e /var/lib/sokmo/role.json ]; then
        old_role=$(tr -d '"' 2>/dev/null </var/lib/sokmo/role.json) || old_role=
    fi
    case "$old_role" in app_database | app | database) ;; *) old_role=unknown ;; esac
    old_web=caddy
    if [ -e /var/lib/sokmo/web_server.json ]; then
        old_web=$(tr -d '"' 2>/dev/null </var/lib/sokmo/web_server.json) || old_web=
    fi
    case "$old_web" in caddy | nginx) ;; *) old_web=unknown ;; esac
    old_sites=
    if [ -d /var/lib/sokmo/sites ]; then
        old_sites=$(find /var/lib/sokmo/sites -maxdepth 1 -name '*.json' 2>/dev/null | wc -l | tr -d ' ') || old_sites=
    fi
    printf '%s %s %s %s %s\n' "$old_print" "${old_id:--}" "${old_role:--}" "${old_web:--}" "${old_sites:--}"
}

# The keys that signed in here in the last 7 days, the newest first. Only lines that root wrote: every
# user can write to the log and call itself sshd.
signed_in_keys() {
    timeout 20 journalctl --no-pager --quiet -o cat -r -n 1000 --since='7 days ago' --case-sensitive=yes \
        --grep='^Accepted publickey for ' _UID=0 SYSLOG_IDENTIFIER=sshd SYSLOG_IDENTIFIER=sshd-session 2>/dev/null |
        awk '{
            for (i = 5; i <= NF; i++) {
                if ($i !~ /^SHA256:[A-Za-z0-9+\/]+$/ || length($i) != 50) continue
                if (!seen[$i]++ && ++count <= 50) print $i
                next
            }
        }'
}
# END CONNECT CHECKS

info "Checking the server"

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root (it ran as $(id -un))."

check_ubuntu || exit 2
ok "OS: $os_name"

arch=$(uname -m)
[[ $arch == x86_64 ]] || fail 2 "Sokmo builds apps for x86_64. This server is $arch."
ok "Architecture: $arch, kernel $(uname -r)"

[[ -d /run/systemd/system ]] || fail 2 "systemd is not running, so services cannot be managed."
if virt=$(systemd-detect-virt --container 2>/dev/null); then
    warn "This is a container ($virt). The firewall and systemd sandboxing may not work in it."
fi

cpus=$(nproc)
mem_mb=$(awk '/^MemTotal:/ { printf "%d", $2 / 1024 }' /proc/meminfo)
disk_free_mb=$(df -Pm / | awk 'NR == 2 { print $4 }')
info "Host $(hostname), $cpus CPU, ${mem_mb} MB memory, ${disk_free_mb} MB free on /"
((disk_free_mb >= 2048)) || fail 2 "Only ${disk_free_mb} MB is free on /. Provisioning needs at least 2048 MB."
((mem_mb >= 900)) || fail 2 "Needs at least 1 GB of RAM (found $mem_mb MiB)"

# The panel's own server is checked by its installer.
if [[ -z ${SOKMO_WITHOUT_AGENT:-} ]]; then
    old_agent=$(find_old_agent) || fail 2 "$old_agent, then try again. Nothing was changed on this server."
    [[ -z $old_agent || " ${SOKMO_AGREED_KEYS:-} " == *" ${old_agent%% *} "* ]] ||
        fail 3 "This server was in Sokmo before: $old_agent. Nothing was changed on this server."
    met='' new=''
    programs=$(find_programs) || fail 2 "$programs, then try again. Nothing was changed on this server."
    while read -r name kind state ports inside; do
        [[ -n $name ]] || continue
        if [[ ${SOKMO_SERVER_ROLE:-app_database} == app ]]; then
            # A database that is stopped, or port 5432 for this server only: that disturbs only a PostgreSQL of Sokmo.
            [[ $state == running && "$kind $ports" != 'other -' ]] || continue
        elif [[ $name == postgresql || ",$ports,$inside," == *,5432,* ]]; then
            # Step 5 stops at it, so nobody can agree to it.
            new=1
        fi
        met+="${met:+; }$name $kind $state $ports${inside:+ $inside}"
        [[ " ${SOKMO_AGREED_PROGRAMS:-} " == *" $name "* ]] || new=1
    done <<<"$programs"
    # The next answer replaces the last one, so it has to be about all of them.
    [[ -z $new ]] || fail 3 "Programs run here already: $met. Nothing was changed on this server."
fi

hosts=()
urls=()
if [[ ${SOKMO_SERVER_ROLE:-app_database} != app ]]; then
    hosts+=(www.postgresql.org apt.postgresql.org)
    urls+=(https://apt.postgresql.org/pub/repos/apt/)
fi
if [[ ${SOKMO_SERVER_ROLE:-app_database} != database ]]; then
    # As in step 7, which gets the key only when it is not here yet. An update does not need that page.
    case ${SOKMO_WEB_SERVER:-caddy} in
        caddy)
            if ! command -v caddy >/dev/null; then
                hosts+=(dl.cloudsmith.io)
                urls+=(https://dl.cloudsmith.io/public/caddy/stable/gpg.key)
            fi ;;
        nginx)
            if [[ ! -s /usr/share/keyrings/nginx-archive-keyring.gpg ]]; then
                hosts+=(nginx.org)
                urls+=(https://nginx.org/keys/nginx_signing.key)
            fi ;;
        *) fail 2 "Unknown web server: $SOKMO_WEB_SERVER" ;;
    esac
fi
for host in "${hosts[@]}"; do
    getent hosts "$host" >/dev/null || fail 75 "Cannot resolve $host. Check the server's DNS and network."
done
check_apt_mirrors || exit 75
if command -v curl >/dev/null; then
    for url in "${urls[@]}"; do
        curl -fsS --max-time 15 -o /dev/null "$url" || fail 75 "Cannot reach $url over HTTPS."
    done
fi
ok "Network: package repositories reachable"

needs='' instead=''
if [[ ${SOKMO_SERVER_ROLE:-app_database} != database && ${SOKMO_WEB_SERVER:-caddy} != caddy ]]; then
    needs=${SOKMO_WEB_SERVER^} instead=Caddy
elif [[ ${SOKMO_SERVER_ROLE:-app_database} != app && ${SOKMO_POSTGRES_VERSION:-18} =~ ^1[56]$ ]]; then
    needs="PostgreSQL $SOKMO_POSTGRES_VERSION" instead='PostgreSQL 17 or newer'
fi
if [[ -n $needs && -z ${SOKMO_WITHOUT_AGENT:-} ]] && ! check_agent_offer; then
    [[ $agent_offer == too_old ]] ||
        fail 75 "Cannot read https://apt.sokmo.io, where the Sokmo agent comes from. Nothing was changed on this server. Check its DNS and network, then retry."
    fail 2 "$needs needs Sokmo agent 0.15.0, which is not released yet. Nothing was changed on this server. Retry later, or add the server again with $instead."
fi

# A clock far off breaks apt (signatures "not yet valid") and Let's Encrypt.
if [[ $(timedatectl show -p NTPSynchronized --value 2>/dev/null || true) != yes ]]; then
    warn "The clock is not synchronized with NTP yet. If apt or HTTPS certificates fail, check timedatectl."
fi

if command -v cloud-init >/dev/null; then
    ci_status=$(cloud-init status 2>/dev/null || true)
    info "cloud-init: ${ci_status%%$'\n'*}"
fi
if [[ -f /var/run/reboot-required ]]; then
    warn "The server is waiting for a reboot (pending kernel or library updates)."
fi

ok "Server can be provisioned"

# Only unrestricted keys in root's active login file can establish independent access.
if [[ -s /root/.ssh/authorized_keys ]] &&
    ! grep -rlsiE --exclude=00-sokmo.conf '^[[:space:]]*PermitRootLogin[[:space:]]+no([[:space:]]|$)' /etc/ssh/sshd_config /etc/ssh/sshd_config.d >/dev/null &&
    /usr/sbin/sshd -T -C user=root,host=localhost,addr=127.0.0.1 2>/dev/null |
        awk '$1 == "authorizedkeysfile" { for(i=2;i<=NF;i++) if ($i == ".ssh/authorized_keys" || $i == "/root/.ssh/authorized_keys" || $i == "%h/.ssh/authorized_keys") found=1 } END {exit !found}'; then
    awk '$1 ~ /^(ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp[0-9]+)$/ {print $1, $2}' /root/.ssh/authorized_keys |
        ssh-keygen -lf - -E sha256 2>/dev/null |
        awk '$2 ~ /^SHA256:/ {print "sokmo:root-key " $2}' || true
    # A key in that file shows only its public half. Who signed in has the other one.
    signed_in_keys | sed 's/^/sokmo:signed-in /' || true
fi
