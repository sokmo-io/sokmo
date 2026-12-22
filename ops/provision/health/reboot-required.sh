#!/usr/bin/env bash
# Sokmo health check: pending reboot and updates. Read-only; runs as any user,
# but services_need_restart needs root (it reads every process's memory maps).
# Prints one key=value line per fact, for the panel to parse.
#
#   schema=1
#   reboot_required=0|1              1 when /var/run/reboot-required exists (Ubuntu writes it
#                                    after an update that needs a reboot, such as a new kernel)
#   reboot_required_packages=…       comma-separated packages that asked for it; empty when none
#   reboot_required_since=…          Unix time the flag file was written; 0 when none
#   kernel_running=…                 uname -r
#   updates_pending=…                upgradable packages; -1 when unknown
#   security_updates_pending=…       of those, from the security pocket; -1 when unknown
#   services_need_restart=…          services still running replaced libraries (needrestart);
#                                    -1 when unknown (not root, or needrestart missing)
#   uptime_seconds=…
#   os_version=…                     the Ubuntu release, such as 26.04; empty when unknown
#   region=…                         where the provider says it stands, such as fsn1-dc14; empty when unknown
#   public_ipv4=…                    comma-separated public addresses that stay, the best first, at most 8;
#   public_ipv6=…                    empty when it sees none, -1 when unknown. Behind NAT the IPv4 one is
#                                    what the provider told cloud-init
#
# Unattended upgrades never reboot by themselves (provision step 2); the panel
# shows this report and the owner chooses when to reboot.
#
# Run: ssh root@<ip> 'bash -s' < health/reboot-required.sh
# Exit codes: 0 ok (every key printed) · 1 unexpected failure · 2 not supported here
set -Eeuo pipefail

fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] health/reboot-required: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

[[ -r /proc/uptime ]] || fail 2 "/proc/uptime is not readable (this is not Linux)."

flag=/var/run/reboot-required
reboot_required=0 packages='' since=0
if [[ -f $flag ]]; then
    reboot_required=1
    since=$(stat -c %Y "$flag")
    if [[ -r $flag.pkgs ]]; then
        # Package names only (letters, digits, + - . :), each once, in order.
        packages=$(awk '/^[a-z0-9][a-z0-9+.:-]*$/ && !seen[$0]++ { printf "%s%s", sep, $0; sep = "," }' "$flag.pkgs")
    fi
fi

# The panel shows this count only for agents before 0.13.0: it does not see security fixes for PHP and
# PostgreSQL, which are not from Ubuntu.
# update-notifier's apt-check prints "<updates>;<security updates>" on stderr,
# from the package lists apt last downloaded (no network, no lock).
updates=-1 security=-1
apt_check=/usr/lib/update-notifier/apt-check
if [[ -x $apt_check ]] && counts=$(timeout 60 "$apt_check" 2>&1 >/dev/null) &&
    [[ $counts =~ ^([0-9]+)\;([0-9]+)$ ]]; then
    updates=${BASH_REMATCH[1]}
    security=${BASH_REMATCH[2]}
fi

# needrestart in batch mode lists, and never restarts (-r l), the services
# that still map replaced libraries. It can only see other users' processes as root.
services=-1
if [[ $EUID -eq 0 ]] && command -v needrestart >/dev/null &&
    batch=$(timeout 60 needrestart -b -r l 2>/dev/null); then
    services=$(grep -c '^NEEDRESTART-SVC:' <<<"$batch" || true)
fi

read -r uptime _ </proc/uptime
os_version=$(sed -n 's/^VERSION_ID="\{0,1\}\([0-9.]*\)"\{0,1\}$/\1/p' /etc/os-release 2>/dev/null || true)

# cloud-init wrote this down at the first boot, so nothing is asked over the network. The zone comes
# first: some providers name a whole continent as the region.
region=
for key in availability_zone region; do
    region=$(sed -n "/^ \"v1\": {/,/^ }/s/^  \"$key\": \"\([A-Za-z0-9-]*\)\",\{0,1\}\$/\1/p" /run/cloud-init/instance-data.json 2>/dev/null || true)
    [[ -z $region || $region == nova ]] || break
done

# The public addresses of one family (4 or 6), those on the default route first. Temporary and deprecated
# ones go away by themselves, so no DNS record should name them.
public_addresses() {
    local family=$1 main
    main=$(ip -o "-$family" route show default |
        awk '{ for (i = 1; i < NF; i++) if ($i == "dev" && !dev) dev = $(i + 1) } END { print dev }')
    ip -o "-$family" address show up scope global | awk -v main="$main" '
        function public(address, part) {
            if (address ~ /:/) return address ~ /^[23][0-9a-f][0-9a-f][0-9a-f]:/
            split(address, part, ".")
            return !(part[1] == 0 || part[1] == 10 || part[1] == 127 || part[1] >= 224 ||
                (part[1] == 100 && part[2] >= 64 && part[2] < 128) ||
                (part[1] == 169 && part[2] == 254) ||
                (part[1] == 172 && part[2] >= 16 && part[2] < 32) ||
                (part[1] == 192 && part[2] == 168))
        }
        / (temporary|deprecated|tentative|dadfailed)( |$)/ { next }
        {
            split($2, device, "@")
            split($4, address, "/")
            if (!public(address[1]) || seen[address[1]]++) next
            if (device[1] == main) best[++b] = address[1]; else other[++o] = address[1]
        }
        END {
            for (i = 1; i <= b; i++) all[++n] = best[i]
            for (i = 1; i <= o; i++) all[++n] = other[i]
            for (i = 1; i <= n && i <= 8; i++) printf "%s%s", (i > 1 ? "," : ""), all[i]
        }'
}
public_ipv4=$(public_addresses 4 2>/dev/null) || public_ipv4=-1
public_ipv6=$(public_addresses 6 2>/dev/null) || public_ipv6=-1
if [[ -z $public_ipv4 ]]; then
    public_ipv4=$(sed -n 's/^ *"public[-_]ipv4": "\([0-9.]*\)",\{0,1\}$/\1/p' /run/cloud-init/instance-data.json 2>/dev/null |
        awk 'NR == 1' || true)
fi

printf 'schema=1\n'
printf 'reboot_required=%s\n' "$reboot_required"
printf 'reboot_required_packages=%s\n' "$packages"
printf 'reboot_required_since=%s\n' "$since"
printf 'kernel_running=%s\n' "$(uname -r)"
printf 'updates_pending=%s\n' "$updates"
printf 'security_updates_pending=%s\n' "$security"
printf 'services_need_restart=%s\n' "$services"
printf 'uptime_seconds=%s\n' "${uptime%.*}"
printf 'os_version=%s\n' "$os_version"
printf 'region=%s\n' "$region"
printf 'public_ipv4=%s\n' "$public_ipv4"
printf 'public_ipv6=%s\n' "$public_ipv6"
