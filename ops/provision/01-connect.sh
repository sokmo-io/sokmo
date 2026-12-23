#!/usr/bin/env bash
# Sokmo provision step 1/8: connect.
# Checks that this server can be provisioned and prints what it is. Changes nothing.
#
# Input:  SOKMO_WEB_SERVER     optional; caddy (default) or nginx
#         SOKMO_POSTGRES_VERSION  optional; 15 and 16 need a newer agent than the others
#         SOKMO_WITHOUT_AGENT  optional; 1 on the panel's own server, which gets no agent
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

hosts=()
urls=()
if [[ ${SOKMO_SERVER_ROLE:-app_database} != app ]]; then
    hosts+=(www.postgresql.org apt.postgresql.org)
    urls+=(https://apt.postgresql.org/pub/repos/apt/)
fi
if [[ ${SOKMO_SERVER_ROLE:-app_database} != database ]]; then
    case ${SOKMO_WEB_SERVER:-caddy} in
        caddy)
            hosts+=(dl.cloudsmith.io)
            urls+=(https://dl.cloudsmith.io/public/caddy/stable/gpg.key) ;;
        nginx)
            hosts+=(nginx.org)
            urls+=(https://nginx.org/keys/nginx_signing.key) ;;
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
fi
