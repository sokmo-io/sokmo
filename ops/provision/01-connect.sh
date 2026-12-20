#!/usr/bin/env bash
# Sokmo provision step 1/8: connect.
# Checks that this server can be provisioned and prints what it is. Changes nothing.
#
# Run as root: ssh root@<ip> 'bash -s' < 01-connect.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 server not supported (rerunning will not help)
#             3 check failed · 75 temporary failure, such as no network (rerun later)
set -Eeuo pipefail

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

# Reads one field of /etc/os-release without leaking its variables into this script.
os_field() {
    # shellcheck source=/dev/null
    (. /etc/os-release && printf '%s' "${!1:-}")
}

info "Checking the server"

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root (it ran as $(id -un))."

[[ -r /etc/os-release ]] || fail 2 "Cannot read /etc/os-release, so the OS is unknown."
if [[ $(os_field ID) != ubuntu || $(os_field VERSION_ID) != 24.04 ]]; then
    fail 2 "Sokmo supports Ubuntu 24.04 only. This server runs $(os_field PRETTY_NAME)."
fi
ok "OS: $(os_field PRETTY_NAME)"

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
((mem_mb >= 900)) || warn "Less than 1 GB of memory: PostgreSQL and the apps may run short."

# Every later step downloads from these hosts.
for host in archive.ubuntu.com www.postgresql.org apt.postgresql.org dl.cloudsmith.io; do
    getent hosts "$host" >/dev/null || fail 75 "Cannot resolve $host. Check the server's DNS and network."
done
if command -v curl >/dev/null; then
    for url in https://apt.postgresql.org/pub/repos/apt/ https://dl.cloudsmith.io/public/caddy/stable/gpg.key; do
        curl -fsS --max-time 15 -o /dev/null "$url" || fail 75 "Cannot reach $url over HTTPS."
    done
fi
ok "Network: package repositories reachable"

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
