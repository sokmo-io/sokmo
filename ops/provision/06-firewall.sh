#!/usr/bin/env bash
# Sokmo provision step 6/8: firewall.
# Turns on ufw: incoming traffic is denied except SSH and, on app servers, HTTP and HTTPS. Then
# turns on fail2ban's sshd jail, which bans an address after repeated failed
# SSH logins (never the panel's own address). Safe to rerun.
#
# The SSH rule uses every port sshd (or ssh.socket) listens on, 22 unless
# changed, and the port this session came in on, so enabling the firewall
# cannot cut off the operator. The allow rules go in before the deny policy.
#
# Input:  SOKMO_PANEL_IP  optional; the panel's public address(es), IPv4 or IPv6,
#                         with an optional /prefix, separated by spaces or commas.
#                         fail2ban never bans them.
#         SOKMO_PANEL_SEEN optional; the one address the panel comes from, as this server sees
#                         it. Sokmo sends it, and it counts when SOKMO_PANEL_IP is empty.
#         SOKMO_KEEP_OPEN optional; ports of a database that ran here before Sokmo, each for one
#                         address, separated by spaces: 3306@203.0.113.9. Everybody else is kept out.
# Run as root: ssh root@<ip> "SOKMO_PANEL_IP=198.51.100.7 bash -s" < 06-firewall.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported
#             3 check failed (a fail2ban config that was replaced is restored)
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
on_error() { printf '[err] 06-firewall: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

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

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2
command -v ufw >/dev/null || fail 2 "ufw is not installed (step 2 installs it)."
command -v fail2ban-client >/dev/null || fail 2 "fail2ban is not installed (step 2 installs it). Run step 2 again."

jail=/etc/fail2ban/jail.d/sokmo.local
# The panel's addresses, checked before anything changes. python3 is part of
# Ubuntu (and fail2ban runs on it), and knows every valid IPv4 and IPv6 form.
panel_ips=${SOKMO_PANEL_IP:-}
panel_ips=${panel_ips//,/ }
read -r -a panel_ips <<<"$panel_ips"
if ((${#panel_ips[@]} > 0)); then
    python3 -c 'import ipaddress, sys
for a in sys.argv[1:]: ipaddress.ip_network(a, strict=False)' "${panel_ips[@]}" 2>/dev/null ||
        fail 2 "SOKMO_PANEL_IP must be IP addresses or networks (such as 198.51.100.7 or 2001:db8::/64), got: ${SOKMO_PANEL_IP}"
elif [[ ${SOKMO_PANEL_SEEN:-} =~ ^[0-9a-fA-F:.]+$ ]] &&
    python3 -c 'import ipaddress, sys; ipaddress.ip_address(sys.argv[1])' "$SOKMO_PANEL_SEEN" 2>/dev/null; then
    # Not from SSH_CONNECTION: someone who runs this step by hand is not the panel.
    panel_ips=("$SOKMO_PANEL_SEEN")
elif [[ -f $jail ]]; then
    # Run again by hand: the panel stays in the list.
    read -r -a panel_ips < <(sed -n 's|^ignoreip = 127\.0\.0\.1/8 ::1||p' "$jail") || true
fi

read -r -a keep_open <<<"${SOKMO_KEEP_OPEN:-}"
for rule in "${keep_open[@]}"; do
    if ! [[ $rule =~ ^([1-9][0-9]{0,4})@[0-9a-fA-F:.]+$ ]] || ((BASH_REMATCH[1] > 65535)) ||
        ! python3 -c 'import ipaddress, sys; ipaddress.ip_address(sys.argv[1])' "${rule#*@}" 2>/dev/null; then
        fail 2 "SOKMO_KEEP_OPEN must be ports with an address (such as 3306@203.0.113.9), got: ${SOKMO_KEEP_OPEN}"
    fi
done

# The SSH ports come from the server's own config and sockets, so they are
# right under sudo too (sudo drops SSH_CONNECTION). Every source is added up.
install -d -m 755 /run/sshd
# 1. sshd's configured Port lines.
port_lines=$(/usr/sbin/sshd -T 2>/dev/null | awk '$1 == "port" { print $2 }' || true)
if [[ -z $port_lines ]]; then
    # sshd -T failed (a broken config): read the Port lines directly.
    port_lines=$(cat /etc/ssh/sshd_config /etc/ssh/sshd_config.d/*.conf 2>/dev/null |
        awk 'tolower($1) == "port" { print $2 }' || true)
fi
# 2. When ssh.socket starts sshd, its Listen= lines are what is really open.
if systemctl is-active --quiet ssh.socket; then
    port_lines+=$'\n'$(systemctl show -p Listen --value ssh.socket 2>/dev/null |
        sed -nE 's/^(.*:)?([0-9]+) \(Stream\)$/\2/p' || true)
fi
# 3. Every TCP port an sshd process listens on right now.
port_lines+=$'\n'$(ss -Hltnp 2>/dev/null | awk '/"sshd"/ { n = split($4, a, ":"); print a[n] }' || true)
# 4. The port this session came in on, when the variable survived (it is
#    "client_ip client_port server_ip server_port").
if [[ -n ${SSH_CONNECTION:-} ]]; then
    port_lines+=$'\n'$(awk '{ print $4 }' <<<"$SSH_CONNECTION")
fi
mapfile -t ssh_ports < <(grep -E '^[0-9]+$' <<<"$port_lines" | sort -un || true)
# sshd's default, when nothing above answered.
((${#ssh_ports[@]} > 0)) || ssh_ports=(22)
info "SSH ports to keep open: ${ssh_ports[*]}"

grep -q '^IPV6=yes' /etc/default/ufw || warn "IPv6 is off in /etc/default/ufw, so IPv6 traffic is not filtered."

# Rules first, then the deny policy: when ufw is already on, a deny policy set
# before the SSH rule would block new SSH connections in between.
# `allow`, not `limit`: Sokmo opens a new SSH connection for each deploy step,
# and ufw's limit blocks an address after 6 connections in 30 seconds.
for port in "${ssh_ports[@]}"; do
    [[ $port != 5432 ]] || fail 3 "Move SSH off PostgreSQL port 5432 before enabling the firewall."
    ufw allow "$port/tcp" comment 'SSH (Sokmo)' >/dev/null
done
wanted_ports=$(printf '%s/tcp|' "${ssh_ports[@]}")
open="SSH (${ssh_ports[*]})"
if [[ ${SOKMO_SERVER_ROLE:-app_database} != database ]]; then
    ufw allow 80/tcp comment 'HTTP (Sokmo)' >/dev/null
    ufw allow 443/tcp comment 'HTTPS (Sokmo)' >/dev/null
    ufw allow 443/udp comment 'HTTP/3 (Sokmo)' >/dev/null
    wanted_ports+='80/tcp|443/tcp|443/udp|'
    open+=', 80, 443'
fi
for rule in "${keep_open[@]}"; do
    ufw allow from "${rule#*@}" to any port "${rule%%@*}" proto tcp comment 'Old database (Sokmo)' >/dev/null
    open+=", ${rule%%@*} for ${rule#*@}"
done
# `ufw default` reloads the whole firewall even when nothing changes, and packets are lost meanwhile.
grep -q '^DEFAULT_INPUT_POLICY="DROP"' /etc/default/ufw || ufw default deny incoming >/dev/null
grep -q '^DEFAULT_OUTPUT_POLICY="ACCEPT"' /etc/default/ufw || ufw default allow outgoing >/dev/null
ufw --force enable >/dev/null

[[ $(ufw status) == *'Status: active'* ]] || fail 3 "ufw did not turn on."

# Rules someone added by hand stay; list them so the operator knows.
extra=$(ufw show added | grep '^ufw ' | grep -Ev "allow (${wanted_ports%|})( |$)|'Old database \\(Sokmo\\)'" || true)
if [[ -n $extra ]]; then
    warn "Other firewall rules are present and were kept:"
    while IFS= read -r rule; do warn "  $rule"; done <<<"$extra"
    if grep -Eq '^ufw (limit|deny|reject) ' <<<"$extra"; then
        warn "A limit, deny or reject rule above may block SSH, which Sokmo opens often. Check it with: ufw status numbered"
    fi
fi

ok "Firewall on: $open open. Incoming traffic denied by default."

# fail2ban: ban an address for 1 hour after 5 failed SSH logins within 10
# minutes, longer each time it comes back (up to a week). It reads sshd's log
# from the journal, so it works without rsyslog. The panel's addresses and
# localhost are never banned: the panel opens a new SSH connection for every
# deploy step. jail.d/*.local is read after Ubuntu's defaults-debian.conf.
jail_ports=$(printf '%s,' "${ssh_ports[@]}")
jail_desired="# Managed by Sokmo. Edits are overwritten on the next provision.
[sshd]
enabled = true
backend = systemd
port = ${jail_ports%,}
mode = normal
maxretry = 5
findtime = 10m
bantime = 1h
bantime.increment = true
bantime.maxtime = 1w
ignoreip = 127.0.0.1/8 ::1${panel_ips[*]:+ ${panel_ips[*]}}"

jail_changed=
jail_backup=
restore_jail() {
    [[ -n $jail_changed ]] || return 0
    if [[ -n $jail_backup ]]; then
        mv -f "$jail_backup" "$jail"
    else
        rm -f "$jail"
    fi
    jail_changed=
}
# Any failure from here on, expected or not, puts the previous jail file back.
trap restore_jail EXIT
jail_rejected() {
    restore_jail
    # A running fail2ban may have loaded the rejected file; give it the old one back.
    if systemctl is-active --quiet fail2ban.service; then fail2ban-client reload >/dev/null 2>&1 || true; fi
    fail 3 "$1"
}

if [[ -f $jail && $(<"$jail") == "$jail_desired" ]]; then
    info "$jail is up to date"
else
    if [[ -f $jail ]]; then
        jail_backup=$(mktemp)
        cp -p "$jail" "$jail_backup"
    fi
    jail_changed=1
    install -d -m 755 /etc/fail2ban/jail.d
    printf '%s\n' "$jail_desired" >"$jail.sokmo-new"
    chmod 644 "$jail.sokmo-new"
    mv -f "$jail.sokmo-new" "$jail"
    info "Wrote $jail"
fi

if ! check=$(fail2ban-client -t 2>&1); then
    jail_rejected "fail2ban rejected its config, so the previous jail file is back: ${check##*$'\n'}"
fi

systemctl enable fail2ban.service >/dev/null
if ! systemctl is-active --quiet fail2ban.service; then
    systemctl start fail2ban.service
else
    # Also when the file was right already: a run that stopped here before did not load it.
    fail2ban-client reload >/dev/null
fi
# The server takes a moment to load its jails after a start.
for ((i = 0; i < 15; i++)); do
    if jail_status=$(fail2ban-client status sshd 2>/dev/null); then break; fi
    sleep 1
done
if [[ -z ${jail_status:-} ]]; then
    jail_rejected "fail2ban's sshd jail is not running, so the previous jail file is back. See: journalctl -u fail2ban -n 50"
fi
jail_changed=
if [[ -n $jail_backup ]]; then rm -f "$jail_backup"; fi

banned=$(awk -F'\t' '/Currently banned:/ { gsub(/[^0-9]/, "", $2); print $2 }' <<<"$jail_status")
if ((${#panel_ips[@]} > 0)); then
    info "fail2ban never bans: ${panel_ips[*]}"
else
    warn "The address of the panel is not known, so fail2ban could ban it after 5 failed SSH logins. SOKMO_PANEL_IP sets it."
fi
ok "Firewall on, fail2ban guards SSH (${banned:-0} address(es) banned now)"
